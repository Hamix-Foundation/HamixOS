use std::collections::BTreeMap;
use std::rc::Rc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use hxweb_js::{Host, Obj, Outcome, Value, Vm};
use hxweb_wire::{Failure, Response, Url};

use crate::atom::{QuickMap, QuickSet};
use crate::dom::{Content, Element, NodeId, ROOT};
use crate::html;
use crate::page::{Page, WorkerJob};
use crate::tab::FRAME;

mod computed;
pub mod natives;
pub mod nodes;
pub mod policy;
mod secrets;

use policy::Policy;

const PRELUDE: &str = include_str!("dom.js");
const SCRIPT_TIME: Duration = Duration::from_secs(6);
const SLICE: Duration = Duration::from_millis(60);
const MAX_TIMERS: usize = 10_000;
const LEAST_REPEAT: Duration = Duration::from_millis(4);
const HIDDEN_PAUSE: Duration = Duration::from_secs(1);
const MAX_FORCED: Duration = Duration::from_millis(2000);
const MAX_LOG: usize = 600;
const MAX_LOGS: u32 = 200;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Stage {
    Loading,
    Interactive,
    Ready,
    Complete,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Turn {
    Blocking,
    Deferred,
    Free,
}

enum Code {
    Waiting,
    Ready(String),
    Module,
    Failed,
}

struct Script {
    node: NodeId,
    turn: Turn,
    code: Code,
    is_external: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ScriptKind {
    Classic,
    Module,
    Map,
}

struct ModuleTask {
    node: NodeId,
    kind: &'static str,
    source: String,
    nonce: Option<String>,
}

struct Timer {
    due: Instant,
    every: Option<Duration>,
    callback: Value,
    arguments: Vec<Value>,
}

pub enum Effect {
    Navigate(Url),
    Jump(Url, Url),
    Reload,
    Address(Url, bool),
    Scroll(f32),
    ScrollBox(NodeId, i32),
    Focus(Option<NodeId>),
    Mark(NodeId, (usize, usize)),
    Copy(Option<String>),
    Submit(NodeId, Option<NodeId>),
    Activate(NodeId),
    OpenTab(Url),
    Go(u32, Url),
    Work(WorkerJob),
    Unwork(u32),
    Log(String),
}

pub struct Web {
    wrappers: QuickMap<NodeId, Obj>,
    pub child_lists: (u64, QuickMap<NodeId, Value>),
    shapes: QuickMap<String, Obj>,
    hooks: Value,
    timers: BTreeMap<u32, Timer>,
    frame: Option<Value>,
    framed: Instant,
    rested: Instant,
    last_timer: u32,
    scripts: Vec<Script>,
    modules: Vec<ModuleTask>,
    started: QuickSet<NodeId>,
    calls: QuickMap<u32, Value>,
    watched: Vec<(Rc<str>, NodeId)>,
    links: Vec<(NodeId, bool)>,
    hints: Vec<(NodeId, String)>,
    settled: Vec<NodeId>,
    current: Option<NodeId>,
    is_writing: bool,
    written: usize,
    listened: QuickSet<String>,
    records: Vec<[Value; 5]>,
    observed: QuickSet<NodeId>,
    pub stage: Stage,
    pub effects: Vec<Effect>,
    pub policy: Policy,
    pub top: f32,
    pub captured: Option<NodeId>,
    pub scrolled: QuickMap<NodeId, i32>,
    opened: Instant,
    forced: Duration,
    logs: u32,
}

pub type Machine = Vm<Page>;

impl Host for Page {
    fn named(&mut self, vm: &mut Machine, name: &str) -> Option<Value> {
        if name.is_empty() {
            return None;
        }
        let window = self.home.kin.borrow().named(self.home.window, name);
        if let Some(window) = window {
            let hooks = self.web.as_ref()?.hooks.clone();
            let find = vm.get_named(self, &hooks, "window").ok()?;
            return vm.call(self, &find, Value::Undefined, &[f64::from(window).into()]).ok();
        }
        let node = self.document.by_id(name)?;
        Some(self.wrap(vm, node))
    }

    fn trace(&self, out: &mut Vec<Value>) {
        let Some(web) = &self.web else {
            return;
        };
        out.push(web.hooks.clone());
        out.extend(
            web.wrappers
                .values()
                .chain(web.shapes.values())
                .map(|o| Value::Object(*o)),
        );
        out.extend(web.calls.values().cloned());
        out.extend(web.child_lists.1.values().cloned());
        out.extend(web.frame.clone());
        for timer in web.timers.values() {
            out.push(timer.callback.clone());
            out.extend(timer.arguments.iter().cloned());
        }
        out.extend(web.records.iter().flatten().cloned());
    }
}

fn script_kind(element: &Element) -> Option<ScriptKind> {
    let language = element.get("language").map(|l| format!("text/{l}"));
    let kind = element.get("type").or(language.as_deref()).unwrap_or("");
    match kind.trim().to_ascii_lowercase().as_str() {
        ""
        | "text/javascript"
        | "application/javascript"
        | "application/x-javascript"
        | "text/ecmascript"
        | "application/ecmascript" => (!element.has("nomodule")).then_some(ScriptKind::Classic),
        "module" => Some(ScriptKind::Module),
        "importmap" => Some(ScriptKind::Map),
        _ => None,
    }
}

impl Web {
    fn new(policy: Policy) -> Self {
        Self {
            wrappers: QuickMap::default(),
            child_lists: (0, QuickMap::default()),
            shapes: QuickMap::default(),
            hooks: Value::Undefined,
            timers: BTreeMap::new(),
            frame: None,
            framed: Instant::now(),
            rested: Instant::now(),
            last_timer: 0,
            scripts: Vec::new(),
            modules: Vec::new(),
            started: QuickSet::default(),
            calls: QuickMap::default(),
            watched: Vec::new(),
            links: Vec::new(),
            hints: Vec::new(),
            settled: Vec::new(),
            current: None,
            is_writing: false,
            written: 0,
            listened: QuickSet::default(),
            records: Vec::new(),
            observed: QuickSet::default(),
            stage: Stage::Loading,
            effects: Vec::new(),
            policy,
            top: 0.0,
            captured: None,
            scrolled: QuickMap::default(),
            opened: Instant::now(),
            forced: Duration::ZERO,
            logs: 0,
        }
    }

    fn log(&mut self, text: &str) {
        if self.logs < MAX_LOGS {
            self.logs += 1;
            self.effects.push(Effect::Log(text.chars().take(MAX_LOG).collect()));
        }
    }

    fn plan(&mut self, node: NodeId, kind: &'static str, source: String, nonce: Option<String>) {
        self.modules.push(ModuleTask {
            node,
            kind,
            source,
            nonce,
        });
    }

    fn next_script(&self) -> Option<usize> {
        let is_settled = |s: &Script| !matches!(s.code, Code::Waiting);
        if let Some(free) = self.scripts.iter().position(|s| s.turn == Turn::Free && is_settled(s)) {
            return Some(free);
        }
        let turn = match self.stage {
            Stage::Loading => Turn::Blocking,
            _ => Turn::Deferred,
        };
        let first = self.scripts.iter().position(|s| s.turn == turn)?;
        is_settled(&self.scripts[first]).then_some(first)
    }

    fn queue(&mut self, script: Script) {
        if self.is_writing && script.turn == Turn::Blocking {
            let place = self.written.min(self.scripts.len());
            self.scripts.insert(place, script);
            self.written = place + 1;
        } else {
            self.scripts.push(script);
        }
    }

    fn is_done(&self, turn: Turn) -> bool {
        self.scripts.iter().all(|s| s.turn != turn)
    }
}

impl Page {
    pub fn begin_scripts(&mut self, response: &Response) {
        let mut policy = self.home.inherited.take().unwrap_or_default();
        let headers = response
            .headers
            .iter()
            .filter(|h| h.0.eq_ignore_ascii_case("content-security-policy"));
        headers.for_each(|h| policy.add(&h.1));
        for node in self.document.descendants(ROOT) {
            let kind = self.document.attribute(node, "http-equiv");
            if self.document.is(node, "meta")
                && kind.is_some_and(|k| k.eq_ignore_ascii_case("content-security-policy"))
                && let Some(text) = self.document.attribute(node, "content")
            {
                policy.add(text);
            }
        }
        if !policy.allows_base(&self.resources.base, &self.url) {
            self.resources.base = self.url.clone();
        }
        self.web = Some(Box::new(Web::new(policy)));
        let mut machine = Box::new(Vm::new(self));
        machine.limit(SCRIPT_TIME);
        machine.seed(natives::entropy());
        match natives::install(&mut machine, self) {
            Ok(hooks) => {
                if let Some(web) = &mut self.web {
                    web.hooks = hooks;
                }
                self.machine = Some(machine);
            }
            Err(error) => {
                let text = machine.describe(self, &error);
                self.log(&format!("the scripts are off: {text}"));
                return;
            }
        }
        let nodes: Vec<NodeId> = self
            .document
            .descendants(ROOT)
            .filter(|n| self.document.is(*n, "script"))
            .collect();
        for node in nodes {
            self.prepare_script(node, false);
        }
    }

    pub fn begin_worker(&mut self) {
        let Some(job) = self.job.clone() else {
            return;
        };
        let first = job.url.to_string();
        let source = match self.imports.get(&first) {
            Some(Some(source)) => source.clone(),
            Some(None) => return self.log(&format!("the worker {first} cannot be loaded")),
            None => return self.ask_work(&job.url),
        };
        let nothing = Response {
            status: 200,
            url: String::new(),
            headers: Vec::new(),
            cookies: None,
            body: Vec::new(),
        };
        let inherited = self.home.inherited.clone();
        self.home.kin.borrow_mut().forget_letters(self.home.window);
        self.begin_scripts(&nothing);
        self.home.inherited = inherited;
        if let Some(web) = &mut self.web {
            web.stage = Stage::Complete;
        }
        self.with_machine(|vm, page| {
            let arguments = [f64::from(job.port).into(), job.name.into(), first.into()];
            page.hook(vm, "work", &arguments);
            let result = vm.evaluate(page, &source);
            if page.missing.is_none() {
                page.checked(vm, result);
                page.hook(vm, "working", &[]);
            }
        });
        if let Some(url) = self.missing.take() {
            self.web = None;
            self.machine = None;
            return self.ask_work(&url);
        }
        for (port, data) in std::mem::take(&mut self.early_mail) {
            self.call_hook("port", &[f64::from(port).into(), data.into()]);
        }
    }

    pub fn log(&mut self, text: &str) {
        if let Some(web) = &mut self.web {
            web.log(text);
        }
    }

    fn prepare_script(&mut self, node: NodeId, is_inserted: bool) -> Option<String> {
        let web = self.web.as_ref()?;
        let by_script = is_inserted && !web.is_writing;
        let is_immediate = is_inserted && web.written == 0;
        let element = self.document.element(node)?;
        let own = self.url.clone();
        let kind = script_kind(element)?;
        let source = element.get("src").map(String::from);
        let nonce = element.get("nonce").map(String::from);
        let (is_async, is_deferred) = (element.has("async"), element.has("defer"));
        let text = self.document.text_content(node);
        if source.is_none() && text.trim().is_empty() {
            return None;
        }
        if !self.web.as_mut()?.started.insert(node) {
            return None;
        }
        let Some(source) = source else {
            if !self.web.as_ref()?.policy.allows_inline(&text, nonce.as_deref()) {
                self.log("an inline script was blocked by the policy of the page");
                return None;
            }
            if is_immediate && kind == ScriptKind::Classic {
                return Some(text);
            }
            let web = self.web.as_mut()?;
            let (turn, code) = match kind {
                ScriptKind::Classic => (Turn::Blocking, Code::Ready(text)),
                ScriptKind::Map => {
                    web.plan(node, "map", text, nonce);
                    return None;
                }
                ScriptKind::Module => {
                    web.plan(node, "inline", text, nonce);
                    let turn = if by_script || is_async {
                        Turn::Free
                    } else {
                        Turn::Deferred
                    };
                    (turn, Code::Waiting)
                }
            };
            web.queue(Script {
                node,
                turn,
                code,
                is_external: false,
            });
            return None;
        };
        let url = self.resources.base.join(&source).filter(Url::is_loadable)?;
        if !self
            .web
            .as_ref()?
            .policy
            .allows_script(&url, &own, nonce.as_deref(), by_script)
        {
            self.log(&format!("the script {url} was blocked by the policy of the page"));
            return None;
        }
        let turn = match by_script || is_async {
            true => Turn::Free,
            _ if is_deferred || kind == ScriptKind::Module => Turn::Deferred,
            _ => Turn::Blocking,
        };
        self.web.as_mut()?.queue(Script {
            node,
            turn,
            code: Code::Waiting,
            is_external: true,
        });
        match kind {
            ScriptKind::Module => self.web.as_mut()?.plan(node, "url", url.to_string(), nonce),
            _ => self.ask_script(&url.to_string(), node),
        }
        None
    }

    pub fn script_arrived(&mut self, node: NodeId, response: Option<Response>) {
        let code = response.map_or(Code::Failed, |r| {
            let kind = r.header("content-type").unwrap_or("").to_ascii_lowercase();
            let is_foreign =
                kind.starts_with("image/") || kind.starts_with("text/html") || kind.starts_with("text/csv");
            match is_foreign {
                true => Code::Failed,
                false => Code::Ready(html::decode(&r.body, Some(&kind)).into_owned()),
            }
        });
        let scripts = self.web.as_mut().map(|w| &mut w.scripts);
        if let Some(script) =
            scripts.and_then(|s| s.iter_mut().find(|s| s.node == node && matches!(s.code, Code::Waiting)))
        {
            script.code = code;
        }
    }

    fn begin_module(&mut self, task: ModuleTask) {
        self.with_machine(|vm, page| {
            let node = page.wrap(vm, task.node);
            let nonce = task.nonce.map_or(Value::Null, Value::from);
            page.hook(vm, "module", &[node, task.kind.into(), task.source.into(), nonce]);
        });
    }

    fn module_ready(&mut self, node: NodeId) {
        let scripts = self.web.as_mut().map(|w| &mut w.scripts);
        if let Some(script) = scripts.and_then(|s| s.iter_mut().find(|s| s.node == node)) {
            script.code = Code::Module;
        }
    }

    fn hook(&mut self, vm: &mut Machine, name: &str, arguments: &[Value]) {
        let Some(hooks) = self.web.as_ref().map(|w| w.hooks.clone()) else {
            return;
        };
        let result = vm.get_named(self, &hooks, name);
        if let Err(error) = result.and_then(|f| vm.call(self, &f, Value::Undefined, arguments)) {
            self.report(vm, &error);
        }
    }

    pub fn image_settled(&mut self, url: &str) {
        let loaded = !self.resources.has_failed(url);
        let Some(web) = &mut self.web else {
            return;
        };
        let (ready, rest) = std::mem::take(&mut web.watched)
            .into_iter()
            .partition(|(u, _)| **u == *url);
        web.watched = rest;
        let ready: Vec<(Rc<str>, NodeId)> = ready;
        for (_, node) in ready {
            self.fire(Some(node), if loaded { "load" } else { "error" }, &[]);
        }
    }

    pub fn link_settled(&mut self, node: NodeId, is_loaded: bool) {
        if let Some(web) = &mut self.web {
            web.links.push((node, is_loaded));
        }
    }

    pub fn hint_seen(&mut self, node: NodeId, href: &str) {
        let Some(web) = &mut self.web else {
            return;
        };
        if !web.hints.iter().any(|(n, h)| *n == node && h == href) {
            web.hints.push((node, href.to_string()));
            web.links.push((node, true));
        }
    }

    pub fn watch_image(&mut self, node: NodeId, is_new: bool) {
        let Some(url) = self.image_url(node).filter(|u| !u.is_empty()) else {
            return;
        };
        let was_settled = self.picture_of(node).is_some();
        self.want_image(&url, Some(node));
        let is_settled = self.picture_of(node).is_some();
        let Some(web) = &mut self.web else {
            return;
        };
        if is_settled && (is_new || !was_settled) {
            web.settled.push(node);
        } else if !is_settled && !web.watched.contains(&(url.clone(), node)) {
            web.watched.push((url, node));
        }
    }

    pub fn with_machine<T>(&mut self, work: impl FnOnce(&mut Machine, &mut Self) -> T) -> Option<T> {
        let mut machine = self.machine.take()?;
        machine.limit(SCRIPT_TIME);
        if let Some(web) = &mut self.web {
            web.forced = Duration::ZERO;
        }
        let result = work(&mut machine, self);
        machine.run_jobs(self, |vm, page, error| page.complain(vm, "rejected", &error));
        self.deliver_records(&mut machine);
        machine.tidy(self);
        self.machine = Some(machine);
        Some(result)
    }

    fn report(&mut self, vm: &mut Machine, error: &Value) {
        self.complain(vm, "failed", error);
    }

    fn complain(&mut self, vm: &mut Machine, hook: &str, error: &Value) {
        let Some(hooks) = self.web.as_ref().map(|w| w.hooks.clone()) else {
            return;
        };
        let result = vm.get_named(self, &hooks, hook);
        if result
            .and_then(|f| vm.call(self, &f, Value::Undefined, std::slice::from_ref(error)))
            .is_err()
        {
            let text = vm.describe(self, error);
            self.log(&text);
        }
    }

    fn deliver_records(&mut self, vm: &mut Machine) {
        for _ in 0..8 {
            let Some(web) = self.web.as_mut().filter(|w| !w.records.is_empty()) else {
                return;
            };
            let records = std::mem::take(&mut web.records);
            let hooks = web.hooks.clone();
            let records = records.into_iter().map(|r| vm.array(r.to_vec()).into()).collect();
            let records = vm.array(records);
            let result = vm.get_named(self, &hooks, "records");
            if let Err(error) = result.and_then(|f| vm.call(self, &f, Value::Undefined, &[records.into()])) {
                self.report(vm, &error);
            }
            vm.run_jobs(self, |vm, page, error| page.complain(vm, "rejected", &error));
        }
    }

    fn checked(&mut self, vm: &mut Machine, result: Outcome) -> Value {
        result.unwrap_or_else(|error| {
            self.report(vm, &error);
            Value::Undefined
        })
    }

    pub fn call_hook(&mut self, name: &str, arguments: &[Value]) {
        self.with_machine(|vm, page| page.hook(vm, name, arguments));
    }

    pub fn listens(&self, kind: &str) -> bool {
        self.web.as_ref().is_some_and(|w| w.listened.contains(kind))
    }

    pub fn fire(&mut self, target: Option<NodeId>, kind: &str, details: &[(&str, Value)]) -> bool {
        self.with_machine(|vm, page| {
            let Some(hooks) = page.web.as_ref().map(|w| w.hooks.clone()) else {
                return true;
            };
            let target = target.map_or(Value::Undefined, |node| page.wrap(vm, node));
            let init = vm.object();
            for (name, value) in details {
                let key = vm.heap.named(name);
                vm.heap.define(init, key, value.clone(), hxweb_js::heap::PLAIN);
            }
            let result = vm.get_named(page, &hooks, "fire");
            let result = result.and_then(|f| vm.call(page, &f, Value::Undefined, &[target, kind.into(), init.into()]));
            !matches!(page.checked(vm, result), Value::Bool(false))
        })
        .unwrap_or(true)
    }

    pub fn moved(&mut self, old: &str, new: &str) {
        self.with_machine(|vm, page| {
            let Some(hooks) = page.web.as_ref().map(|w| w.hooks.clone()) else {
                return;
            };
            let result = vm.get_named(page, &hooks, "moved");
            let result = result.and_then(|f| vm.call(page, &f, Value::Undefined, &[old.into(), new.into()]));
            page.checked(vm, result);
        });
    }

    fn run_script(&mut self, script: Script) {
        let node = script.node;
        if matches!(script.code, Code::Module) {
            self.with_machine(|vm, page| {
                let node = page.wrap(vm, node);
                page.hook(vm, "launch", &[node]);
            });
            return;
        }
        let is_failed = matches!(script.code, Code::Failed);
        if let Code::Ready(text) = script.code {
            if let Some(web) = &mut self.web {
                web.current = Some(node);
                web.written = 0;
            }
            self.with_machine(|vm, page| {
                let result = vm.evaluate(page, &text);
                page.checked(vm, result);
            });
            if let Some(web) = &mut self.web {
                web.written = 0;
                web.current = None;
            }
        }
        if script.is_external {
            self.fire(Some(node), if is_failed { "error" } else { "load" }, &[]);
        }
    }

    pub fn script_deadline(&self) -> Option<Instant> {
        let web = self.web.as_ref()?;
        self.machine.as_ref()?;
        let is_ready = !web.settled.is_empty()
            || !web.links.is_empty()
            || !web.modules.is_empty()
            || web.next_script().is_some()
            || web.stage != Stage::Complete && self.next_stage().is_some();
        if is_ready {
            return Some(web.opened);
        }
        let timer = web.timers.values().map(|t| t.due).min();
        if self.home.is_hidden.get() {
            return timer.map(|due| due.max(web.rested + HIDDEN_PAUSE));
        }
        timer.into_iter().chain(self.frame_deadline()).min()
    }

    fn frame_deadline(&self) -> Option<Instant> {
        let web = self.web.as_ref().filter(|w| w.frame.is_some())?;
        let is_free = !self.home.is_hidden.get() && !self.resources.surfaces.is_crowded();
        is_free.then(|| web.framed + FRAME)
    }

    pub fn run_frame(&mut self, now: Instant) -> bool {
        if self.machine.is_none() || self.frame_deadline().is_none_or(|due| due > now) {
            return false;
        }
        let Some(web) = &mut self.web else {
            return false;
        };
        let is_late = now > web.framed + FRAME * 2;
        web.framed = if is_late { now } else { web.framed + FRAME };
        let Some(callback) = web.frame.take() else {
            return false;
        };
        self.with_machine(|vm, page| {
            let result = vm.call(page, &callback, Value::Undefined, &[]);
            page.checked(vm, result);
        });
        true
    }

    fn next_stage(&self) -> Option<Stage> {
        let web = self.web.as_ref()?;
        match web.stage {
            Stage::Loading if web.is_done(Turn::Blocking) => Some(Stage::Interactive),
            Stage::Interactive if web.is_done(Turn::Deferred) => Some(Stage::Ready),
            Stage::Ready if web.scripts.is_empty() && !self.is_loading() => Some(Stage::Complete),
            _ => None,
        }
    }

    pub fn run_scripts(&mut self, now: Instant) {
        let until = now + SLICE;
        let mut done = 0;
        while self.machine.is_some() && Instant::now() < until {
            if done > 0 && self.home.urgent.load(Ordering::Relaxed) {
                break;
            }
            done += 1;
            let Some(web) = &mut self.web else {
                return;
            };
            if !web.modules.is_empty() {
                let task = web.modules.remove(0);
                self.begin_module(task);
                continue;
            }
            if let Some(next) = web.next_script() {
                let script = web.scripts.remove(next);
                self.run_script(script);
                continue;
            }
            if let Some(node) = web.settled.pop() {
                let has_failed = self.image_url(node).is_none_or(|u| self.resources.has_failed(&u));
                self.fire(Some(node), if has_failed { "error" } else { "load" }, &[]);
                continue;
            }
            if !web.links.is_empty() {
                let (node, is_loaded) = web.links.remove(0);
                self.fire(Some(node), if is_loaded { "load" } else { "error" }, &[]);
                continue;
            }
            if let Some(stage) = self.next_stage() {
                if let Some(web) = &mut self.web {
                    web.stage = stage;
                }
                self.enter_stage(stage);
                continue;
            }
            if !self.run_timer(now) {
                break;
            }
        }
        if let Some(web) = &mut self.web {
            web.rested = now;
        }
    }

    fn enter_stage(&mut self, stage: Stage) {
        match stage {
            Stage::Loading => {}
            Stage::Interactive => {
                self.fire(Some(ROOT), "readystatechange", &[]);
            }
            Stage::Ready => {
                self.fire(Some(ROOT), "DOMContentLoaded", &[("bubbles", true.into())]);
            }
            Stage::Complete => {
                self.fire(Some(ROOT), "readystatechange", &[]);
                self.fire(None, "load", &[]);
                self.fire(None, "pageshow", &[]);
            }
        }
    }

    fn run_timer(&mut self, now: Instant) -> bool {
        let Some(web) = &mut self.web else {
            return false;
        };
        let due = web
            .timers
            .iter()
            .filter(|(_, t)| t.due <= now)
            .min_by_key(|(id, t)| (t.due, **id));
        let Some(id) = due.map(|(id, _)| *id) else {
            return false;
        };
        let (callback, arguments) = match web.timers.get_mut(&id) {
            Some(timer) if timer.every.is_some() => {
                timer.due = now + timer.every.unwrap_or(LEAST_REPEAT);
                (timer.callback.clone(), timer.arguments.clone())
            }
            _ => match web.timers.remove(&id) {
                Some(timer) => (timer.callback, timer.arguments),
                None => return false,
            },
        };
        self.with_machine(|vm, page| {
            let result = match &callback {
                Value::String(text) => match page.web.as_ref().is_some_and(|w| w.policy.allows_eval()) {
                    true => vm.evaluate(page, &text.to_string()),
                    false => Ok(Value::Undefined),
                },
                callback => vm.call(page, callback, Value::Undefined, &arguments),
            };
            page.checked(vm, result);
        });
        true
    }

    fn start_call(&mut self, vm: &mut Machine, request: natives::Asked) -> Option<u32> {
        let url = self.resources.base.join(&request.url).filter(Url::is_loadable);
        let own = self.url.clone();
        let is_allowed = |url: &Url| self.web.as_ref().is_some_and(|w| w.policy.allows_connection(url, &own));
        let Some(url) = url.filter(is_allowed) else {
            self.log(&format!("the request to {} is not allowed", request.url));
            vm.enqueue(request.callback);
            return None;
        };
        let callback = request.callback.clone();
        let id = self.ask_data(&url.to_string(), request);
        self.web.as_mut()?.calls.insert(id, callback);
        Some(id)
    }

    fn start_source(&mut self, vm: &mut Machine, url: &str, nonce: Option<&str>, callback: Value) {
        let own = self.url.clone();
        let is_allowed = |url: &Url| {
            let policy = self.web.as_ref().map(|w| &w.policy);
            policy.is_some_and(|p| p.allows_script(url, &own, nonce, true))
        };
        let Some(url) = Url::parse(url).filter(Url::is_loadable).filter(is_allowed) else {
            self.log(&format!("the module {url} is not allowed"));
            vm.enqueue(callback);
            return;
        };
        let id = self.ask_module(&url.to_string());
        if let Some(web) = &mut self.web {
            web.calls.insert(id, callback);
        }
    }

    pub fn call_arrived(&mut self, id: u32, outcome: Result<Response, (Failure, String)>) {
        let Some(callback) = self.web.as_mut().and_then(|w| w.calls.remove(&id)) else {
            return;
        };
        self.with_machine(|vm, page| {
            let arguments = match outcome {
                Ok(response) => {
                    let mut headers = Vec::new();
                    for (name, value) in &response.headers {
                        let pair = vec![name.as_str().into(), value.as_str().into()];
                        headers.push(vm.array(pair).into());
                    }
                    let headers = vm.array(headers);
                    let body = vm.buffer(response.body);
                    vec![
                        f64::from(response.status).into(),
                        response.url.into(),
                        headers.into(),
                        body.into(),
                    ]
                }
                Err(_) => Vec::new(),
            };
            let result = vm.call(page, &callback, Value::Undefined, &arguments);
            page.checked(vm, result);
        });
    }

    pub fn wrap(&mut self, vm: &mut Machine, node: NodeId) -> Value {
        let Some(web) = &mut self.web else {
            return Value::Null;
        };
        if let Some(known) = web.wrappers.get(&node) {
            return (*known).into();
        }
        let kind = match &self.document.node(node).content {
            Content::Document => "#document",
            Content::Doctype(_) => "#doctype",
            Content::Text(_) => "#text",
            Content::Comment(_) => "#comment",
            Content::Fragment if self.document.host(node).is_some() => "#shadow",
            Content::Fragment => "#fragment",
            Content::Element(element) if element.foreign => {
                let own = format!("svg:{}", element.tag.as_str());
                if let Some(shape) = web.shapes.get(&own).copied() {
                    let made = vm
                        .heap
                        .alloc(Some(shape), hxweb_js::heap::Kind::Host(nodes::NODE, node.0));
                    web.wrappers.insert(node, made);
                    return made.into();
                }
                "#svg"
            }
            Content::Element(element) => element.tag.as_str(),
        };
        let shape = web.shapes.get(kind).or_else(|| web.shapes.get("#element")).copied();
        let made = vm.heap.alloc(shape, hxweb_js::heap::Kind::Host(nodes::NODE, node.0));
        web.wrappers.insert(node, made);
        made.into()
    }

    fn ensure_layout(&mut self) {
        if !self.is_stale() {
            return;
        }
        if self.web.as_ref().is_none_or(|w| w.forced >= MAX_FORCED) {
            return;
        }
        let started = Instant::now();
        self.measure();
        if let Some(web) = &mut self.web {
            web.forced += started.elapsed();
        }
    }
}
