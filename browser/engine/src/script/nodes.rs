use hxweb_js::heap::Kind;
use hxweb_js::{Call, Obj, Outcome, Value};

use super::Machine;
use crate::css::{self, ElementState, Selector};
use crate::dom::{Content, Document, NodeId, ROOT};
use crate::html;
use crate::page::Page;

pub const NODE: u32 = 0;
const MAX_NODES: usize = 1 << 21;

type Method = (&'static str, u32, fn(&mut Machine, &mut Page, Call) -> Outcome);

pub fn node_of(vm: &Machine, value: &Value) -> Option<NodeId> {
    match vm.kind_of(value) {
        Some(Kind::Host(NODE, id)) => Some(NodeId(*id)),
        _ => None,
    }
}

pub fn this(vm: &mut Machine, call: &Call) -> Outcome<NodeId> {
    match node_of(vm, &call.this) {
        Some(node) => Ok(node),
        None => vm.type_error("Illegal invocation"),
    }
}

pub fn node_arg(vm: &mut Machine, call: &Call, index: usize) -> Outcome<NodeId> {
    let value = vm.arg(call, index);
    match node_of(vm, &value) {
        Some(node) => Ok(node),
        None => vm.type_error("The parameter is not a Node"),
    }
}

fn text(vm: &mut Machine, page: &mut Page, call: &Call, index: usize) -> Outcome<String> {
    Ok(vm.text_arg(page, call, index)?.to_string())
}

fn wrapped(vm: &mut Machine, page: &mut Page, node: Option<NodeId>) -> Outcome {
    Ok(node.map_or(Value::Null, |n| page.wrap(vm, n)))
}

pub fn list(vm: &mut Machine, page: &mut Page, nodes: Vec<NodeId>) -> Outcome {
    let nodes = nodes.into_iter().map(|n| page.wrap(vm, n)).collect();
    let array = vm.array(nodes);
    let shape = page.web.as_ref().and_then(|w| w.shapes.get("#list").copied());
    if shape.is_some() {
        vm.heap.set_proto(array, shape);
    }
    Ok(array.into())
}

fn child_list(vm: &mut Machine, page: &mut Page, node: NodeId) -> Outcome {
    let is_tracked = page.document.is_connected(node);
    let version = page.document.version;
    if let Some(web) = &mut page.web {
        if web.child_lists.0 != version {
            web.child_lists = (version, Default::default());
        }
        if let Some(known) = web.child_lists.1.get(&node).filter(|_| is_tracked) {
            return Ok(known.clone());
        }
    }
    let nodes = page.document.children(node).collect();
    let made = list(vm, page, nodes)?;
    if let Some(web) = page.web.as_mut().filter(|_| is_tracked) {
        web.child_lists.1.insert(node, made.clone());
    }
    Ok(made)
}

fn elements(document: &Document, nodes: impl Iterator<Item = NodeId>) -> Vec<NodeId> {
    nodes.filter(|n| document.element(*n).is_some()).collect()
}

fn selectors(vm: &mut Machine, page: &mut Page, call: &Call) -> Outcome<Vec<Selector>> {
    let source = text(vm, page, call, 0)?;
    match css::parse_selectors(&source) {
        Some(list) if !list.is_empty() => Ok(list),
        _ => Err(vm.fault(hxweb_js::Fault::Syntax, format!("'{source}' is not a valid selector"))),
    }
}

fn fits(page: &Page, node: NodeId, list: &[Selector], scope: NodeId) -> bool {
    let state = ElementState {
        scope: Some(scope).filter(|s| *s != ROOT),
        ..page.state
    };
    page.document.element(node).is_some() && list.iter().any(|s| css::matches(&page.document, node, s, &state))
}

fn quick_id(source: &str) -> Option<&str> {
    let id = source.strip_prefix('#')?;
    let is_plain = id
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'));
    (is_plain && !id.is_empty() && !id.as_bytes()[0].is_ascii_digit()).then_some(id)
}

fn query(vm: &mut Machine, page: &mut Page, call: &Call, limit: usize) -> Outcome<Vec<NodeId>> {
    let within = this(vm, call)?;
    let list = selectors(vm, page, call)?;
    let source = text(vm, page, call, 0)?;
    if let Some(id) = quick_id(&source).filter(|_| limit == 1 && within == ROOT) {
        return Ok(page.document.by_id(id).into_iter().collect());
    }
    let found = page
        .document
        .descendants(within)
        .filter(|n| fits(page, *n, &list, within));
    Ok(found.take(limit).collect())
}

pub fn record(
    page: &mut Page,
    vm: &mut Machine,
    kind: &str,
    target: NodeId,
    change: (&[NodeId], &[NodeId]),
    name: &str,
    old: Value,
) {
    let Some(web) = page.web.as_ref().filter(|w| !w.observed.is_empty()) else {
        return;
    };
    let roots: Vec<NodeId> = page
        .document
        .ancestors(target)
        .filter(|a| web.observed.contains(a))
        .collect();
    if roots.is_empty() {
        return;
    }
    let roots = roots.into_iter().map(|r| page.wrap(vm, r)).collect();
    let roots = vm.array(roots);
    let target = page.wrap(vm, target);
    let detail = match kind {
        "childList" => {
            let added = change.0.iter().map(|n| page.wrap(vm, *n)).collect();
            let added = vm.array(added);
            let removed = change.1.iter().map(|n| page.wrap(vm, *n)).collect();
            let removed = vm.array(removed);
            [added.into(), removed.into()]
        }
        _ => [name.into(), old],
    };
    let [first, second] = detail;
    if let Some(web) = &mut page.web {
        web.records.push([kind.into(), target, first, second, roots.into()]);
    }
}

fn run_inserted(vm: &mut Machine, page: &mut Page, nodes: &[NodeId]) {
    for node in nodes {
        if !page.document.is_connected(*node) {
            continue;
        }
        let inside = std::iter::once(*node).chain(page.document.composed_descendants(*node));
        let scripts: Vec<NodeId> = inside.filter(|n| page.document.is(*n, "script")).collect();
        for script in scripts {
            let Some(source) = page.prepare_script(script, true) else {
                continue;
            };
            let before = page.web.as_mut().and_then(|w| w.current.replace(script));
            if let Err(error) = vm.evaluate(page, &source) {
                page.report(vm, &error);
            }
            if let Some(web) = &mut page.web {
                web.current = before;
            }
        }
    }
}

fn insert(vm: &mut Machine, page: &mut Page, parent: NodeId, child: NodeId, before: Option<NodeId>) -> Outcome<()> {
    let added = match page.document.node(child).content {
        Content::Fragment => page.document.children(child).collect(),
        _ => vec![child],
    };
    let old = page.document.parent(child);
    let is_moved = old.is_some() && page.document.is_connected(child);
    if !page.document.insert_before(parent, child, before) {
        return vm.type_error("The new child cannot be inserted here");
    }
    if let Some(old) = old {
        record(page, vm, "childList", old, (&[], &added), "", Value::Null);
    }
    record(page, vm, "childList", parent, (&added, &[]), "", Value::Null);
    if is_moved {
        page.notify_custom(vm, &added, false);
    }
    page.notify_custom(vm, &added, true);
    slots_changed(vm, page, parent);
    run_inserted(vm, page, &added);
    Ok(())
}

pub fn slots_changed(vm: &mut Machine, page: &mut Page, parent: NodeId) {
    if !page.document.has_shadows() || !page.listens("slotchange") {
        return;
    }
    let host = match page.document.shadow(parent) {
        Some(_) => Some(parent),
        None => page.document.host(page.document.tree_root(parent)),
    };
    if let Some(host) = host {
        let host = page.wrap(vm, host);
        page.hook(vm, "slots", &[host]);
    }
}

fn detach(vm: &mut Machine, page: &mut Page, node: NodeId) {
    let Some(parent) = page.document.parent(node) else {
        return;
    };
    let was_connected = page.document.is_connected(node);
    page.document.detach(node);
    record(page, vm, "childList", parent, (&[], &[node]), "", Value::Null);
    slots_changed(vm, page, parent);
    if was_connected {
        page.notify_custom(vm, &[node], false);
    }
}

impl Page {
    fn notify_custom(&mut self, vm: &mut Machine, nodes: &[NodeId], is_added: bool) {
        if self.web.as_ref().is_none_or(|w| !w.shapes.contains_key("#custom")) {
            return;
        }
        let mut custom = Vec::new();
        for node in nodes {
            let inside = std::iter::once(*node).chain(self.document.composed_descendants(*node));
            custom.extend(inside.filter(|n| self.document.tag(*n).contains('-')));
        }
        let Some(hooks) = self
            .web
            .as_ref()
            .map(|w| w.hooks.clone())
            .filter(|_| !custom.is_empty())
        else {
            return;
        };
        let custom = custom.into_iter().map(|n| self.wrap(vm, n)).collect();
        let custom = vm.array(custom);
        let result = vm.get_named(self, &hooks, "custom");
        if let Err(error) = result.and_then(|f| vm.call(self, &f, Value::Undefined, &[custom.into(), is_added.into()]))
        {
            self.report(vm, &error);
        }
    }
}

fn silence(page: &mut Page, within: NodeId) {
    let scripts: Vec<NodeId> = page
        .document
        .descendants(within)
        .filter(|n| page.document.is(*n, "script"))
        .collect();
    if let Some(web) = &mut page.web {
        web.started.extend(scripts);
    }
}

pub fn parse_into(vm: &mut Machine, page: &mut Page, context: &str, markup: &str) -> Outcome<NodeId> {
    if page.document.len() > MAX_NODES {
        return vm.range_error("The page has too many nodes");
    }
    let fragment = html::parse_fragment(&mut page.document, context, markup);
    silence(page, fragment);
    Ok(fragment)
}

fn replace_children(vm: &mut Machine, page: &mut Page, node: NodeId, new: Option<NodeId>) -> Outcome<()> {
    let old: Vec<NodeId> = page.document.children(node).collect();
    let was_connected = page.document.is_connected(node);
    page.document.clear_children(node);
    if !old.is_empty() {
        record(page, vm, "childList", node, (&[], &old), "", Value::Null);
        if was_connected {
            page.notify_custom(vm, &old, false);
        }
    }
    match new {
        Some(new) => insert(vm, page, node, new, None),
        None => {
            slots_changed(vm, page, node);
            Ok(())
        }
    }
}

fn set_text(vm: &mut Machine, page: &mut Page, call: &Call) -> Outcome {
    let node = this(vm, call)?;
    let value = vm.arg(call, 0);
    let content = if value.is_nullish() {
        String::new()
    } else {
        vm.to_text(page, &value)?.to_string()
    };
    if let Some(old) = page.document.text_mut(node) {
        let old = std::mem::replace(old, content);
        record(page, vm, "characterData", node, (&[], &[]), "", old.into());
        return Ok(Value::Undefined);
    }
    let new = (!content.is_empty()).then(|| page.document.create(Content::Text(content)));
    replace_children(vm, page, node, new)?;
    Ok(Value::Undefined)
}

fn text_of(vm: &mut Machine, page: &mut Page, call: &Call) -> Outcome {
    let node = this(vm, call)?;
    Ok(match &page.document.node(node).content {
        Content::Document | Content::Doctype(_) => Value::Null,
        Content::Text(text) | Content::Comment(text) => text.as_str().into(),
        _ => page.document.text_content(node).into(),
    })
}

fn kind_number(content: &Content) -> f64 {
    match content {
        Content::Element(_) => 1.0,
        Content::Text(_) => 3.0,
        Content::Comment(_) => 8.0,
        Content::Document => 9.0,
        Content::Doctype(_) => 10.0,
        Content::Fragment => 11.0,
    }
}

fn node_name(document: &Document, node: NodeId) -> String {
    match &document.node(node).content {
        Content::Element(element) if element.foreign => element.tag.as_str().into(),
        Content::Element(element) => element.tag.as_str().to_ascii_uppercase(),
        Content::Text(_) => "#text".into(),
        Content::Comment(_) => "#comment".into(),
        Content::Document => "#document".into(),
        Content::Doctype(name) => name.clone(),
        Content::Fragment => "#document-fragment".into(),
    }
}

pub fn change_attribute(vm: &mut Machine, page: &mut Page, node: NodeId, name: &str, value: Option<&str>) {
    let old = page.document.attribute(node, name).map(String::from);
    if old.as_deref() == value {
        return;
    }
    let mentions_custom = page.document.tag(node).contains('-');
    page.document.set_attribute(node, name, value);
    if (name == "value" || name == "checked")
        && let Some(element) = page.document.element_mut(node)
    {
        if name == "value" && value.is_some() {
            element.control.value = element.control.value.take().filter(|_| element.tag == "textarea");
        }
        if name == "checked" {
            element.control.checked = None;
        }
    }
    if name == "src" && page.document.is(node, "img") {
        page.watch_image(node, true);
    }
    if let Some(parent) = page.document.parent(node).filter(|_| name == "slot") {
        slots_changed(vm, page, parent);
    }
    let old = old.map_or(Value::Null, Value::from);
    record(page, vm, "attributes", node, (&[], &[]), name, old.clone());
    if mentions_custom {
        let Some(hooks) = page.web.as_ref().map(|w| w.hooks.clone()) else {
            return;
        };
        let target = page.wrap(vm, node);
        let new = value.map_or(Value::Null, Value::from);
        let result = vm.get_named(page, &hooks, "attribute");
        if let Err(error) = result.and_then(|f| vm.call(page, &f, Value::Undefined, &[target, name.into(), old, new])) {
            page.report(vm, &error);
        }
    }
}

fn markup_context(page: &Page, node: NodeId) -> String {
    match page.document.tag(node) {
        "" | "template" => "body".into(),
        tag => tag.into(),
    }
}

pub fn install_nodes(vm: &mut Machine, on: Obj) {
    macro_rules! relatives {
        ($($name:literal => $find:expr),* $(,)?) => {
            $(vm.getter(on, $name, |vm, page, call| {
                let node = this(vm, &call)?;
                let find: fn(&Document, NodeId) -> Option<NodeId> = $find;
                let found = find(&page.document, node);
                wrapped(vm, page, found)
            }, None);)*
        };
    }
    fn sibling(document: &Document, node: NodeId, step: fn(&Document, NodeId) -> Option<NodeId>) -> Option<NodeId> {
        let mut at = step(document, node);
        while let Some(found) = at.filter(|n| document.element(*n).is_none()) {
            at = step(document, found);
        }
        at
    }
    relatives! {
        "parentNode" => |d, n| d.parent(n),
        "parentElement" => |d, n| d.parent(n).filter(|p| d.element(*p).is_some()),
        "firstChild" => |d, n| d.node(n).first_child,
        "lastChild" => |d, n| d.node(n).last_child,
        "nextSibling" => |d, n| d.node(n).next,
        "previousSibling" => |d, n| d.node(n).previous,
        "ownerDocument" => |_, n| (n != ROOT).then_some(ROOT),
        "firstElementChild" => |d, n| d.child_elements(n).next(),
        "lastElementChild" => |d, n| d.children(n).rev().find(|c| d.element(*c).is_some()),
        "nextElementSibling" => |d, n| sibling(d, n, |d, n| d.node(n).next),
        "previousElementSibling" => |d, n| sibling(d, n, |d, n| d.node(n).previous),
    }
    vm.getter(
        on,
        "nodeType",
        |vm, page, call| {
            let node = this(vm, &call)?;
            Ok(kind_number(&page.document.node(node).content).into())
        },
        None,
    );
    vm.getter(
        on,
        "nodeName",
        |vm, page, call| {
            let node = this(vm, &call)?;
            Ok(node_name(&page.document, node).into())
        },
        None,
    );
    vm.getter(
        on,
        "isConnected",
        |vm, page, call| {
            let node = this(vm, &call)?;
            Ok(page.document.is_connected(node).into())
        },
        None,
    );
    vm.getter(
        on,
        "childNodes",
        |vm, page, call| {
            let node = this(vm, &call)?;
            child_list(vm, page, node)
        },
        None,
    );
    vm.getter(
        on,
        "textContent",
        |vm, page, call| text_of(vm, page, &call),
        Some(|vm, page, call| set_text(vm, page, &call)),
    );
    vm.getter(
        on,
        "nodeValue",
        |vm, page, call| {
            let node = this(vm, &call)?;
            let is_text = matches!(page.document.node(node).content, Content::Text(_) | Content::Comment(_));
            if is_text {
                text_of(vm, page, &call)
            } else {
                Ok(Value::Null)
            }
        },
        Some(|vm, page, call| {
            let node = this(vm, &call)?;
            let is_text = matches!(page.document.node(node).content, Content::Text(_) | Content::Comment(_));
            if is_text {
                set_text(vm, page, &call)
            } else {
                Ok(Value::Undefined)
            }
        }),
    );
    let methods: &[Method] = &[
        ("appendChild", 1, |vm, page, call| {
            let (parent, child) = (this(vm, &call)?, node_arg(vm, &call, 0)?);
            insert(vm, page, parent, child, None)?;
            Ok(vm.arg(&call, 0))
        }),
        ("insertBefore", 2, |vm, page, call| {
            let (parent, child) = (this(vm, &call)?, node_arg(vm, &call, 0)?);
            let before = vm.arg(&call, 1);
            insert(vm, page, parent, child, node_of(vm, &before))?;
            Ok(vm.arg(&call, 0))
        }),
        ("removeChild", 1, |vm, page, call| {
            let (parent, child) = (this(vm, &call)?, node_arg(vm, &call, 0)?);
            if page.document.parent(child) != Some(parent) {
                return vm.type_error("The node to be removed is not a child of this node");
            }
            detach(vm, page, child);
            Ok(vm.arg(&call, 0))
        }),
        ("replaceChild", 2, |vm, page, call| {
            let (parent, new, old) = (this(vm, &call)?, node_arg(vm, &call, 0)?, node_arg(vm, &call, 1)?);
            if page.document.parent(old) != Some(parent) {
                return vm.type_error("The node to be replaced is not a child of this node");
            }
            if new != old {
                insert(vm, page, parent, new, Some(old))?;
                detach(vm, page, old);
            }
            Ok(vm.arg(&call, 1))
        }),
        ("remove", 0, |vm, page, call| {
            let node = this(vm, &call)?;
            detach(vm, page, node);
            Ok(Value::Undefined)
        }),
        ("cloneNode", 1, |vm, page, call| {
            let node = this(vm, &call)?;
            if page.document.len() > MAX_NODES {
                return vm.range_error("The page has too many nodes");
            }
            let copy = page.document.copy(node, vm.arg(&call, 0).truthy());
            Ok(page.wrap(vm, copy))
        }),
        ("contains", 1, |vm, page, call| {
            let node = this(vm, &call)?;
            let other = vm.arg(&call, 0);
            Ok(node_of(vm, &other)
                .is_some_and(|o| page.document.contains(node, o))
                .into())
        }),
        ("hasChildNodes", 0, |vm, page, call| {
            let node = this(vm, &call)?;
            Ok(page.document.node(node).first_child.is_some().into())
        }),
        ("compareDocumentPosition", 1, |vm, page, call| {
            let (node, other) = (this(vm, &call)?, node_arg(vm, &call, 0)?);
            let document = &page.document;
            let answer = if node == other {
                0
            } else if document.contains(node, other) {
                20
            } else if document.contains(other, node) {
                10
            } else {
                let top = document.ancestors(node).last().unwrap_or(node);
                match document.descendants(top).find(|n| *n == node || *n == other) {
                    Some(first) if first == node => 4,
                    Some(_) => 2,
                    None => 1,
                }
            };
            Ok(f64::from(answer).into())
        }),
        ("querySelector", 1, |vm, page, call| {
            let found = query(vm, page, &call, 1)?;
            wrapped(vm, page, found.first().copied())
        }),
        ("querySelectorAll", 1, |vm, page, call| {
            let found = query(vm, page, &call, usize::MAX)?;
            list(vm, page, found)
        }),
        ("getElementsByTagName", 1, |vm, page, call| {
            let node = this(vm, &call)?;
            let tag = text(vm, page, &call, 0)?;
            let lower = tag.to_ascii_lowercase();
            let document = &page.document;
            let fits = |n: &NodeId| tag == "*" || matches!(document.tag(*n), t if t == lower || t == tag);
            let found = elements(document, document.descendants(node))
                .into_iter()
                .filter(fits)
                .collect();
            list(vm, page, found)
        }),
        ("getElementsByClassName", 1, |vm, page, call| {
            let node = this(vm, &call)?;
            let names = text(vm, page, &call, 0)?;
            let names: Vec<&str> = names.split_ascii_whitespace().collect();
            let has = |n: &NodeId| {
                let element = page.document.element(*n);
                !names.is_empty() && element.is_some_and(|e| names.iter().all(|w| e.classes.iter().any(|c| *c == *w)))
            };
            let found = page.document.descendants(node).filter(has).collect();
            list(vm, page, found)
        }),
    ];
    vm.methods(on, methods);
}

fn give_markup(vm: &mut Machine, page: &mut Page, call: &Call) -> Outcome<(NodeId, String)> {
    let node = this(vm, call)?;
    let value = vm.arg(call, 0);
    let markup = if value.is_nullish() {
        String::new()
    } else {
        vm.to_text(page, &value)?.to_string()
    };
    Ok((node, markup))
}

pub fn install_elements(vm: &mut Machine, on: Obj) {
    vm.getter(
        on,
        "tagName",
        |vm, page, call| {
            let node = this(vm, &call)?;
            Ok(node_name(&page.document, node).into())
        },
        None,
    );
    vm.getter(
        on,
        "localName",
        |vm, page, call| {
            let node = this(vm, &call)?;
            Ok(page.document.tag(node).into())
        },
        None,
    );
    vm.getter(
        on,
        "children",
        |vm, page, call| {
            let node = this(vm, &call)?;
            let found = page.document.child_elements(node).collect();
            list(vm, page, found)
        },
        None,
    );
    vm.getter(
        on,
        "childElementCount",
        |vm, page, call| {
            let node = this(vm, &call)?;
            Ok(page.document.child_elements(node).count().into())
        },
        None,
    );
    vm.getter(
        on,
        "innerHTML",
        |vm, page, call| {
            let node = this(vm, &call)?;
            Ok(html::inner_html(&page.document, node).into())
        },
        Some(|vm, page, call| {
            let (node, markup) = give_markup(vm, page, &call)?;
            let context = markup_context(page, node);
            let fragment = parse_into(vm, page, &context, &markup)?;
            replace_children(vm, page, node, Some(fragment))?;
            Ok(Value::Undefined)
        }),
    );
    vm.getter(
        on,
        "outerHTML",
        |vm, page, call| {
            let node = this(vm, &call)?;
            Ok(html::outer_html(&page.document, node).into())
        },
        Some(|vm, page, call| {
            let (node, markup) = give_markup(vm, page, &call)?;
            if let Some(parent) = page.document.parent(node) {
                let context = markup_context(page, parent);
                let fragment = parse_into(vm, page, &context, &markup)?;
                insert(vm, page, parent, fragment, Some(node))?;
                detach(vm, page, node);
            }
            Ok(Value::Undefined)
        }),
    );
    let methods: &[Method] = &[
        ("getAttribute", 1, |vm, page, call| {
            let node = this(vm, &call)?;
            let name = text(vm, page, &call, 0)?;
            let found = page.document.attribute(node, &name);
            let found = found.or_else(|| page.document.attribute(node, &name.to_ascii_lowercase()));
            Ok(found.map_or(Value::Null, Value::from))
        }),
        ("setAttribute", 2, |vm, page, call| {
            let node = this(vm, &call)?;
            let (name, value) = (text(vm, page, &call, 0)?, text(vm, page, &call, 1)?);
            if name.is_empty() || name.contains([' ', '>', '/', '=', '"', '\'']) {
                return vm.type_error(format!("'{name}' is not a valid attribute name"));
            }
            change_attribute(vm, page, node, &name.to_ascii_lowercase(), Some(&value));
            Ok(Value::Undefined)
        }),
        ("removeAttribute", 1, |vm, page, call| {
            let node = this(vm, &call)?;
            let name = text(vm, page, &call, 0)?.to_ascii_lowercase();
            change_attribute(vm, page, node, &name, None);
            Ok(Value::Undefined)
        }),
        ("hasAttribute", 1, |vm, page, call| {
            let node = this(vm, &call)?;
            let name = text(vm, page, &call, 0)?.to_ascii_lowercase();
            Ok(page.document.attribute(node, &name).is_some().into())
        }),
        ("getAttributeNames", 0, |vm, page, call| {
            let node = this(vm, &call)?;
            let names = page
                .document
                .element(node)
                .map(|e| e.attributes.iter().map(|a| a.0.as_str().into()).collect());
            Ok(vm.array(names.unwrap_or_default()).into())
        }),
        ("matches", 1, |vm, page, call| {
            let node = this(vm, &call)?;
            let list = selectors(vm, page, &call)?;
            Ok(fits(page, node, &list, node).into())
        }),
        ("closest", 1, |vm, page, call| {
            let node = this(vm, &call)?;
            let list = selectors(vm, page, &call)?;
            let found = page.document.ancestors(node).find(|a| fits(page, *a, &list, node));
            wrapped(vm, page, found)
        }),
        ("insertAdjacentHTML", 2, |vm, page, call| {
            let node = this(vm, &call)?;
            let place = text(vm, page, &call, 0)?.to_ascii_lowercase();
            let markup = text(vm, page, &call, 1)?;
            let (parent, before) = match place.as_str() {
                "beforebegin" => (page.document.parent(node), Some(node)),
                "afterbegin" => (Some(node), page.document.node(node).first_child),
                "beforeend" => (Some(node), None),
                "afterend" => (page.document.parent(node), page.document.node(node).next),
                _ => return vm.type_error("The position is not valid"),
            };
            if let Some(parent) = parent {
                let context = markup_context(page, parent);
                let fragment = parse_into(vm, page, &context, &markup)?;
                insert(vm, page, parent, fragment, before)?;
            }
            Ok(Value::Undefined)
        }),
    ];
    vm.methods(on, methods);
}
