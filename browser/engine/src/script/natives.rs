use std::hash::{BuildHasher, Hasher, RandomState};
use std::time::{Duration, Instant};

use hxweb_js::{Call, Obj, Outcome, Str, Value};
use hxweb_wire::{Credentials, Order, Url, decode_percent, encode_form};

use super::computed::computed;
use super::nodes::{self, change_attribute, node_arg, node_of};
use super::{Effect, LEAST_REPEAT, MAX_TIMERS, Machine, PRELUDE, Stage, Timer};
use crate::controls::{self, ControlKind};
use crate::css::{self, Ease, Keyframe, parse_inline};
use crate::dom::{Content, NodeId, ROOT};
use crate::family::Letter;
use crate::html;
use crate::motion::{Slot, Timing};
use crate::page::{BlobData, Page, WorkerJob, next_number};
use crate::resources::{decode_base64, decode_data_url};
use crate::surfaces;

pub type Method = (&'static str, u32, fn(&mut Machine, &mut Page, Call) -> Outcome);

const LONGEST_WAIT: f64 = 2_147_483_647.0;
const MAX_BLOBS: usize = 64 << 20;
const MAX_BODY: usize = 32 << 20;
const MAX_STORED: usize = 5 << 20;
const MAX_NEW_COOKIES: usize = 200;
const MAX_KEYFRAMES: usize = 1000;
const MAX_RANDOM: usize = 65_536;

pub struct Asked {
    pub url: String,
    pub method: String,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
    pub callback: Value,
    pub fresh: bool,
    pub credentials: Credentials,
}

pub fn entropy() -> u64 {
    RandomState::new().build_hasher().finish()
}

fn text(vm: &mut Machine, page: &mut Page, call: &Call, index: usize) -> Outcome<String> {
    Ok(vm.text_arg(page, call, index)?.to_string())
}

fn push(page: &mut Page, effect: Effect) -> Outcome {
    if let Some(web) = &mut page.web {
        web.effects.push(effect);
    }
    Ok(Value::Undefined)
}

fn numbers(vm: &mut Machine, values: &[f32]) -> Outcome {
    let values = values.iter().map(|v| f64::from(*v).into()).collect();
    Ok(vm.array(values).into())
}

fn url_parts(vm: &mut Machine, url: &Url) -> Outcome {
    let port = url.port.map_or(String::new(), |p| p.to_string());
    let query = url
        .query
        .as_ref()
        .filter(|q| !q.is_empty())
        .map_or(String::new(), |q| format!("?{q}"));
    let fragment = url
        .fragment
        .as_ref()
        .filter(|f| !f.is_empty())
        .map_or(String::new(), |f| format!("#{f}"));
    let origin = if url.is_web() {
        url.origin().to_string()
    } else {
        "null".into()
    };
    let parts = [
        url.to_string(),
        origin,
        format!("{}:", url.scheme),
        url.authority(),
        url.host.clone(),
        port,
        url.path.clone(),
        query,
        fragment,
    ];
    Ok(vm.array(parts.into_iter().map(Value::from).collect()).into())
}

fn add_timer(vm: &mut Machine, page: &mut Page, call: &Call) -> Outcome {
    let callback = vm.arg(call, 0);
    let wait = vm.number_arg(page, call, 1)?;
    let wait = Duration::from_micros((wait.clamp(0.0, LONGEST_WAIT) * 1000.0) as u64);
    let repeats = vm.arg(call, 2).truthy();
    let arguments = vm.arg(call, 3);
    let arguments = if arguments.is_nullish() {
        Vec::new()
    } else {
        vm.list(page, &arguments)?
    };
    let Some(web) = page.web.as_mut().filter(|w| w.timers.len() < MAX_TIMERS) else {
        return vm.range_error("The page has too many timers");
    };
    web.last_timer = web.last_timer.wrapping_add(1).max(1);
    let timer = Timer {
        due: Instant::now() + wait,
        every: repeats.then(|| wait.max(LEAST_REPEAT)),
        callback,
        arguments,
    };
    web.timers.insert(web.last_timer, timer);
    Ok(f64::from(web.last_timer).into())
}

fn begin_motion(vm: &mut Machine, page: &mut Page, call: &Call) -> Outcome {
    let node = node_arg(vm, call, 0)?;
    let id = vm.number_arg(page, call, 1)? as u32;
    let frames = vm.arg(call, 2);
    let mut steps = Vec::new();
    for frame in vm.list(page, &frames)?.iter().take(MAX_KEYFRAMES) {
        if let [at, css] = &vm.list(page, frame)?[..] {
            steps.push(Keyframe {
                at: vm.to_number(page, at)? as f32,
                declarations: parse_inline(&vm.to_text(page, css)?.to_string()),
            });
        }
    }
    let numbers = vm.arg(call, 3);
    let mut times = [0.0; 4];
    for (time, value) in times.iter_mut().zip(vm.list(page, &numbers)?) {
        *time = vm.to_number(page, &value)?;
    }
    let flags = vm.arg(call, 4);
    let flags: Vec<bool> = vm.list(page, &flags)?.iter().map(Value::truthy).collect();
    let flag = |at: usize| flags.get(at).copied().unwrap_or(false);
    let easing = text(vm, page, call, 5)?;
    let slot = match text(vm, page, call, 6)?.as_str() {
        "before" => Slot::Before,
        "after" => Slot::After,
        _ => Slot::Own,
    };
    let [wait, length, count, local] = times;
    let timing = Timing {
        wait,
        length,
        count,
        reversed: flag(0),
        alternates: flag(1),
        fills_before: flag(2),
        fills_after: flag(3),
        ease: Ease::Linear,
        pace: css::ease_from_text(&easing).unwrap_or(Ease::Linear),
        paused: flag(4),
    };
    page.animate((node, slot), id, steps.into(), timing, local);
    Ok(Value::Undefined)
}

fn send(vm: &mut Machine, page: &mut Page, call: &Call) -> Outcome {
    let method = text(vm, page, call, 0)?.to_ascii_uppercase();
    let url = text(vm, page, call, 1)?;
    let mut headers = Vec::new();
    let pairs = vm.arg(call, 2);
    for pair in vm.list(page, &pairs)? {
        if let [name, value] = &vm.list(page, &pair)?[..] {
            headers.push((
                vm.to_text(page, name)?.to_string(),
                vm.to_text(page, value)?.to_string(),
            ));
        }
    }
    let body = vm.arg(call, 3);
    let body = match vm.bytes_of(&body) {
        Some(bytes) => bytes,
        None if body.is_nullish() => Vec::new(),
        None => vm.to_text(page, &body)?.to_string().into_bytes(),
    };
    if body.len() > MAX_BODY {
        return vm.type_error("The body of the request is too large");
    }
    let asked = Asked {
        url,
        method,
        headers,
        body,
        callback: vm.arg(call, 4),
        fresh: vm.arg(call, 5).truthy(),
        credentials: match vm.arg(call, 6) {
            Value::String(mode) if mode.to_string() == "omit" => Credentials::Omit,
            Value::String(mode) if mode.to_string() == "include" => Credentials::Include,
            _ => Credentials::SameOrigin,
        },
    };
    Ok(page
        .start_call(vm, asked)
        .map_or(Value::Null, |id| f64::from(id).into()))
}

fn control_value(vm: &mut Machine, page: &mut Page, call: &Call) -> Outcome {
    let node = node_arg(vm, call, 0)?;
    let is_set = call.count > 1;
    if !is_set {
        return Ok(controls::value(&page.document, node).into());
    }
    let value = text(vm, page, call, 1)?;
    if page.document.is(node, "select") {
        for option in controls::options(&page.document, node) {
            let is_chosen = controls::value(&page.document, option) == value;
            choose(page, option, is_chosen);
        }
    } else if page.document.is(node, "option") {
        change_attribute(vm, page, node, "value", Some(&value));
    } else if page
        .document
        .element(node)
        .is_some_and(|e| controls::kind_of(e) == Some(ControlKind::File))
    {
        if value.is_empty() {
            page.forget_files(node);
        }
    } else if let Some(element) = page.document.element_mut(node) {
        element.control.value = Some(value);
    }
    Ok(Value::Undefined)
}

fn picked_files(vm: &mut Machine, page: &mut Page, node: NodeId, known: f64) -> Value {
    let picked = page.picked.get(&node);
    let serial = picked.map_or(0, |p| p.serial);
    if f64::from(serial) == known {
        return Value::Null;
    }
    let mut out: Vec<Value> = vec![f64::from(serial).into()];
    for file in picked.map_or(&[][..], |p| &p.files) {
        let bytes = vm.typed_bytes(file.bytes.clone()).into();
        let entry = vec![file.path.as_str().into(), file.kind.as_str().into(), bytes];
        out.push(vm.array(entry).into());
    }
    vm.array(out).into()
}

fn choose(page: &mut Page, option: NodeId, is_chosen: bool) {
    if let Some(element) = page.document.element_mut(option) {
        match is_chosen {
            true => element.set("selected", ""),
            false => element.remove("selected"),
        }
    }
}

fn template_content(vm: &mut Machine, page: &mut Page, call: &Call) -> Outcome {
    let node = node_arg(vm, call, 0)?;
    let known = vm.arg(call, 1);
    let (fragment, is_new) = match node_of(vm, &known) {
        Some(fragment) => (fragment, false),
        None => (page.document.create(Content::Fragment), true),
    };
    let children: Vec<NodeId> = page.document.children(node).collect();
    if !children.is_empty() && !is_new {
        page.document.clear_children(fragment);
    }
    for child in children {
        page.document.append(fragment, child);
    }
    Ok(page.wrap(vm, fragment))
}

fn hand_over(page: &Page, ports: &str, to: u32) {
    let mut kin = page.home.kin.borrow_mut();
    let ports = ports.split(',').filter_map(|p| p.parse().ok());
    ports.for_each(|port| kin.hand_over(port, page.home.window, to));
}

fn stored(vm: &mut Machine, page: &mut Page, call: &Call) -> Outcome {
    let area = text(vm, page, call, 0)?;
    let action = text(vm, page, call, 1)?;
    let key = text(vm, page, call, 2)?;
    let value = if action == "set" {
        text(vm, page, call, 3)?
    } else {
        String::new()
    };
    let place = format!("{area} {} {}", page.home.partition, page.url.origin());
    let storage = page.home.storage.clone();
    let mut storage = storage.borrow_mut();
    let items = storage.entry(place).or_default();
    Ok(match action.as_str() {
        "get" => items.get(&key).map_or(Value::Null, |v| v.as_str().into()),
        "set" => {
            let others: usize = items
                .iter()
                .filter(|i| *i.0 != key)
                .map(|(k, v)| k.len() + v.len())
                .sum();
            if others + key.len() + value.len() > MAX_STORED {
                return Ok(false.into());
            }
            items.insert(key, value);
            true.into()
        }
        "remove" => {
            items.remove(&key);
            Value::Undefined
        }
        "clear" => {
            items.clear();
            Value::Undefined
        }
        _ => vm.array(items.keys().map(|k| k.as_str().into()).collect()).into(),
    })
}

fn event_path(vm: &mut Machine, page: &mut Page, call: &Call) -> Outcome {
    let (target, is_composed) = (node_arg(vm, call, 0)?, vm.arg(call, 1).truthy());
    let document = &page.document;
    if !document.has_shadows() {
        return Ok(Value::Null);
    }
    let own_root = document.tree_root(target);
    let mut steps = Vec::new();
    let (mut at, mut shown) = (Some(target), target);
    while let Some(node) = at {
        while let Some(host) = document.host(document.tree_root(shown)) {
            if document.composed_contains(document.tree_root(shown), node) {
                break;
            }
            shown = host;
        }
        steps.push((node, shown));
        at = match document.host(node) {
            Some(_) if node == own_root && !is_composed => None,
            Some(host) => Some(host),
            None => document.assigned_slot(node).or_else(|| document.parent(node)),
        };
    }
    let mut out = Vec::new();
    for (node, shown) in steps {
        let step = vec![page.wrap(vm, node), page.wrap(vm, shown)];
        out.push(vm.array(step).into());
    }
    Ok(vm.array(out).into())
}

fn random_bytes(count: usize) -> Vec<u8> {
    let mut out = Vec::with_capacity(count + 8);
    while out.len() < count {
        out.extend_from_slice(&entropy().to_le_bytes());
    }
    out.truncate(count);
    out
}

const NATIVES: &[Method] = &[
    ("frame", 1, |vm, page, call| {
        let callback = vm.arg(&call, 0);
        if let Some(web) = page.web.as_mut() {
            web.frame = Some(callback);
        }
        Ok(true.into())
    }),
    ("hidden", 0, |_, page, _| Ok(page.home.is_hidden.get().into())),
    ("nodes", 1, |vm, _, call| {
        if let Value::Object(on) = vm.arg(&call, 0) {
            nodes::install_nodes(vm, on);
        }
        Ok(Value::Undefined)
    }),
    ("elements", 1, |vm, _, call| {
        if let Value::Object(on) = vm.arg(&call, 0) {
            nodes::install_elements(vm, on);
        }
        Ok(Value::Undefined)
    }),
    ("shape", 2, |vm, page, call| {
        let name = text(vm, page, &call, 0)?;
        if let (Value::Object(proto), Some(web)) = (vm.arg(&call, 1), &mut page.web) {
            web.shapes.insert(name, proto);
        }
        Ok(Value::Undefined)
    }),
    ("document", 0, |vm, page, _| Ok(page.wrap(vm, ROOT))),
    ("log", 1, |vm, page, call| {
        let line = text(vm, page, &call, 0)?;
        page.log(&line);
        Ok(Value::Undefined)
    }),
    ("listen", 1, |vm, page, call| {
        let kind = text(vm, page, &call, 0)?;
        if let Some(web) = &mut page.web {
            web.listened.insert(kind);
        }
        Ok(Value::Undefined)
    }),
    ("observe", 1, |vm, page, call| {
        let node = node_arg(vm, &call, 0)?;
        if let Some(web) = &mut page.web {
            web.observed.insert(node);
        }
        Ok(Value::Undefined)
    }),
    ("allows", 1, |vm, page, call| {
        let what = text(vm, page, &call, 0)?;
        let policy = page.web.as_ref().map(|w| &w.policy);
        Ok(policy
            .is_some_and(|p| {
                if what == "eval" {
                    p.allows_eval()
                } else {
                    p.allows_handlers()
                }
            })
            .into())
    }),
    ("timer", 4, |vm, page, call| add_timer(vm, page, &call)),
    ("untimer", 1, |vm, page, call| {
        let id = vm.number_arg(page, &call, 0)?;
        if let Some(web) = &mut page.web {
            web.timers.remove(&(id as u32));
        }
        Ok(Value::Undefined)
    }),
    ("job", 1, |vm, _, call| {
        let callback = vm.arg(&call, 0);
        vm.enqueue(callback);
        Ok(Value::Undefined)
    }),
    ("motion", 7, |vm, page, call| begin_motion(vm, page, &call)),
    ("unmotion", 1, |vm, page, call| {
        let id = vm.number_arg(page, &call, 0)?;
        page.stop_animation(id as u32);
        Ok(Value::Undefined)
    }),
    ("clock", 0, |_, page, _| {
        let opened = page.web.as_ref().map_or(0.0, |w| w.opened.elapsed().as_secs_f64());
        Ok(((opened * 10_000.0).floor() / 10.0).into())
    }),
    ("send", 7, |vm, page, call| send(vm, page, &call)),
    ("source", 3, |vm, page, call| {
        let url = text(vm, page, &call, 0)?;
        let nonce = vm.arg(&call, 1);
        let nonce = match nonce.is_nullish() {
            true => None,
            false => Some(vm.to_text(page, &nonce)?.to_string()),
        };
        let callback = vm.arg(&call, 2);
        page.start_source(vm, &url, nonce.as_deref(), callback);
        Ok(Value::Undefined)
    }),
    ("module", 1, |vm, page, call| {
        let source = text(vm, page, &call, 0)?;
        vm.module(page, &source)
    }),
    ("linked", 1, |vm, page, call| {
        let node = node_arg(vm, &call, 0)?;
        page.module_ready(node);
        Ok(Value::Undefined)
    }),
    ("abort", 1, |vm, page, call| {
        let id = vm.number_arg(page, &call, 0)?;
        if let Some(web) = &mut page.web {
            web.calls.remove(&(id as u32));
        }
        Ok(Value::Undefined)
    }),
    ("create", 2, |vm, page, call| {
        let kind = text(vm, page, &call, 0)?;
        let content = text(vm, page, &call, 1)?;
        let node = match kind.as_str() {
            "text" => page.document.create(Content::Text(content)),
            "comment" => page.document.create(Content::Comment(content)),
            "fragment" => page.document.create(Content::Fragment),
            "svg" => {
                let node = page.document.create_element(&content);
                if let Some(element) = page.document.element_mut(node) {
                    element.foreign = true;
                }
                node
            }
            _ => page.document.create_element(&content),
        };
        Ok(page.wrap(vm, node))
    }),
    ("parse", 1, |vm, page, call| {
        let markup = text(vm, page, &call, 0)?;
        let context = text(vm, page, &call, 1)?;
        let fragment = nodes::parse_into(vm, page, &context, &markup)?;
        Ok(page.wrap(vm, fragment))
    }),
    ("byId", 1, |vm, page, call| {
        let id = text(vm, page, &call, 0)?;
        let found = page.document.by_id(&id).filter(|_| !id.is_empty());
        Ok(found.map_or(Value::Null, |n| page.wrap(vm, n)))
    }),
    ("part", 1, |vm, page, call| {
        let found = match text(vm, page, &call, 0)?.as_str() {
            "html" => page.document.root_element(),
            "head" => page.document.head(),
            "body" => page.document.body(),
            "script" => page.web.as_ref().and_then(|w| w.current),
            _ => {
                let focused = page.focus.map(|f| f.node).filter(|n| page.document.is_connected(*n));
                let shown = focused.and_then(|n| {
                    page.document
                        .composed_ancestors(n)
                        .filter(|a| page.document.tree_root(*a) == ROOT)
                        .find(|a| page.document.element(*a).is_some())
                });
                shown.or(page.document.body())
            }
        };
        Ok(found.map_or(Value::Null, |n| page.wrap(vm, n)))
    }),
    ("attach", 2, |vm, page, call| {
        let (host, is_open) = (node_arg(vm, &call, 0)?, vm.arg(&call, 1).truthy());
        let root = match page.document.shadow(host) {
            Some(_) => match page.document.claim_shadow(host) {
                Some(root) => {
                    page.document.clear_children(root);
                    root
                }
                None => return Ok(Value::Null),
            },
            None => page.document.attach_shadow(host, is_open, false),
        };
        Ok(page.wrap(vm, root))
    }),
    ("shadow", 1, |vm, page, call| {
        let host = node_arg(vm, &call, 0)?;
        match page.document.shadow(host) {
            Some(shadow) => {
                let root = page.wrap(vm, shadow.root);
                Ok(vm.array(vec![root, shadow.is_open.into()]).into())
            }
            None => Ok(Value::Null),
        }
    }),
    ("host", 1, |vm, page, call| {
        let root = node_arg(vm, &call, 0)?;
        Ok(page.document.host(root).map_or(Value::Null, |h| page.wrap(vm, h)))
    }),
    ("declare", 1, |vm, page, call| {
        let within = node_arg(vm, &call, 0)?;
        html::adopt_shadows(&mut page.document, within);
        Ok(Value::Undefined)
    }),
    ("assigned", 1, |vm, page, call| {
        let slot = node_arg(vm, &call, 0)?;
        let found = page.document.assigned(slot);
        nodes::list(vm, page, found)
    }),
    ("slotOf", 1, |vm, page, call| {
        let node = node_arg(vm, &call, 0)?;
        Ok(page
            .document
            .assigned_slot(node)
            .map_or(Value::Null, |s| page.wrap(vm, s)))
    }),
    ("everywhere", 1, |vm, page, call| {
        let tag = text(vm, page, &call, 0)?;
        let mut found = page.document.composed_descendants(ROOT);
        found.retain(|n| page.document.is(*n, &tag));
        nodes::list(vm, page, found)
    }),
    ("writing", 1, |vm, page, call| {
        let is_writing = matches!(vm.arg(&call, 0), Value::Bool(true));
        if let Some(web) = &mut page.web {
            web.is_writing = is_writing;
        }
        Ok(Value::Undefined)
    }),
    ("customs", 1, |vm, page, call| {
        let root = node_arg(vm, &call, 0)?;
        let document = &page.document;
        let nodes = std::iter::once(root).chain(document.descendants(root));
        let is_custom = |n: &NodeId| document.element(*n).is_some_and(|e| document.is_custom(e));
        let found = nodes.filter(is_custom).collect();
        nodes::list(vm, page, found)
    }),
    ("dataAt", 1, |vm, page, call| {
        let url = text(vm, page, &call, 0)?;
        let own = page.url.clone();
        let is_allowed = |url: &Url| page.web.as_ref().is_some_and(|w| w.policy.allows_connection(url, &own));
        if !Url::parse(&url).as_ref().is_some_and(is_allowed) {
            return Ok(Value::Null);
        }
        let Some((kind, bytes)) = decode_data_url(&url) else {
            return Ok(Value::Null);
        };
        let kind = if kind.is_empty() {
            "text/plain;charset=US-ASCII".into()
        } else {
            kind
        };
        let list = vec![kind.into(), vm.typed_bytes(bytes).into()];
        Ok(vm.array(list).into())
    }),
    ("define", 1, |vm, page, call| {
        let tag = text(vm, page, &call, 0)?;
        page.document.define(&tag);
        Ok(Value::Undefined)
    }),
    ("focused", 1, |vm, page, call| {
        let root = node_arg(vm, &call, 0)?;
        let document = &page.document;
        let found = page.focus.and_then(|f| {
            document
                .composed_ancestors(f.node)
                .find(|a| document.tree_root(*a) == root)
        });
        Ok(found.map_or(Value::Null, |n| page.wrap(vm, n)))
    }),
    ("path", 2, |vm, page, call| event_path(vm, page, &call)),
    ("sheet", 2, |vm, page, call| {
        let known = vm.arg(&call, 0);
        let known = if known.is_nullish() {
            None
        } else {
            Some(vm.number_arg(page, &call, 0)? as u32)
        };
        let source = text(vm, page, &call, 1)?;
        Ok(f64::from(page.construct_sheet(known, &source)).into())
    }),
    ("adopt", 2, |vm, page, call| {
        let root = node_arg(vm, &call, 0)?;
        let given = vm.arg(&call, 1);
        let mut sheets = Vec::new();
        for id in vm.list(page, &given)? {
            sheets.push(vm.to_number(page, &id)? as u32);
        }
        page.adopt_sheets(root, sheets);
        Ok(Value::Undefined)
    }),
    ("title", 0, |_, page, _| {
        Ok(page.document.title().unwrap_or_default().into())
    }),
    ("isQuirky", 0, |_, page, _| Ok(page.document.quirks.into())),
    ("stage", 0, |_, page, _| {
        Ok(match page.web.as_ref().map(|w| w.stage) {
            Some(Stage::Loading) => "loading".into(),
            Some(Stage::Interactive | Stage::Ready) => "interactive".into(),
            _ => "complete".into(),
        })
    }),
    ("url", 2, |vm, page, call| {
        let source = vm.arg(&call, 0);
        if source.is_nullish() {
            let url = page.url.clone();
            return url_parts(vm, &url);
        }
        let source = vm.to_text(page, &source)?.to_string();
        let base = vm.arg(&call, 1);
        let url = if base.is_nullish() {
            Url::parse(&source)
        } else {
            let base = vm.to_text(page, &base)?.to_string();
            Url::parse(&base).and_then(|b| b.join(&source))
        };
        url.map_or(Ok(Value::Null), |url| url_parts(vm, &url))
    }),
    ("ghost", 0, |_, _, _| Ok(Value::Object(Obj::GHOST))),
    ("base", 0, |_, page, _| Ok(page.resources.base.to_string().into())),
    ("navigate", 1, |vm, page, call| {
        let target = text(vm, page, &call, 0)?;
        match page.resources.base.join(&target).filter(Url::is_web) {
            Some(url) if url.fragment.is_some() && url.same_document(&page.url) => {
                let old = std::mem::replace(&mut page.url, url.clone());
                push(page, Effect::Jump(old, url))
            }
            Some(url) => push(page, Effect::Navigate(url)),
            None => Ok(Value::Undefined),
        }
    }),
    ("open", 1, |vm, page, call| {
        let target = text(vm, page, &call, 0)?;
        match page.resources.base.join(&target).filter(Url::is_web) {
            Some(url) => push(page, Effect::OpenTab(url)),
            None => Ok(Value::Undefined),
        }
    }),
    ("cookies", 0, |_, page, _| {
        let pairs: Vec<String> = page
            .cookies
            .iter()
            .map(|(name, value)| format!("{name}={value}"))
            .collect();
        Ok(pairs.join("; ").into())
    }),
    ("cookie", 3, |vm, page, call| {
        let (name, line) = (text(vm, page, &call, 0)?, text(vm, page, &call, 2)?);
        let value = vm.arg(&call, 1);
        if page.home.is_opaque || page.new_cookies.len() >= MAX_NEW_COOKIES {
            return Ok(Value::Undefined);
        }
        match value.is_nullish() {
            true => drop(page.cookies.remove(&name)),
            false => {
                let value = vm.to_text(page, &value)?.to_string();
                page.cookies.insert(name, value);
            }
        }
        page.new_cookies.push(line);
        Ok(Value::Undefined)
    }),
    ("agent", 0, |_, _, _| Ok(hxweb_wire::USER_AGENT.into())),
    ("origin", 0, |_, page, _| Ok(page.origin().into())),
    ("referrer", 0, |_, page, _| Ok(page.home.referrer.as_str().into())),
    ("pair", 0, |vm, page, _| {
        let pair = page.home.kin.borrow_mut().pair(page.home.window);
        match pair {
            Some((first, second)) => Ok(vm.array(vec![f64::from(first).into(), f64::from(second).into()]).into()),
            None => vm.range_error("There are too many message channels"),
        }
    }),
    ("shut", 1, |vm, page, call| {
        let port = vm.integer_arg(page, &call, 0)? as u32;
        page.home.kin.borrow_mut().shut(port, page.home.window);
        Ok(Value::Undefined)
    }),
    ("windows", 1, |vm, page, call| {
        let asked = vm.arg(&call, 0);
        let window = match asked.is_nullish() {
            true => page.home.window,
            false => vm.integer_arg(page, &call, 0)? as u32,
        };
        let kin = page.home.kin.clone();
        let kin = kin.borrow();
        let children = kin.children(window).into_iter().map(|c| f64::from(c).into()).collect();
        let children = vm.array(children).into();
        let known = vec![
            f64::from(window).into(),
            f64::from(kin.parent(window).unwrap_or(window)).into(),
            f64::from(kin.top(window)).into(),
            children,
            kin.has(window).into(),
            kin.name(window).into(),
        ];
        Ok(vm.array(known).into())
    }),
    ("named", 2, |vm, page, call| {
        let (window, name) = (vm.integer_arg(page, &call, 0)? as u32, text(vm, page, &call, 1)?);
        let found = page.home.kin.borrow().named(window, &name);
        Ok(found.map_or(Value::Null, |w| f64::from(w).into()))
    }),
    ("rename", 1, |vm, page, call| {
        let name = text(vm, page, &call, 0)?;
        page.home.kin.borrow_mut().rename(page.home.window, &name);
        Ok(Value::Undefined)
    }),
    ("used", 0, |_, page, _| Ok(page.home.used.get().into())),
    ("able", 0, |vm, page, _| match page.home.able.get() {
        Some(hard) => {
            let flags = [hard.h264, hard.vp9, hard.av1].map(Value::from);
            Ok(vm.array(flags.to_vec()).into())
        }
        None => Ok(Value::Null),
    }),
    ("glOpen", 3, |vm, page, call| {
        let node = node_arg(vm, &call, 0)?;
        let (keeps, is_opaque) = (vm.arg(&call, 1).truthy(), vm.arg(&call, 2).truthy());
        Ok(page.open_surface(node, keeps, is_opaque).into())
    }),
    ("glSize", 1, |vm, page, call| {
        let node = node_arg(vm, &call, 0)?;
        page.resize_surface(node);
        Ok(Value::Undefined)
    }),
    ("gl", 3, |vm, page, call| {
        let node = node_arg(vm, &call, 0)?;
        surfaces::call(vm, page, node, &call)
    }),
    ("filmOpen", 2, |vm, page, call| {
        let node = node_arg(vm, &call, 0)?;
        let address = match vm.arg(&call, 1) {
            Value::Null | Value::Undefined => None,
            _ => {
                let address = text(vm, page, &call, 1)?;
                let Some(url) = page.resources.base.join(&address).filter(Url::is_loadable) else {
                    return Ok(Value::Null);
                };
                let policy = page.web.as_ref().map(|w| &w.policy);
                if !url.is_blob() && policy.is_some_and(|p| !p.allows_media(&url, &page.url)) {
                    return Ok(Value::Null);
                }
                Some(url.to_string())
            }
        };
        Ok(page
            .open_film(node, address)
            .map_or(Value::Null, |film| f64::from(film).into()))
    }),
    ("filmClose", 1, |vm, page, call| {
        let node = node_arg(vm, &call, 0)?;
        page.close_film(node);
        Ok(Value::Undefined)
    }),
    ("filmFeed", 3, |vm, page, call| {
        let film = vm.integer_arg(page, &call, 0)? as u32;
        let part = vm.integer_arg(page, &call, 1)? as u32;
        let bytes = vm.bytes_of(&vm.arg(&call, 2)).unwrap_or_default();
        if page.has_film(film) {
            page.resources.reels.orders.push(Order::Feed { film, part, bytes });
        }
        Ok(Value::Undefined)
    }),
    ("filmOrder", 5, |vm, page, call| {
        let film = vm.integer_arg(page, &call, 0)? as u32;
        let what = text(vm, page, &call, 1)?;
        let mut number = |index: usize| -> Outcome<u32> {
            Ok(vm.integer_arg(page, &call, index)?.clamp(0.0, f64::from(u32::MAX)) as u32)
        };
        let (a, b, c) = (number(2)?, number(3)?, number(4)?);
        let order = match what.as_str() {
            "play" => Order::Play { film },
            "pause" => Order::Pause { film },
            "seek" => Order::Seek { film, to: a },
            "sound" => Order::Sound {
                film,
                volume: a.min(100) as u8,
            },
            "speed" => Order::Speed { film, percent: a },
            "shift" => Order::Shift {
                film,
                part: a,
                is_back: b != 0,
                by: c,
            },
            "finish" => Order::Finish { film },
            "restart" => Order::Restart { film, part: a },
            "cut" => Order::Cut {
                film,
                part: a,
                from: b,
                to: c,
            },
            _ => return Ok(Value::Undefined),
        };
        if page.has_film(film) {
            page.resources.reels.orders.push(order);
        }
        Ok(Value::Undefined)
    }),
    ("embedded", 1, |vm, page, call| {
        let node = node_arg(vm, &call, 0)?;
        Ok(page.embed(node).map_or(Value::Null, |w| f64::from(w).into()))
    }),
    ("post", 4, |vm, page, call| {
        let to = vm.integer_arg(page, &call, 0)? as u32;
        let (wanted, data) = (text(vm, page, &call, 1)?, text(vm, page, &call, 2)?);
        let letter = Letter::Message {
            to,
            from: page.home.window,
            origin: page.origin(),
            wanted,
            data,
        };
        let ports = text(vm, page, &call, 3)?;
        hand_over(page, &ports, to);
        page.home.kin.borrow_mut().post(letter);
        Ok(Value::Undefined)
    }),
    ("mail", 3, |vm, page, call| {
        let (port, data) = (vm.integer_arg(page, &call, 0)? as u32, text(vm, page, &call, 1)?);
        let ports = text(vm, page, &call, 2)?;
        let far = page.home.kin.borrow().far_owner(port, page.home.window);
        if let Some((to, owner)) = far {
            hand_over(page, &ports, owner);
            page.home.kin.borrow_mut().post(Letter::Port { to, data });
        }
        Ok(Value::Undefined)
    }),
    ("blob", 3, |vm, page, call| {
        let (address, kind) = (text(vm, page, &call, 0)?, text(vm, page, &call, 1)?);
        let bytes = vm.arg(&call, 2);
        let bytes = vm.bytes_of(&bytes).unwrap_or_default();
        let mut blobs = page.home.blobs.borrow_mut();
        let used: usize = blobs.values().map(|b| b.bytes.len()).sum();
        if used + bytes.len() <= MAX_BLOBS {
            blobs.insert(address, BlobData { kind, bytes });
        }
        Ok(Value::Undefined)
    }),
    ("unblob", 1, |vm, page, call| {
        let address = text(vm, page, &call, 0)?;
        page.home.blobs.borrow_mut().remove(&address);
        Ok(Value::Undefined)
    }),
    ("work", 3, |vm, page, call| {
        let target = text(vm, page, &call, 0)?;
        let (port, name) = (vm.integer_arg(page, &call, 1)? as u32, text(vm, page, &call, 2)?);
        let url = page.resources.base.join(&target);
        let is_own = |u: &Url| u.is_blob() || u.is_web() && u.origin() == page.url.origin();
        let Some(url) = url.filter(is_own) else {
            return Ok(Value::Null);
        };
        let window = next_number();
        page.home.kin.borrow_mut().hand_over(port, page.home.window, window);
        push(
            page,
            Effect::Work(WorkerJob {
                window,
                port,
                url,
                name,
            }),
        )?;
        Ok(f64::from(window).into())
    }),
    ("unwork", 1, |vm, page, call| {
        let window = vm.integer_arg(page, &call, 0)? as u32;
        push(page, Effect::Unwork(window))
    }),
    ("imported", 1, |vm, page, call| {
        let target = text(vm, page, &call, 0)?;
        let own = page.url.clone();
        let policy = page.web.as_ref().map(|w| &w.policy);
        let is_allowed = |u: &Url| u.is_loadable() && policy.is_none_or(|p| p.allows_script(u, &own, None, true));
        let Some(url) = own.join(&target).filter(is_allowed) else {
            return Ok(false.into());
        };
        match page.imports.get(&url.to_string()) {
            Some(Some(source)) => Ok(source.as_str().into()),
            Some(None) => Ok(false.into()),
            None => {
                page.missing = Some(url);
                Ok(Value::Null)
            }
        }
    }),
    ("evaluate", 1, |vm, page, call| {
        let source = text(vm, page, &call, 0)?;
        vm.evaluate(page, &source)
    }),
    ("go", 2, |vm, page, call| {
        let (to, target) = (vm.integer_arg(page, &call, 0)? as u32, text(vm, page, &call, 1)?);
        match page.resources.base.join(&target).filter(Url::is_web) {
            Some(url) => push(page, Effect::Go(to, url)),
            None => Ok(Value::Undefined),
        }
    }),
    ("reload", 0, |_, page, _| push(page, Effect::Reload)),
    ("address", 2, |vm, page, call| {
        let target = text(vm, page, &call, 0)?;
        let url = page.resources.base.join(&target);
        let Some(url) = url.filter(|u| u.is_web() && u.origin() == page.url.origin()) else {
            return Ok(false.into());
        };
        page.url = url.clone();
        push(page, Effect::Address(url, vm.arg(&call, 1).truthy()))?;
        Ok(true.into())
    }),
    ("bounds", 1, |vm, page, call| {
        let node = node_arg(vm, &call, 0)?;
        page.ensure_layout();
        match page.bounds(node) {
            Some(b) => numbers(vm, &[b.x, b.y, b.width, b.height]),
            None => Ok(Value::Null),
        }
    }),
    ("capture", 2, |vm, page, call| {
        let node = node_arg(vm, &call, 0)?;
        let is_wanted = vm.arg(&call, 1);
        let Some(web) = &mut page.web else {
            return Ok(false.into());
        };
        match is_wanted {
            Value::Bool(true) => web.captured = Some(node),
            Value::Bool(false) if web.captured == Some(node) => web.captured = None,
            _ => {}
        }
        Ok((web.captured == Some(node)).into())
    }),
    ("under", 2, |vm, page, call| {
        let x = vm.number_arg(page, &call, 0)? as f32;
        let y = vm.number_arg(page, &call, 1)? as f32;
        page.ensure_layout();
        let nodes = page.nodes_at(x, y);
        let found = nodes.into_iter().map(|node| page.wrap(vm, node)).collect();
        Ok(vm.array(found).into())
    }),
    ("extent", 0, |vm, page, _| {
        page.ensure_layout();
        let (width, height) = page.extent();
        numbers(vm, &[width, height])
    }),
    ("view", 0, |vm, page, _| {
        let top = page.web.as_ref().map_or(0.0, |w| w.top);
        numbers(vm, &[page.medium.width, page.medium.height, top])
    }),
    ("computed", 2, |vm, page, call| {
        let node = node_arg(vm, &call, 0)?;
        let name = text(vm, page, &call, 1)?;
        page.ensure_layout();
        Ok(computed(page, node, &name).into())
    }),
    ("supports", 2, |vm, page, call| {
        let (name, value) = (text(vm, page, &call, 0)?, text(vm, page, &call, 1)?);
        Ok((name.starts_with("--") || css::is_supported(&name, &css::tokenize(&value))).into())
    }),
    ("media", 1, |vm, page, call| {
        let query = text(vm, page, &call, 0)?;
        Ok(css::media_matches(&query, &page.medium).into())
    }),
    ("scroll", 1, |vm, page, call| {
        let top = vm.number_arg(page, &call, 0)?;
        page.ensure_layout();
        let last = (page.extent().1 - page.medium.height).max(0.0);
        let top = (top as f32).clamp(0.0, last);
        if let Some(web) = &mut page.web {
            web.top = top;
        }
        push(page, Effect::Scroll(top))
    }),
    ("room", 1, |vm, page, call| {
        let node = node_arg(vm, &call, 0)?;
        page.ensure_layout();
        Ok(f64::from(page.scroll_room(node)).into())
    }),
    ("scrolled", 1, |vm, page, call| {
        let node = node_arg(vm, &call, 0)?;
        let known = page.web.as_ref().and_then(|w| w.scrolled.get(&node));
        Ok(f64::from(known.copied().unwrap_or(0)).into())
    }),
    ("above", 1, |vm, page, call| {
        let node = node_arg(vm, &call, 0)?;
        Ok(f64::from(page.scrolled_above(node)).into())
    }),
    ("scrollbox", 2, |vm, page, call| {
        let node = node_arg(vm, &call, 0)?;
        let offset = vm.number_arg(page, &call, 1)?;
        page.ensure_layout();
        let from = page
            .web
            .as_ref()
            .and_then(|w| w.scrolled.get(&node))
            .copied()
            .unwrap_or(0);
        let offset = page.snapped(node, from, (offset as i32).clamp(0, page.scroll_room(node)), false);
        let Some(web) = &mut page.web else {
            return Ok(false.into());
        };
        if from == offset {
            return Ok(false.into());
        }
        web.scrolled.insert(node, offset);
        web.effects.push(Effect::ScrollBox(node, offset));
        Ok(true.into())
    }),
    ("focus", 1, |vm, page, call| {
        let node = vm.arg(&call, 0);
        push(page, Effect::Focus(node_of(vm, &node)))
    }),
    ("mark", 3, |vm, page, call| {
        let node = node_arg(vm, &call, 0)?;
        let (start, end) = (vm.integer_arg(page, &call, 1)?, vm.integer_arg(page, &call, 2)?);
        push(page, Effect::Mark(node, (start as usize, end as usize)))
    }),
    ("marked", 1, |vm, page, call| {
        let node = node_arg(vm, &call, 0)?;
        let Some(focus) = page.focus.filter(|f| f.node == node) else {
            return Ok(Value::Null);
        };
        let value = controls::value(&page.document, node);
        let place = |index: usize| {
            let units: usize = value.chars().take(index).map(char::len_utf16).sum();
            Value::from(units as f64)
        };
        let ends = [focus.anchor.min(focus.caret), focus.anchor.max(focus.caret)];
        Ok(vm.array(ends.map(place).to_vec()).into())
    }),
    ("copy", 1, |vm, page, call| {
        let given = vm.arg(&call, 0);
        let text = match given.is_nullish() {
            true => None,
            false => Some(vm.to_text(page, &given)?.to_string()),
        };
        push(page, Effect::Copy(text))
    }),
    ("submit", 2, |vm, page, call| {
        let (form, button) = (node_arg(vm, &call, 0)?, vm.arg(&call, 1));
        push(page, Effect::Submit(form, node_of(vm, &button)))
    }),
    ("activate", 1, |vm, page, call| {
        let node = node_arg(vm, &call, 0)?;
        push(page, Effect::Activate(node))
    }),
    ("value", 2, |vm, page, call| control_value(vm, page, &call)),
    ("checked", 2, |vm, page, call| {
        let node = node_arg(vm, &call, 0)?;
        if call.count < 2 {
            return Ok(page.document.element(node).is_some_and(controls::is_checked).into());
        }
        let checked = vm.arg(&call, 1).truthy();
        page.set_checked(node, checked);
        Ok(Value::Undefined)
    }),
    ("popover", 2, |vm, page, call| {
        let node = node_arg(vm, &call, 0)?;
        if call.count < 2 {
            return Ok(page.document.element(node).is_some_and(|e| e.control.shown).into());
        }
        let shown = vm.arg(&call, 1).truthy();
        if let Some(element) = page.document.element_mut(node) {
            element.control.shown = shown;
        }
        Ok(Value::Undefined)
    }),
    ("picked", 2, |vm, page, call| {
        let node = node_arg(vm, &call, 0)?;
        let known = vm.integer_arg(page, &call, 1)?;
        Ok(picked_files(vm, page, node, known))
    }),
    ("option", 2, |vm, page, call| {
        let node = node_arg(vm, &call, 0)?;
        if call.count > 1 {
            choose(page, node, vm.arg(&call, 1).truthy());
            return Ok(Value::Undefined);
        }
        let select = page.document.ancestors(node).find(|a| page.document.is(*a, "select"));
        Ok((select.and_then(|s| controls::selected_option(&page.document, s)) == Some(node)).into())
    }),
    ("formOf", 1, |vm, page, call| {
        let node = node_arg(vm, &call, 0)?;
        Ok(controls::form_of(&page.document, node).map_or(Value::Null, |f| page.wrap(vm, f)))
    }),
    ("entries", 2, |vm, page, call| {
        let (form, button) = (node_arg(vm, &call, 0)?, vm.arg(&call, 1));
        let entries = controls::entries(&page.document, form, node_of(vm, &button));
        let entries = entries
            .into_iter()
            .map(|(name, value)| vm.array(vec![name.into(), value.into()]).into());
        let entries = entries.collect();
        Ok(vm.array(entries).into())
    }),
    ("content", 2, |vm, page, call| template_content(vm, page, &call)),
    ("watch", 1, |vm, page, call| {
        let node = node_arg(vm, &call, 0)?;
        page.watch_image(node, false);
        Ok(Value::Undefined)
    }),
    ("picture", 1, |vm, page, call| {
        let node = node_arg(vm, &call, 0)?;
        if let Some(url) = page.image_url(node).filter(|u| u.starts_with("data:")) {
            page.want_image(&url, Some(node));
        }
        match page.picture_of(node) {
            Some((width, height)) => numbers(vm, &[width, height]),
            None => Ok(Value::Null),
        }
    }),
    ("stored", 4, |vm, page, call| stored(vm, page, &call)),
    ("random", 1, |vm, page, call| {
        let count = vm.integer_arg(page, &call, 0)?;
        Ok(vm
            .typed_bytes(random_bytes((count.max(0.0) as usize).min(MAX_RANDOM)))
            .into())
    }),
    ("encode", 1, |vm, page, call| {
        let source = text(vm, page, &call, 0)?;
        Ok(vm.typed_bytes(source.into_bytes()).into())
    }),
    ("decode", 1, |vm, page, call| {
        let bytes = vm.arg(&call, 0);
        let bytes = vm.bytes_of(&bytes).unwrap_or_default();
        let kind = vm.arg(&call, 1);
        let kind = if kind.is_nullish() {
            "text/plain;charset=utf-8".into()
        } else {
            vm.to_text(page, &kind)?.to_string()
        };
        Ok(html::decode(&bytes, Some(&kind)).into_owned().into())
    }),
    ("formEncode", 1, |vm, page, call| {
        Ok(encode_form(&text(vm, page, &call, 0)?).into())
    }),
    ("formDecode", 1, |vm, page, call| {
        let source = text(vm, page, &call, 0)?.replace('+', " ");
        Ok(decode_percent(&source).into())
    }),
    ("btoa", 1, |vm, page, call| {
        let source = vm.text_arg(page, &call, 0)?;
        let units = source.units().to_vec();
        let bytes: Option<Vec<u8>> = units.into_iter().map(|u| u8::try_from(u).ok()).collect();
        Ok(bytes.map_or(Value::Null, |b| super::policy::to_base64(&b).into()))
    }),
    ("atob", 1, |vm, page, call| {
        let source = text(vm, page, &call, 0)?;
        let is_plain = !source.contains(['-', '_']);
        let bytes = decode_base64(source.as_bytes()).filter(|_| is_plain);
        Ok(bytes.map_or(Value::Null, |b| Str::narrow(b.into()).into()))
    }),
];

pub fn install(vm: &mut Machine, page: &mut Page) -> Outcome {
    let natives = vm.object();
    vm.methods(natives, NATIVES);
    vm.methods(natives, super::secrets::SECRETS);
    vm.methods(natives, surfaces::METHODS);
    vm.pinned.push(natives.into());
    let setup = vm.evaluate(page, PRELUDE)?;
    let hooks = vm.call(page, &setup, Value::Undefined, &[natives.into()])?;
    vm.pinned.pop();
    Ok(hooks)
}
