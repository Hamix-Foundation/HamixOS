use std::cell::RefCell;
use std::cmp::Ordering;
use std::collections::{HashMap, VecDeque};
use std::rc::Rc;
use std::time::{Duration, Instant};

use crate::ast::Binary;
use crate::big::{Big, Bitwise};
use crate::code::{ABSENT, Cache, Closure, MemberKind, OWN_HOLDER, Op, Proto, Site, Ways};
use crate::heap::{
    HIDDEN, Heap, Key, Kind, PLAIN, PromiseState, QuickMap, Reaction, WRITABLE, Walk, reach, reach_all, reach_cells,
};
use crate::jit;
use crate::number;
use crate::regex::{Captures, Regex};
use crate::value::{Obj, Shared, Str, Value};

const MAX_FRAMES: usize = 9000;
const MAX_NESTED: u32 = 1500;
const MAX_STACK: usize = 1 << 21;
const MAX_LIVE: usize = 4_000_000;
const CHECK_EVERY: u32 = 20_000;
const GLOBAL_MARK: u32 = 0;
const MAX_LINE_TABLES: usize = 16;
const KINDS: [&str; 7] = [
    "undefined",
    "boolean",
    "number",
    "string",
    "symbol",
    "bigint",
    "function",
];
pub const MAX_TEXT: usize = 1 << 27;

pub type Outcome<T = Value> = Result<T, Value>;
pub type Native<H> = fn(&mut Vm<H>, &mut H, Call) -> Outcome;

pub trait Host: Sized {
    fn trace(&self, out: &mut Vec<Value>);

    fn named(&mut self, _: &mut Vm<Self>, _: &str) -> Option<Value> {
        None
    }
}

impl Host for () {
    fn trace(&self, _: &mut Vec<Value>) {}
}

const UNREADY_THIS: &str = "Must call super constructor before accessing 'this'";

#[derive(Clone)]
pub struct Call {
    pub this: Value,
    pub new_target: Option<Obj>,
    pub callee: Obj,
    pub(crate) base: usize,
    pub count: usize,
}

pub struct Frame {
    proto: Rc<Proto>,
    cells: Rc<[Shared]>,
    pc: usize,
    base: usize,
    floor: usize,
    this: Value,
    callee: Obj,
    home: Option<Obj>,
    new_target: Option<Obj>,
    rare: Option<Box<Rare>>,
}

#[derive(Default)]
struct Rare {
    arguments: Vec<Value>,
    tries: Vec<(u32, usize, bool)>,
    coroutine: Option<Obj>,
    promise: Option<Obj>,
    returning: Option<Value>,
}

pub struct Suspended {
    frame: Frame,
    stack: Vec<Value>,
    is_fresh: bool,
}

impl Frame {
    fn trace(&self, out: &mut Vec<Obj>) {
        reach_cells(&self.cells, out);
        reach_all([&self.this], out);
        let objects = [Some(self.callee), self.home, self.new_target];
        out.extend(objects.into_iter().flatten());
        if let Some(rare) = &self.rare {
            reach_all(rare.arguments.iter().chain(&rare.returning), out);
            out.extend([rare.coroutine, rare.promise].into_iter().flatten());
        }
    }

    fn rare(&mut self) -> &mut Rare {
        self.rare.get_or_insert_default()
    }

    fn arguments(&self) -> &[Value] {
        self.rare.as_ref().map_or(&[], |r| &r.arguments)
    }

    fn coroutine(&self) -> Option<Obj> {
        self.rare.as_ref()?.coroutine
    }

    fn promise(&self) -> Option<Obj> {
        self.rare.as_ref()?.promise
    }
}

impl Suspended {
    pub fn trace(&self, out: &mut Vec<Obj>) {
        self.frame.trace(out);
        reach_all(&self.stack, out);
    }
}

enum Exit {
    Return(Value),
    Yield(Value),
    Await(Value),
}

pub enum Resume {
    Next(Value),
    Throw(Value),
    Return(Value),
}

enum Job {
    React(Reaction, Value, bool),
    Adopt(Obj, Value, Value),
    Call(Value),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fault {
    Type,
    Range,
    Reference,
    Syntax,
}

pub struct Known {
    pub length: Key,
    pub name: Key,
    pub prototype: Key,
    pub constructor: Key,
    pub message: Key,
    pub stack: Key,
    pub cause: Key,
    pub value: Key,
    pub done: Key,
    pub next: Key,
    pub then: Key,
    pub index: Key,
    pub input: Key,
    pub groups: Key,
    pub last_index: Key,
    pub to_string: Key,
    pub value_of: Key,
    pub to_json: Key,
    pub returns: Key,
    pub get: Key,
    pub set: Key,
    pub proto: Key,
}

#[derive(Default)]
pub struct Protos {
    pub object: Option<Obj>,
    pub function: Option<Obj>,
    pub array: Option<Obj>,
    pub string: Option<Obj>,
    pub number: Option<Obj>,
    pub boolean: Option<Obj>,
    pub symbol: Option<Obj>,
    pub big: Option<Obj>,
    pub error: Option<Obj>,
    pub type_error: Option<Obj>,
    pub range_error: Option<Obj>,
    pub reference_error: Option<Obj>,
    pub syntax_error: Option<Obj>,
    pub date: Option<Obj>,
    pub regex: Option<Obj>,
    pub map: Option<Obj>,
    pub set: Option<Obj>,
    pub weak_map: Option<Obj>,
    pub weak_set: Option<Obj>,
    pub promise: Option<Obj>,
    pub generator: Option<Obj>,
    pub async_generator: Option<Obj>,
    pub walker: Option<Obj>,
    pub buffer: Option<Obj>,
    pub typed: Vec<Obj>,
    pub regex_exec: Option<Obj>,
    pub array_class: Option<Obj>,
}

#[derive(Clone, Copy)]
pub struct Symbols {
    pub iterator: u32,
    pub async_iterator: u32,
    pub has_instance: u32,
    pub to_primitive: u32,
    pub to_string_tag: u32,
    pub species: u32,
    pub is_concat_spreadable: u32,
    pub unscopables: u32,
}

pub struct Vm<H: Host> {
    pub heap: Heap,
    pub global: Obj,
    pub protos: Protos,
    pub known: Known,
    pub symbols: Symbols,
    pub registry: QuickMap<u32, u32>,
    natives: Vec<Native<H>>,
    forwards: (u32, u32),
    pub(crate) native_info: Vec<(Str, u32)>,
    lexicals: Obj,
    consts: Vec<u32>,
    globals_epoch: u32,
    stack: Vec<Value>,
    frames: Vec<Frame>,
    jobs: VecDeque<Job>,
    pub pinned: Vec<Value>,
    templates: Vec<Value>,
    pub(crate) regexes: HashMap<(Str, Str), Rc<Regex>>,
    pub(crate) last_match: Option<(Str, Captures)>,
    line_starts: LineStarts,
    no_cells: Rc<[Shared]>,
    pub(crate) eval: Option<Obj>,
    kinds: [Str; KINDS.len() + 1],
    nested: u32,
    budget: u32,
    deadline: Option<Instant>,
    terminated: bool,
    pub(crate) prelude: Option<Rc<str>>,
    pub(crate) seed: u64,
}

type LineStarts = VecDeque<(Rc<str>, Vec<u32>)>;

fn line_of(known: &mut LineStarts, source: &Rc<str>, offset: usize) -> usize {
    if !known.iter().any(|(text, _)| Rc::ptr_eq(text, source)) {
        let breaks = source.bytes().enumerate().filter(|(_, b)| *b == b'\n');
        known.push_front((source.clone(), breaks.map(|(at, _)| at as u32).collect()));
        known.truncate(MAX_LINE_TABLES);
    }
    let found = known.iter().find(|(text, _)| Rc::ptr_eq(text, source));
    1 + found.map_or(0, |(_, breaks)| breaks.partition_point(|at| (*at as usize) < offset))
}

macro_rules! top {
    ($self:ident) => {
        $self.stack.last().cloned().unwrap_or_default()
    };
}

impl<H: Host> Vm<H> {
    pub(crate) fn bare() -> Self {
        let mut heap = Heap::default();
        let mut named = |text: &str| heap.named(text);
        let known = Known {
            length: named("length"),
            name: named("name"),
            prototype: named("prototype"),
            constructor: named("constructor"),
            message: named("message"),
            stack: named("stack"),
            cause: named("cause"),
            value: named("value"),
            done: named("done"),
            next: named("next"),
            then: named("then"),
            index: named("index"),
            input: named("input"),
            groups: named("groups"),
            last_index: named("lastIndex"),
            to_string: named("toString"),
            value_of: named("valueOf"),
            to_json: named("toJSON"),
            returns: named("return"),
            get: named("get"),
            set: named("set"),
            proto: named("__proto__"),
        };
        let symbols = Symbols {
            iterator: heap.symbol("Symbol.iterator"),
            async_iterator: heap.symbol("Symbol.asyncIterator"),
            has_instance: heap.symbol("Symbol.hasInstance"),
            to_primitive: heap.symbol("Symbol.toPrimitive"),
            to_string_tag: heap.symbol("Symbol.toStringTag"),
            species: heap.symbol("Symbol.species"),
            is_concat_spreadable: heap.symbol("Symbol.isConcatSpreadable"),
            unscopables: heap.symbol("Symbol.unscopables"),
        };
        let object = heap.alloc(None, Kind::Plain);
        let function = heap.alloc(Some(object), Kind::Plain);
        let global = heap.alloc(Some(object), Kind::Plain);
        let lexicals = heap.alloc(None, Kind::Plain);
        Self {
            heap,
            global,
            protos: Protos {
                object: Some(object),
                function: Some(function),
                ..Protos::default()
            },
            known,
            symbols,
            registry: QuickMap::default(),
            natives: Vec::new(),
            forwards: (u32::MAX, u32::MAX),
            native_info: Vec::new(),
            lexicals,
            consts: Vec::new(),
            globals_epoch: 1,
            stack: Vec::with_capacity(4096),
            frames: Vec::new(),
            jobs: VecDeque::new(),
            pinned: Vec::new(),
            templates: Vec::new(),
            regexes: HashMap::new(),
            last_match: None,
            line_starts: LineStarts::new(),
            no_cells: Rc::from([]),
            eval: None,
            kinds: std::array::from_fn(|i| KINDS.get(i).copied().unwrap_or("object").into()),
            nested: 0,
            budget: CHECK_EVERY,
            deadline: None,
            terminated: false,
            prelude: None,
            seed: 0x9e37_79b9_7f4a_7c15,
        }
    }

    pub fn limit(&mut self, time: Duration) {
        self.deadline = Instant::now().checked_add(time);
        self.terminated = false;
    }

    pub const fn is_terminated(&self) -> bool {
        self.terminated
    }

    pub fn arg(&self, call: &Call, index: usize) -> Value {
        if index < call.count {
            self.stack[call.base + index].clone()
        } else {
            Value::Undefined
        }
    }

    pub fn args(&self, call: &Call, from: usize) -> Vec<Value> {
        self.stack[call.base + from.min(call.count)..call.base + call.count].to_vec()
    }

    pub fn fault(&mut self, fault: Fault, message: impl Into<Str>) -> Value {
        let proto = match fault {
            Fault::Type => self.protos.type_error,
            Fault::Range => self.protos.range_error,
            Fault::Reference => self.protos.reference_error,
            Fault::Syntax => self.protos.syntax_error,
        };
        let error = self.heap.alloc(proto, Kind::Error);
        let key = self.known.message;
        self.heap.define(error, key, Value::String(message.into()), HIDDEN);
        self.add_stack(error);
        error.into()
    }

    pub fn type_error<T>(&mut self, message: impl Into<Str>) -> Outcome<T> {
        Err(self.fault(Fault::Type, message))
    }

    pub fn range_error<T>(&mut self, message: impl Into<Str>) -> Outcome<T> {
        Err(self.fault(Fault::Range, message))
    }

    pub fn add_stack(&mut self, error: Obj) {
        let mut text = String::new();
        for frame in self.frames.iter().rev().take(10) {
            let name = if frame.proto.name.is_empty() {
                "<anonymous>"
            } else {
                &*frame.proto.name
            };
            let at = frame.proto.places.partition_point(|p| p.0 as usize <= frame.pc);
            let offset = at
                .checked_sub(1)
                .map_or(frame.proto.text.0, |i| frame.proto.places[i].1) as usize;
            let line = line_of(&mut self.line_starts, &frame.proto.source, offset);
            text.push_str(&format!("    at {name} (script:{line}:{offset})\n"));
        }
        let key = self.known.stack;
        self.heap.define(error, key, text.into(), HIDDEN);
    }

    pub fn describe(&mut self, host: &mut H, value: &Value) -> String {
        if let Some(error) = value.object().filter(|o| matches!(self.heap.get(*o).kind, Kind::Error)) {
            let stack = self.known.stack;
            let text = self.to_text(host, value).map(|t| t.to_string()).unwrap_or_default();
            let trace = self.get(host, &error.into(), stack);
            let trace = trace.and_then(|t| self.to_text(host, &t));
            return format!(
                "{text}\n{}",
                trace.map(|t| t.to_string()).unwrap_or_default().trim_end()
            );
        }
        self.to_text(host, value)
            .map_or_else(|_| "an unknown error".into(), |t| t.to_string())
    }

    pub fn object(&mut self) -> Obj {
        self.heap.alloc(self.protos.object, Kind::Plain)
    }

    pub fn array(&mut self, elements: Vec<Value>) -> Obj {
        let array = self.heap.alloc(self.protos.array, Kind::Array);
        self.heap.live += elements.len() / 8;
        self.heap.get_mut(array).elements = elements;
        array
    }

    pub fn native(&mut self, name: &str, length: u32, native: Native<H>) -> Obj {
        self.natives.push(native);
        self.native_info.push((name.into(), length));
        let id = self.natives.len() as u32 - 1;
        let function = self.heap.alloc(self.protos.function, Kind::Native(id));
        let (name_key, length_key) = (self.known.name, self.known.length);
        self.heap
            .define(function, name_key, name.into(), crate::heap::CONFIGURABLE);
        self.heap.define(
            function,
            length_key,
            f64::from(length).into(),
            crate::heap::CONFIGURABLE,
        );
        function
    }

    pub fn method(&mut self, on: Obj, name: &str, length: u32, native: Native<H>) {
        let function = self.native(name, length, native);
        let key = self.heap.named(name);
        self.heap.define(on, key, function.into(), HIDDEN);
    }

    pub fn getter(&mut self, on: Obj, name: &str, get: Native<H>, set: Option<Native<H>>) {
        let get = self.native(name, 0, get);
        let set = set.map_or(Value::Undefined, |set| self.native(name, 1, set).into());
        let key = self.heap.named(name);
        let pair = Value::Accessor(Rc::new((get.into(), set)));
        self.heap
            .define(on, key, pair, crate::heap::CONFIGURABLE | crate::heap::ENUMERABLE);
    }

    pub fn set_global(&mut self, name: &str, value: Value) {
        let key = self.heap.named(name);
        self.heap.define(self.global, key, value, HIDDEN);
        self.globals_epoch += 1;
    }

    pub fn is_callable(&self, value: &Value) -> bool {
        value.object().is_some_and(|o| self.heap.get(o).is_callable())
    }

    fn proto_of(&self, value: &Value) -> Option<Obj> {
        match value {
            Value::Object(o) => Some(*o),
            Value::String(_) => self.protos.string,
            Value::Number(_) => self.protos.number,
            Value::Bool(_) => self.protos.boolean,
            Value::Symbol(_) => self.protos.symbol,
            Value::Big(_) => self.protos.big,
            _ => None,
        }
    }

    fn materialize(&mut self, obj: Obj) {
        let Kind::Function(closure) = &mut self.heap.get_mut(obj).kind else {
            return;
        };
        if std::mem::replace(&mut closure.is_ready, true) {
            return;
        }
        let proto = closure.proto.clone();
        let (length, name, prototype) = (self.known.length, self.known.name, self.known.prototype);
        let flags = crate::heap::CONFIGURABLE;
        if self.heap.find(obj, length).is_none() {
            self.heap.define(obj, length, f64::from(proto.length).into(), flags);
        }
        if self.heap.find(obj, name).is_none() {
            self.heap.define(obj, name, Value::from(&*proto.name), flags);
        }
        if self.heap.find(obj, prototype).is_some() {
            return;
        }
        if proto.is_generator {
            let parent = if proto.is_async {
                self.protos.async_generator
            } else {
                self.protos.generator
            };
            let holder = self.heap.alloc(parent, Kind::Plain);
            self.heap.define(obj, prototype, holder.into(), WRITABLE);
        } else if proto.is_constructor {
            let holder = self.object();
            let constructor = self.known.constructor;
            self.heap.define(holder, constructor, obj.into(), HIDDEN);
            self.heap.define(obj, prototype, holder.into(), WRITABLE);
        }
    }

    pub fn get_own(&mut self, obj: Obj, key: Key) -> Option<(Value, u8)> {
        let object = self.heap.get(obj);
        if let Key::Index(index) = key {
            if let Some(value) = object
                .elements
                .get(index as usize)
                .filter(|v| !matches!(v, Value::Hole))
            {
                let flags = if object.frozen { crate::heap::ENUMERABLE } else { PLAIN };
                return Some((value.clone(), flags));
            }
            match &object.kind {
                Kind::Boxed(Value::String(text)) if (index as usize) < text.len() => {
                    let unit = text.slice(index as usize, index as usize + 1);
                    return Some((unit.into(), crate::heap::ENUMERABLE));
                }
                Kind::Typed(typed) => {
                    let value = crate::builtins::typed::load(typed, index as usize);
                    return value.map(|v| (v, WRITABLE | crate::heap::ENUMERABLE));
                }
                _ => {}
            }
        }
        match &object.kind {
            Kind::Array if key == self.known.length => {
                let flags = if object.frozen || object.fixed_length {
                    0
                } else {
                    WRITABLE
                };
                return Some((self.heap.length(obj).into(), flags));
            }
            Kind::Boxed(Value::String(text)) if key == self.known.length => return Some((text.len().into(), 0)),
            Kind::Function(closure)
                if !closure.is_ready
                    && (key == self.known.prototype || key == self.known.name || key == self.known.length) =>
            {
                self.materialize(obj);
            }
            _ => {}
        }
        let place = self.heap.find(obj, key)?;
        Some((self.heap.slot(obj, place.slot).clone(), place.flags))
    }

    fn finish_get(&mut self, host: &mut H, receiver: &Value, value: Value) -> Outcome {
        match value {
            Value::Accessor(pair) => match &pair.0 {
                Value::Undefined => Ok(Value::Undefined),
                getter => self.call(host, getter, receiver.clone(), &[]),
            },
            value => Ok(value),
        }
    }

    pub fn get(&mut self, host: &mut H, receiver: &Value, key: Key) -> Outcome {
        if let Value::String(text) = receiver {
            if key == self.known.length {
                return Ok(text.len().into());
            }
            if let Key::Index(index) = key {
                let index = index as usize;
                return Ok(if index < text.len() {
                    text.slice(index, index + 1).into()
                } else {
                    Value::Undefined
                });
            }
        }
        let mut at = self.proto_of(receiver);
        if at.is_none() {
            let name = self.heap.text_of(key);
            let what = if matches!(receiver, Value::Null) {
                "null"
            } else {
                "undefined"
            };
            return self.type_error(format!("Cannot read properties of {what} (reading '{name}')"));
        }
        while let Some(obj) = at {
            if let Kind::Proxy(pair, _) = &self.heap.get(obj).kind {
                let (target, handler) = &**pair;
                let (target, handler) = (target.clone(), handler.clone());
                self.heap.hold(receiver);
                let get = self.known.get;
                return match self.trap(host, &handler, get)? {
                    Some(trap) => {
                        let name = self.key_value(key);
                        self.call(host, &trap, handler, &[target, name, receiver.clone()])
                    }
                    None => self.get(host, &target, key),
                };
            }
            if let Some((value, _)) = self.get_own(obj, key) {
                return self.finish_get(host, receiver, value);
            }
            at = self.heap.get(obj).proto;
        }
        Ok(Value::Undefined)
    }

    pub fn get_named(&mut self, host: &mut H, receiver: &Value, name: &str) -> Outcome {
        let key = self.heap.named(name);
        self.get(host, receiver, key)
    }

    pub fn trap(&mut self, host: &mut H, handler: &Value, key: Key) -> Outcome<Option<Value>> {
        if handler.is_nullish() {
            return self.type_error("Cannot perform an operation on a proxy that has been revoked");
        }
        let trap = self.get(host, handler, key)?;
        Ok(Some(trap).filter(|t| !t.is_nullish()))
    }

    pub fn parent_of(&mut self, host: &mut H, obj: Obj) -> Outcome<Option<Obj>> {
        let Kind::Proxy(pair, _) = &self.heap.get(obj).kind else {
            return Ok(self.heap.get(obj).proto);
        };
        let (target, handler) = (pair.0.clone(), pair.1.clone());
        let name = self.heap.named("getPrototypeOf");
        match self.trap(host, &handler, name)? {
            Some(trap) => match self.call(host, &trap, handler, &[target])? {
                Value::Object(proto) => Ok(Some(proto)),
                Value::Null => Ok(None),
                _ => self.type_error("getPrototypeOf trap returned neither object nor null"),
            },
            None => match target {
                Value::Object(target) => self.parent_of(host, target),
                _ => Ok(None),
            },
        }
    }

    pub fn has(&mut self, host: &mut H, obj: Obj, key: Key) -> Outcome<bool> {
        let mut at = Some(obj);
        while let Some(obj) = at {
            if let Kind::Proxy(pair, _) = &self.heap.get(obj).kind {
                let (target, handler) = &**pair;
                let (target, handler) = (target.clone(), handler.clone());
                let has = self.heap.named("has");
                return match (self.trap(host, &handler, has)?, &target) {
                    (Some(trap), _) => {
                        let name = self.key_value(key);
                        Ok(self.call(host, &trap, handler, &[target, name])?.truthy())
                    }
                    (None, Value::Object(target)) => self.has(host, *target, key),
                    _ => Ok(false),
                };
            }
            if self.get_own(obj, key).is_some() {
                return Ok(true);
            }
            at = self.heap.get(obj).proto;
        }
        Ok(false)
    }

    pub fn set(&mut self, host: &mut H, receiver: &Value, key: Key, value: Value) -> Outcome<()> {
        let Value::Object(target) = receiver else {
            if receiver.is_nullish() {
                let name = self.heap.text_of(key);
                let what = if matches!(receiver, Value::Null) {
                    "null"
                } else {
                    "undefined"
                };
                return self.type_error(format!("Cannot set properties of {what} (setting '{name}')"));
            }
            return Ok(());
        };
        let target = *target;
        let mut at = Some(target);
        while let Some(obj) = at {
            if let Kind::Proxy(pair, _) = &self.heap.get(obj).kind {
                let (inner, handler) = &**pair;
                let (inner, handler) = (inner.clone(), handler.clone());
                let set = self.known.set;
                return match self.trap(host, &handler, set)? {
                    Some(trap) => {
                        let name = self.key_value(key);
                        self.call(host, &trap, handler, &[inner, name, value, receiver.clone()])?;
                        Ok(())
                    }
                    None => self.set(host, &inner, key, value),
                };
            }
            if let Some((old, flags)) = self.get_own(obj, key) {
                if let Value::Accessor(pair) = old {
                    if self.is_callable(&pair.1) {
                        self.call(host, &pair.1, receiver.clone(), &[value])?;
                    }
                    return Ok(());
                }
                if flags & WRITABLE == 0 {
                    return Ok(());
                }
                if obj == target {
                    return self.set_own(host, target, key, value, flags);
                }
                break;
            }
            at = self.heap.get(obj).proto;
        }
        if self.heap.get(target).extensible {
            self.heap.define(target, key, value, PLAIN);
        }
        Ok(())
    }

    pub fn set_for(&mut self, host: &mut H, target: Obj, key: Key, value: Value, receiver: &Value) -> Outcome<bool> {
        let mut at = Some(target);
        while let Some(obj) = at {
            if let Kind::Proxy(pair, _) = &self.heap.get(obj).kind {
                let (inner, handler) = &**pair;
                let (inner, handler) = (inner.clone(), handler.clone());
                let set = self.known.set;
                if let Some(trap) = self.trap(host, &handler, set)? {
                    let name = self.key_value(key);
                    let done = self.call(host, &trap, handler, &[inner, name, value, receiver.clone()])?;
                    return Ok(done.truthy());
                }
                at = inner.object();
                continue;
            }
            if let Some((old, flags)) = self.get_own(obj, key) {
                if let Value::Accessor(pair) = old {
                    let is_set = self.is_callable(&pair.1);
                    if is_set {
                        self.call(host, &pair.1, receiver.clone(), &[value])?;
                    }
                    return Ok(is_set);
                }
                if flags & WRITABLE == 0 {
                    return Ok(false);
                }
                break;
            }
            at = self.heap.get(obj).proto;
        }
        let mut place = receiver.object();
        while let Some(Kind::Proxy(pair, _)) = place.map(|o| &self.heap.get(o).kind) {
            place = pair.0.object();
        }
        let Some(place) = place else {
            return Ok(false);
        };
        match self.get_own(place, key) {
            Some((Value::Accessor(_), _)) => Ok(false),
            Some((_, flags)) if flags & WRITABLE == 0 => Ok(false),
            Some((_, flags)) => self.set_own(host, place, key, value, flags).map(|()| true),
            None if self.heap.get(place).extensible => {
                self.heap.define(place, key, value, PLAIN);
                Ok(true)
            }
            None => Ok(false),
        }
    }

    fn set_own(&mut self, host: &mut H, obj: Obj, key: Key, value: Value, flags: u8) -> Outcome<()> {
        if key == self.known.length && matches!(self.heap.get(obj).kind, Kind::Array) {
            let length = self.to_number(host, &value)?;
            return self.set_length(obj, length);
        }
        if let (Key::Index(index), Kind::Typed(typed)) = (key, &self.heap.get(obj).kind) {
            let typed = typed.clone();
            let number = self.to_number(host, &value)?;
            crate::builtins::typed::store(&typed, index as usize, number);
            return Ok(());
        }
        self.heap.define(obj, key, value, flags);
        Ok(())
    }

    pub fn set_length(&mut self, obj: Obj, length: f64) -> Outcome<()> {
        if length < 0.0 || length.fract() != 0.0 || length > f64::from(u32::MAX) {
            return self.range_error("Invalid array length");
        }
        if self.heap.get(obj).frozen || self.heap.get(obj).fixed_length {
            return Ok(());
        }
        self.heap.shorten(obj, length as u32);
        let object = self.heap.get_mut(obj);
        if length > crate::heap::MAX_ARRAY as f64 {
            object.reach = length as u32;
        } else {
            let more = (length as usize).saturating_sub(object.elements.len());
            object.elements.resize(length as usize, Value::Hole);
            self.heap.live += more / 8;
        }
        Ok(())
    }

    pub fn delete(&mut self, host: &mut H, obj: Obj, key: Key) -> Outcome<bool> {
        if let Kind::Proxy(pair, _) = &self.heap.get(obj).kind {
            let (target, handler) = &**pair;
            let (target, handler) = (target.clone(), handler.clone());
            let name = self.heap.named("deleteProperty");
            return match (self.trap(host, &handler, name)?, &target) {
                (Some(trap), _) => {
                    let name = self.key_value(key);
                    Ok(self.call(host, &trap, handler, &[target, name])?.truthy())
                }
                (None, Value::Object(target)) => self.delete(host, *target, key),
                _ => Ok(true),
            };
        }
        match self.get_own(obj, key) {
            Some((_, flags)) if flags & crate::heap::CONFIGURABLE == 0 => Ok(false),
            Some(_) => {
                self.heap.remove(obj, key);
                if obj == self.global {
                    self.globals_epoch += 1;
                }
                Ok(true)
            }
            None => Ok(true),
        }
    }

    pub fn own_keys(&mut self, host: &mut H, obj: Obj) -> Outcome<Vec<(Key, u8)>> {
        self.materialize(obj);
        let mut out = match &self.heap.get(obj).kind {
            Kind::Proxy(pair, _) => {
                let (target, handler) = (pair.0.clone(), pair.1.clone());
                let name = self.heap.named("ownKeys");
                let Some(trap) = self.trap(host, &handler, name)? else {
                    return target.object().map_or(Ok(Vec::new()), |t| self.own_keys(host, t));
                };
                let list = self.call(host, &trap, handler, &[target])?;
                let mut out = Vec::new();
                for value in self.list(host, &list)? {
                    out.push((self.to_key(host, &value)?, PLAIN));
                }
                return Ok(out);
            }
            Kind::Boxed(Value::String(text)) => (0..text.len() as u32)
                .map(|i| (Key::Index(i), crate::heap::ENUMERABLE))
                .collect(),
            Kind::Typed(typed) => (0..typed.length as u32).map(|i| (Key::Index(i), PLAIN)).collect(),
            _ => Vec::new(),
        };
        out.extend(self.heap.keys(obj));
        if matches!(self.heap.get(obj).kind, Kind::Array) {
            out.push((self.known.length, WRITABLE));
        }
        out.retain(|(key, _)| !matches!(key, Key::Name(_)) || self.heap.text_of(*key).at(0) != Some(0));
        Ok(out)
    }

    pub fn enumerable_keys(&mut self, host: &mut H, obj: Obj) -> Outcome<Vec<(Key, u8)>> {
        let mut keys = self.own_keys(host, obj)?;
        let Kind::Proxy(pair, _) = &self.heap.get(obj).kind else {
            return Ok(keys);
        };
        let (target, handler) = (pair.0.clone(), pair.1.clone());
        let name = self.heap.named("getOwnPropertyDescriptor");
        let Some(trap) = self.trap(host, &handler, name)? else {
            let Value::Object(target) = target else {
                return Ok(keys);
            };
            return self.enumerable_keys(host, target);
        };
        let enumerable = self.heap.named("enumerable");
        for (key, flags) in &mut keys {
            let name = self.key_value(*key);
            let described = self.call(host, &trap, handler.clone(), &[target.clone(), name])?;
            let is_listed = described.object().is_some() && self.get(host, &described, enumerable)?.truthy();
            if !is_listed {
                *flags &= !crate::heap::ENUMERABLE;
            }
        }
        Ok(keys)
    }

    pub fn key_value(&self, key: Key) -> Value {
        match key {
            Key::Symbol(id) => Value::Symbol(id),
            other => self.heap.text_of(other).into(),
        }
    }

    pub fn to_key(&mut self, host: &mut H, value: &Value) -> Outcome<Key> {
        match value {
            Value::Number(n) if *n >= 0.0 && *n < f64::from(u32::MAX) && n.fract() == 0.0 => Ok(Key::Index(*n as u32)),
            Value::Symbol(id) => Ok(Key::Symbol(*id)),
            Value::String(text) => Ok(self.heap.key(text)),
            Value::Object(_) => match self.to_primitive(host, value, "string")? {
                Value::Object(_) => self.type_error("Cannot convert object to primitive value"),
                primitive => self.to_key(host, &primitive),
            },
            other => {
                let text = self.to_text(host, other)?;
                Ok(self.heap.key(&text))
            }
        }
    }

    pub fn to_primitive(&mut self, host: &mut H, value: &Value, hint: &str) -> Outcome {
        let Value::Object(_) = value else {
            return Ok(value.clone());
        };
        let special = self.get(host, value, Key::Symbol(self.symbols.to_primitive))?;
        if !special.is_nullish() {
            return self.call(host, &special, value.clone(), &[hint.into()]);
        }
        let (first, second) = match hint {
            "string" => (self.known.to_string, self.known.value_of),
            _ => (self.known.value_of, self.known.to_string),
        };
        for key in [first, second] {
            let method = self.get(host, value, key)?;
            if self.is_callable(&method) {
                let result = self.call(host, &method, value.clone(), &[])?;
                if !matches!(result, Value::Object(_)) {
                    return Ok(result);
                }
            }
        }
        self.type_error("Cannot convert object to primitive value")
    }

    pub fn to_number(&mut self, host: &mut H, value: &Value) -> Outcome<f64> {
        Ok(match value {
            Value::Number(n) => *n,
            Value::Undefined | Value::Hole => f64::NAN,
            Value::Null => 0.0,
            Value::Bool(b) => f64::from(u8::from(*b)),
            Value::String(s) => number::parse(s),
            Value::Symbol(_) => return self.type_error("Cannot convert a Symbol value to a number"),
            Value::Big(_) => return self.type_error("Cannot convert a BigInt value to a number"),
            _ => {
                let primitive = self.to_primitive(host, value, "number")?;
                return self.to_number(host, &primitive);
            }
        })
    }

    pub fn to_integer(&mut self, host: &mut H, value: &Value) -> Outcome<f64> {
        let number = self.to_number(host, value)?;
        Ok(if number.is_nan() { 0.0 } else { number.trunc() })
    }

    pub fn to_text(&mut self, host: &mut H, value: &Value) -> Outcome<Str> {
        Ok(match value {
            Value::String(s) => s.clone(),
            Value::Number(n) => number::to_text(*n).into(),
            Value::Undefined | Value::Hole => "undefined".into(),
            Value::Null => "null".into(),
            Value::Bool(b) => if *b { "true" } else { "false" }.into(),
            Value::Symbol(_) => return self.type_error("Cannot convert a Symbol value to a string"),
            Value::Big(b) => b.to_text(10).into(),
            _ => {
                let primitive = self.to_primitive(host, value, "string")?;
                return self.to_text(host, &primitive);
            }
        })
    }

    pub fn to_object(&mut self, value: &Value) -> Outcome<Obj> {
        match value {
            Value::Object(o) => Ok(*o),
            _ if value.is_nullish() => self.type_error("Cannot convert undefined or null to object"),
            other => Ok(self.heap.alloc(self.proto_of(other), Kind::Boxed(other.clone()))),
        }
    }

    pub fn list(&mut self, host: &mut H, value: &Value) -> Outcome<Vec<Value>> {
        let mut all = self.sparse_list(host, value)?;
        for value in all.iter_mut().filter(|v| matches!(v, Value::Hole)) {
            *value = Value::Undefined;
        }
        Ok(all)
    }

    pub fn sparse_list(&mut self, host: &mut H, value: &Value) -> Outcome<Vec<Value>> {
        if let Value::Object(o) = value
            && matches!(self.heap.get(*o).kind, Kind::Array)
            && !self
                .heap
                .get(*o)
                .elements
                .iter()
                .any(|v| matches!(v, Value::Accessor(_)))
        {
            let all = self.heap.get(*o).elements.clone();
            all.iter().for_each(|v| self.heap.hold(v));
            return Ok(all);
        }
        if value.is_nullish() {
            return Ok(Vec::new());
        }
        if let Some(Kind::Typed(typed)) = self.kind_of(value) {
            return Ok((0..typed.length)
                .filter_map(|i| crate::builtins::typed::load(typed, i))
                .collect());
        }
        let length = self.known.length;
        let length = self.get(host, value, length)?;
        let length = self
            .to_integer(host, &length)?
            .clamp(0.0, crate::heap::MAX_ARRAY as f64) as u32;
        (0..length).map(|i| self.get(host, value, Key::Index(i))).collect()
    }

    pub fn walk(&mut self, host: &mut H, value: &Value) -> Outcome<(Value, Value)> {
        if let Value::Object(o) = value
            && matches!(self.heap.get(*o).kind, Kind::Array)
        {
            return Ok((value.clone(), Value::Number(0.0)));
        }
        let key = Key::Symbol(self.symbols.iterator);
        let method = if value.is_nullish() {
            Value::Undefined
        } else {
            self.get(host, value, key)?
        };
        if !self.is_callable(&method) {
            let shown = match value {
                Value::Object(_) => "object".into(),
                other => self.to_text(host, other)?.to_string(),
            };
            return self.type_error(format!("{shown} is not iterable"));
        }
        let iterator = self.call(host, &method, value.clone(), &[])?;
        let next = self.known.next;
        let next = self.get(host, &iterator, next)?;
        Ok((iterator, next))
    }

    pub fn step(&mut self, host: &mut H, iterator: &Value, next: &mut Value) -> Outcome<Option<Value>> {
        let Value::Object(obj) = iterator else {
            return Ok(None);
        };
        if let Value::Number(index) = next {
            let elements = &self.heap.get(*obj).elements;
            let Some(value) = elements.get(*index as usize) else {
                return Ok(None);
            };
            *index += 1.0;
            return Ok(Some(if matches!(value, Value::Hole) {
                Value::Undefined
            } else {
                value.clone()
            }));
        }
        if self.is_walker(*obj) {
            return self.step_walker(host, *obj);
        }
        let result = self.call(host, next, iterator.clone(), &[])?;
        self.unwrap_step(host, &result)
    }

    fn delegate(&mut self, host: &mut H, received: Value) -> Outcome<Exit> {
        let height = self.stack.len();
        let iterator = self.stack[height - 2].clone();
        let mut next = self.stack[height - 1].clone();
        let is_plain = matches!(next, Value::Number(_)) || iterator.object().is_some_and(|o| self.is_walker(o));
        if is_plain {
            let step = self.step(host, &iterator, &mut next)?;
            self.stack[height - 1] = next;
            return Ok(step.map_or(Exit::Return(Value::Undefined), Exit::Yield));
        }
        let result = self.call(host, &next, iterator, &[received])?;
        self.delegated(host, &result)
    }

    fn delegated(&mut self, host: &mut H, result: &Value) -> Outcome<Exit> {
        if !matches!(result, Value::Object(_)) {
            return self.type_error("Iterator result is not an object");
        }
        let (done, value) = (self.known.done, self.known.value);
        let is_done = self.get(host, result, done)?.truthy();
        let value = self.get(host, result, value)?;
        Ok(if is_done {
            Exit::Return(value)
        } else {
            Exit::Yield(value)
        })
    }

    fn interrupt(&mut self, host: &mut H, with: &Resume) -> Outcome<Option<Exit>> {
        let is_delegating = self
            .frames
            .last()
            .is_some_and(|f| matches!(f.proto.code.get(f.pc), Some(Op::YieldAll)));
        let (key, value) = match with {
            Resume::Throw(error) => (self.heap.named("throw"), error.clone()),
            Resume::Return(value) => (self.known.returns, value.clone()),
            Resume::Next(_) => return Ok(None),
        };
        let height = self.stack.len();
        if !is_delegating || matches!(self.stack[height - 1], Value::Number(_)) {
            return Ok(None);
        }
        let iterator = self.stack[height - 2].clone();
        let method = self.get(host, &iterator, key)?;
        if !self.is_callable(&method) {
            return Ok(None);
        }
        let result = self.call(host, &method, iterator, &[value])?;
        self.delegated(host, &result).map(Some)
    }

    fn interrupted(&mut self, host: &mut H, with: Resume, frames: usize) -> Outcome<Exit> {
        let reason = match self.interrupt(host, &with) {
            Ok(Some(Exit::Yield(value) | Exit::Await(value))) => {
                self.park();
                return Ok(Exit::Yield(value));
            }
            Ok(Some(Exit::Return(value))) if matches!(with, Resume::Throw(_)) => {
                self.stack.truncate(self.stack.len() - 2);
                self.stack.push(value);
                if let Some(frame) = self.frames.last_mut() {
                    frame.pc += 1;
                }
                return self.run(host, frames);
            }
            Ok(_) => match with {
                Resume::Throw(error) => error,
                Resume::Return(_) | Resume::Next(_) => Value::Hole,
            },
            Err(error) => error,
        };
        self.unwind(reason, frames)?;
        self.run(host, frames)
    }

    fn unwrap_step(&mut self, host: &mut H, result: &Value) -> Outcome<Option<Value>> {
        if !matches!(result, Value::Object(_)) {
            return self.type_error("Iterator result is not an object");
        }
        let (done, value) = (self.known.done, self.known.value);
        if self.get(host, result, done)?.truthy() {
            return Ok(None);
        }
        self.get(host, result, value).map(Some)
    }

    fn is_walker(&self, obj: Obj) -> bool {
        let kind = &self.heap.get(obj).kind;
        matches!(
            kind,
            Kind::ArrayWalk(..) | Kind::TableWalk(..) | Kind::TextWalk(..) | Kind::MatchWalk(..)
        )
    }

    pub fn step_walker(&mut self, host: &mut H, obj: Obj) -> Outcome<Option<Value>> {
        let pair = |vm: &mut Self, key: Value, value: Value| Value::Object(vm.array(vec![key, value]));
        match &mut self.heap.get_mut(obj).kind {
            Kind::ArrayWalk(source, index, walk) => {
                let (source, at, walk) = (source.clone(), *index, *walk);
                *index = index.saturating_add(1);
                let length = self.known.length;
                let length = self.get(host, &source, length)?;
                let length = self.to_number(host, &length)?;
                if f64::from(at) >= length || length.is_nan() {
                    self.heap.get_mut(obj).kind = Kind::ArrayWalk(Value::Null, u32::MAX, walk);
                    return Ok(None);
                }
                if walk == Walk::Keys {
                    return Ok(Some(f64::from(at).into()));
                }
                let value = self.get(host, &source, Key::Index(at))?;
                Ok(Some(match walk {
                    Walk::Entries => pair(self, f64::from(at).into(), value),
                    _ => value,
                }))
            }
            Kind::TableWalk(source, index, walk) => {
                let (source, mut at, walk) = (*source, *index as usize, *walk);
                let entry = match &self.heap.get(source).kind {
                    Kind::Map(table) | Kind::Set(table) => {
                        while table.entries.get(at).is_some_and(Option::is_none) {
                            at += 1;
                        }
                        table.entries.get(at).cloned().flatten()
                    }
                    _ => None,
                };
                let next = if entry.is_some() { at as u32 + 1 } else { u32::MAX };
                self.heap.get_mut(obj).kind = Kind::TableWalk(source, next, walk);
                Ok(entry.map(|(key, value)| match walk {
                    Walk::Keys => key,
                    Walk::Values => value,
                    Walk::Entries => pair(self, key, value),
                }))
            }
            Kind::TextWalk(text, index) => {
                let at = *index as usize;
                let Some(unit) = text.at(at) else {
                    return Ok(None);
                };
                let is_pair = (0xd800..0xdc00).contains(&unit)
                    && text.at(at + 1).is_some_and(|low| (0xdc00..0xe000).contains(&low));
                let end = at + 1 + usize::from(is_pair);
                *index = end as u32;
                Ok(Some(text.slice(at, end).into()))
            }
            Kind::MatchWalk(walk) => {
                let (regex, text, from, is_done) = &mut **walk;
                if *is_done {
                    return Ok(None);
                }
                let (regex, text, at) = (regex.clone(), text.clone(), *from);
                let Some(found) = self.match_regex(&regex, &text, at)? else {
                    self.heap.get_mut(obj).kind = Kind::MatchWalk(Box::new((regex, text, at, true)));
                    return Ok(None);
                };
                let (start, end) = found[0].unwrap_or_default();
                let next = if start == end { end + 1 } else { end };
                let result = self.match_result(&regex, &text, &found);
                self.heap.get_mut(obj).kind = Kind::MatchWalk(Box::new((regex, text, next, false)));
                Ok(Some(result))
            }
            _ => self.type_error("next method called on an incompatible receiver"),
        }
    }

    pub fn iterate(
        &mut self,
        host: &mut H,
        source: &Value,
        mut each: impl FnMut(&mut Self, &mut H, Value) -> Outcome<()>,
    ) -> Outcome<()> {
        let (iterator, mut next) = self.walk(host, source)?;
        while let Some(value) = self.step(host, &iterator, &mut next)? {
            each(self, host, value)?;
        }
        Ok(())
    }

    pub fn step_result(&mut self, step: Option<Value>) -> Value {
        let result = self.object();
        let (done, value) = (self.known.done, self.known.value);
        let is_done = step.is_none();
        self.heap.define(result, value, step.unwrap_or_default(), PLAIN);
        self.heap.define(result, done, is_done.into(), PLAIN);
        result.into()
    }

    fn close(&mut self, host: &mut H, iterator: &Value, next: &Value) -> Outcome<()> {
        let Value::Object(obj) = iterator else {
            return Ok(());
        };
        if matches!(next, Value::Number(_)) || self.is_walker(*obj) {
            return Ok(());
        }
        let key = self.known.returns;
        let method = self.get(host, iterator, key)?;
        if self.is_callable(&method) {
            self.call(host, &method, iterator.clone(), &[])?;
        }
        Ok(())
    }

    pub fn note_forwards(&mut self, function: Obj) {
        let mut id = |name| {
            let key = self.heap.named(name);
            let place = self.heap.find(function, key)?;
            let method = self.heap.slot(function, place.slot).object()?;
            match self.heap.get(method).kind {
                Kind::Native(id) => Some(id),
                _ => None,
            }
        };
        if let (Some(call), Some(apply)) = (id("call"), id("apply")) {
            self.forwards = (call, apply);
        }
    }

    pub fn call(&mut self, host: &mut H, callee: &Value, this: Value, arguments: &[Value]) -> Outcome {
        let height = self.stack.len();
        self.heap.hold(callee);
        self.heap.hold(&this);
        arguments.iter().for_each(|a| self.heap.hold(a));
        self.stack.push(callee.clone());
        self.stack.push(this);
        self.stack.extend_from_slice(arguments);
        self.nested_call(host, height, |vm, host| vm.invoke(host, height, arguments.len()))
    }

    pub fn construct(&mut self, host: &mut H, callee: Obj, arguments: &[Value], new_target: Obj) -> Outcome {
        let height = self.stack.len();
        self.stack.push(callee.into());
        self.stack.push(Value::Undefined);
        self.stack.extend_from_slice(arguments);
        self.nested_call(host, height, |vm, host| {
            vm.build(host, height, arguments.len(), new_target)
        })
    }

    fn nested_call(
        &mut self,
        host: &mut H,
        height: usize,
        begin: impl FnOnce(&mut Self, &mut H) -> Outcome<bool>,
    ) -> Outcome {
        if self.nested >= MAX_NESTED {
            self.stack.truncate(height);
            return self.range_error("Maximum call stack size exceeded");
        }
        self.nested += 1;
        let frames = self.frames.len();
        let result = match begin(self, host) {
            Ok(false) => Ok(self.stack.pop().unwrap_or_default()),
            Ok(true) => self.run(host, frames).map(|exit| match exit {
                Exit::Return(value) | Exit::Yield(value) | Exit::Await(value) => value,
            }),
            Err(error) => Err(error),
        };
        self.nested -= 1;
        self.stack.truncate(height);
        let (Ok(value) | Err(value)) = &result;
        self.heap.hold(value);
        result
    }

    fn invoke(&mut self, host: &mut H, at: usize, count: usize) -> Outcome<bool> {
        let callee = self.stack[at].clone();
        let Value::Object(obj) = callee else {
            return self.not_callable(host, &callee, "a function");
        };
        match &self.heap.get(obj).kind {
            Kind::Function(closure) => {
                let proto = closure.proto.clone();
                if proto.is_class {
                    let message = format!("Class constructor {} cannot be invoked without 'new'", proto.name);
                    return self.type_error(message);
                }
                let (cells, home) = (closure.cells.clone(), closure.home);
                let this = match proto.is_arrow {
                    true => closure.this.clone(),
                    false => std::mem::take(&mut self.stack[at + 1]),
                };
                let is_special = proto.is_async || proto.is_generator;
                self.enter(obj, proto, cells, home, this, None, at, count)?;
                if is_special {
                    self.begin_coroutine(host, at)
                } else {
                    Ok(true)
                }
            }
            Kind::Native(id) if *id == self.forwards.0 => {
                self.stack.remove(at);
                if count == 0 {
                    self.stack.push(Value::Undefined);
                }
                self.invoke(host, at, count.saturating_sub(1))
            }
            Kind::Native(id) if *id == self.forwards.1 => {
                let list = match count {
                    0 | 1 => Value::Undefined,
                    _ => self.stack[at + 3].clone(),
                };
                self.stack.truncate(at + 2 + count.min(1));
                self.stack.remove(at);
                if count == 0 {
                    self.stack.push(Value::Undefined);
                }
                let list = self.list(host, &list)?;
                let count = list.len();
                self.stack.extend(list);
                self.invoke(host, at, count)
            }
            Kind::Native(id) => {
                let native = self.natives[*id as usize];
                let held = self.heap.held.len();
                let call = Call {
                    this: self.stack[at + 1].clone(),
                    new_target: None,
                    callee: obj,
                    base: at + 2,
                    count,
                };
                let result = native(self, host, call)?;
                self.heap.held.truncate(held);
                self.stack.truncate(at);
                self.stack.push(result);
                Ok(false)
            }
            Kind::Bound(bound) => {
                let (target, this, extra) = &**bound;
                self.stack[at] = target.clone();
                self.stack[at + 1] = this.clone();
                let total = count + extra.len();
                let extra = extra.clone();
                self.stack.splice(at + 2..at + 2, extra);
                self.invoke(host, at, total)
            }
            Kind::Resolver(promise, is_error) => {
                let (promise, is_error) = (*promise, *is_error);
                let value = if count > 0 {
                    self.stack[at + 2].clone()
                } else {
                    Value::Undefined
                };
                self.heap.get_mut(obj).kind = Kind::Native(0);
                match is_error {
                    true => self.settle(promise, value, true),
                    false => self.resolve(host, promise, value),
                }
                self.stack.truncate(at);
                self.stack.push(Value::Undefined);
                Ok(false)
            }
            Kind::Proxy(pair, true) => {
                let (target, handler) = (pair.0.clone(), pair.1.clone());
                let apply = self.heap.named("apply");
                match self.trap(host, &handler, apply)? {
                    Some(trap) => {
                        let list = self.stack.split_off(at + 2);
                        let this = std::mem::take(&mut self.stack[at + 1]);
                        let list = self.array(list);
                        self.stack.truncate(at);
                        let result = self.call(host, &trap, handler, &[target, this, list.into()])?;
                        self.stack.push(result);
                        Ok(false)
                    }
                    None => {
                        self.stack[at] = target;
                        self.invoke(host, at, count)
                    }
                }
            }
            _ => self.not_callable(host, &callee, "a function"),
        }
    }

    fn not_callable<T>(&mut self, host: &mut H, value: &Value, what: &str) -> Outcome<T> {
        let place = self.frames.last().and_then(|frame| {
            let at = frame
                .proto
                .places
                .partition_point(|p| p.0 as usize <= frame.pc)
                .checked_sub(1)?;
            let to = frame.proto.places[at].1 as usize;
            let before = frame.proto.source.get(..to)?;
            let is_part = |c: char| c.is_alphanumeric() || matches!(c, '_' | '$' | '.' | ']' | '[' | '\'' | '"');
            let from = before.rfind(|c| !is_part(c)).map_or(0, |i| i + 1);
            before
                .get(from..)
                .filter(|t| !t.is_empty() && t.len() < 100)
                .map(str::to_string)
        });
        let shown = match (place, value) {
            (Some(place), _) => place,
            (None, Value::Object(_)) => "object".into(),
            (None, Value::Symbol(_)) => "symbol".into(),
            (None, other) => self.to_text(host, other)?.to_string(),
        };
        self.type_error(format!("{shown} is not {what}"))
    }

    fn build(&mut self, host: &mut H, at: usize, count: usize, new_target: Obj) -> Outcome<bool> {
        let callee = self.stack[at].clone();
        let Value::Object(obj) = callee else {
            return self.not_callable(host, &callee, "a constructor");
        };
        match &self.heap.get(obj).kind {
            Kind::Function(closure) if closure.proto.is_constructor => {
                let (proto, cells, home) = (closure.proto.clone(), closure.cells.clone(), closure.home);
                let has_fields = !closure.fields.is_empty();
                let this = match proto.is_derived {
                    true => Value::Hole,
                    false => {
                        let parent = self.prototype_for(host, new_target, self.protos.object)?;
                        let this = self.heap.alloc(parent, Kind::Plain);
                        self.stack[at + 1] = this.into();
                        if has_fields {
                            self.init_fields(host, obj, &this.into())?;
                        }
                        this.into()
                    }
                };
                self.enter(obj, proto, cells, home, this, Some(new_target), at, count)?;
                Ok(true)
            }
            Kind::Native(id) => {
                let native = self.natives[*id as usize];
                let held = self.heap.held.len();
                let call = Call {
                    this: Value::Undefined,
                    new_target: Some(new_target),
                    callee: obj,
                    base: at + 2,
                    count,
                };
                let result = native(self, host, call)?;
                if !matches!(result, Value::Object(_)) {
                    return self.not_callable(host, &callee, "a constructor");
                }
                self.heap.held.truncate(held);
                self.stack.truncate(at);
                self.stack.push(result);
                Ok(false)
            }
            Kind::Bound(bound) => {
                let (target, _, extra) = &**bound;
                let (target, extra) = (target.clone(), extra.clone());
                let total = count + extra.len();
                let new_target = if new_target == obj {
                    target.object().unwrap_or(obj)
                } else {
                    new_target
                };
                self.stack[at] = target;
                self.stack.splice(at + 2..at + 2, extra);
                self.build(host, at, total, new_target)
            }
            Kind::Proxy(pair, true) => {
                let (target, handler) = (pair.0.clone(), pair.1.clone());
                let construct = self.heap.named("construct");
                match self.trap(host, &handler, construct)? {
                    Some(trap) => {
                        let list = self.stack.split_off(at + 2);
                        let list = self.array(list);
                        self.stack.truncate(at);
                        let result = self.call(host, &trap, handler, &[target, list.into(), new_target.into()])?;
                        self.stack.push(result);
                        Ok(false)
                    }
                    None => {
                        let new_target = if new_target == obj {
                            target.object().unwrap_or(obj)
                        } else {
                            new_target
                        };
                        self.stack[at] = target;
                        self.build(host, at, count, new_target)
                    }
                }
            }
            _ => self.not_callable(host, &callee, "a constructor"),
        }
    }

    pub fn prototype_for(&mut self, host: &mut H, new_target: Obj, default: Option<Obj>) -> Outcome<Option<Obj>> {
        let key = self.known.prototype;
        let proto = self.get(host, &new_target.into(), key)?;
        Ok(proto.object().or(default))
    }

    pub fn proto_from(&mut self, host: &mut H, call: &Call, default: Option<Obj>) -> Outcome<Option<Obj>> {
        call.new_target
            .map_or(Ok(default), |target| self.prototype_for(host, target, default))
    }

    fn init_fields(&mut self, host: &mut H, class: Obj, this: &Value) -> Outcome<()> {
        let Kind::Function(closure) = &self.heap.get(class).kind else {
            return Ok(());
        };
        let Value::Object(target) = this else {
            return Ok(());
        };
        for (key, thunk) in closure.fields.clone() {
            let value = if thunk.is_undefined() {
                thunk
            } else {
                self.call(host, &thunk, this.clone(), &[])?
            };
            let key = self.to_key(host, &key)?;
            let is_private = matches!(key, Key::Name(_)) && self.heap.text_of(key).at(0) == Some(0);
            self.heap
                .define(*target, key, value, if is_private { WRITABLE } else { PLAIN });
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn enter(
        &mut self,
        callee: Obj,
        proto: Rc<Proto>,
        cells: Rc<[Shared]>,
        home: Option<Obj>,
        this: Value,
        new_target: Option<Obj>,
        at: usize,
        count: usize,
    ) -> Outcome<()> {
        if self.frames.len() >= MAX_FRAMES || self.stack.len() >= MAX_STACK {
            return self.range_error("Maximum call stack size exceeded");
        }
        let base = at + 2;
        let rare = proto.keeps_arguments.then(|| {
            Box::new(Rare {
                arguments: self.stack[base..base + count].to_vec(),
                ..Rare::default()
            })
        });
        self.cut(base + (proto.params as usize).min(count));
        self.stack.resize(base + proto.locals as usize, Value::Undefined);
        self.frames.push(Frame {
            proto,
            cells,
            pc: 0,
            base,
            floor: at,
            this,
            callee,
            home,
            new_target,
            rare,
        });
        Ok(())
    }

    fn suspend(&mut self) -> Option<Suspended> {
        let frame = self.frames.pop()?;
        let stack = self.stack.split_off(frame.base);
        self.stack.truncate(frame.floor);
        Some(Suspended {
            frame,
            stack,
            is_fresh: false,
        })
    }

    fn begin_coroutine(&mut self, host: &mut H, at: usize) -> Outcome<bool> {
        let Some(mut suspended) = self.suspend() else {
            return Ok(false);
        };
        suspended.is_fresh = true;
        let callee = suspended.frame.callee;
        let proto = suspended.frame.proto.clone();
        if proto.is_generator && proto.is_async {
            return self.begin_async_generator(host, at, suspended);
        }
        let coroutine = match proto.is_generator {
            true => {
                self.stack.push(callee.into());
                let parent = self.prototype_for(host, callee, self.protos.generator)?;
                self.heap.alloc(parent, Kind::Finished)
            }
            false => self.heap.alloc(None, Kind::Finished),
        };
        suspended.frame.rare().coroutine = Some(coroutine);
        self.stack.truncate(at);
        if proto.is_generator {
            self.heap.get_mut(coroutine).kind = Kind::Coroutine(Box::new(suspended));
            self.stack.push(coroutine.into());
            return Ok(false);
        }
        let promise = self.promise();
        suspended.frame.rare().promise = Some(promise);
        self.heap.get_mut(coroutine).kind = Kind::Coroutine(Box::new(suspended));
        self.stack.push(promise.into());
        self.drive(host, coroutine, Resume::Next(Value::Undefined));
        Ok(false)
    }

    fn begin_async_generator(&mut self, host: &mut H, at: usize, mut suspended: Suspended) -> Outcome<bool> {
        let callee = suspended.frame.callee;
        self.stack.truncate(at);
        self.stack.push(callee.into());
        let inner = self.heap.alloc(None, Kind::Finished);
        suspended.frame.rare().coroutine = Some(inner);
        self.heap.get_mut(inner).kind = Kind::Coroutine(Box::new(suspended));
        let parent = self.prototype_for(host, callee, self.protos.async_generator)?;
        let outer = self.heap.alloc(parent, Kind::Plain);
        let global = Value::Object(self.global);
        let begin = self.get_named(host, &global, "\0asyncGenerator")?;
        self.call(host, &begin, Value::Undefined, &[inner.into(), outer.into()])?;
        self.stack.truncate(at);
        self.stack.push(outer.into());
        Ok(false)
    }

    pub fn resume_async_generator(&mut self, host: &mut H, generator: Obj, with: Resume) -> Outcome {
        let (step, value) = match self.resume(host, generator, with)? {
            Exit::Return(value) => ("return", value),
            Exit::Yield(value) => ("yield", value),
            Exit::Await(value) => ("await", value),
        };
        Ok(self.array(vec![step.into(), value]).into())
    }

    fn resume(&mut self, host: &mut H, coroutine: Obj, with: Resume) -> Outcome<Exit> {
        let kind = std::mem::replace(&mut self.heap.get_mut(coroutine).kind, Kind::Running);
        let suspended = match kind {
            Kind::Coroutine(suspended) => suspended,
            Kind::Running => return self.type_error("Generator is already running"),
            other => {
                let is_finished = matches!(other, Kind::Finished);
                self.heap.get_mut(coroutine).kind = other;
                return match with {
                    _ if !is_finished => self.type_error("next method called on an incompatible receiver"),
                    Resume::Next(_) => Ok(Exit::Return(Value::Undefined)),
                    Resume::Return(value) => Ok(Exit::Return(value)),
                    Resume::Throw(error) => Err(error),
                };
            }
        };
        let is_fresh = suspended.is_fresh;
        if is_fresh && !matches!(with, Resume::Next(_)) {
            self.heap.get_mut(coroutine).kind = Kind::Finished;
            return match with {
                Resume::Throw(error) => Err(error),
                Resume::Next(value) | Resume::Return(value) => Ok(Exit::Return(value)),
            };
        }
        if self.nested >= MAX_NESTED || self.frames.len() >= MAX_FRAMES {
            self.heap.get_mut(coroutine).kind = Kind::Coroutine(suspended);
            return self.range_error("Maximum call stack size exceeded");
        }
        let floor = self.stack.len();
        let Suspended { mut frame, stack, .. } = *suspended;
        let base = frame.base;
        for entry in frame.rare.iter_mut().flat_map(|r| &mut r.tries) {
            entry.1 = entry.1 - base + floor;
        }
        (frame.base, frame.floor) = (floor, floor);
        if let Resume::Return(value) = &with {
            frame.rare().returning = Some(value.clone());
        }
        let returning = frame.rare.as_ref().and_then(|r| r.returning.clone());
        self.stack.extend(stack);
        self.frames.push(frame);
        let frames = self.frames.len() - 1;
        self.nested += 1;
        let result = match with {
            Resume::Next(value) => {
                if !is_fresh {
                    self.stack.push(value);
                }
                self.run(host, frames)
            }
            with => self.interrupted(host, with, frames),
        };
        let result = match (result, returning) {
            (Err(Value::Hole), Some(value)) => Ok(Exit::Return(value)),
            (result, _) => result,
        };
        self.nested -= 1;
        self.stack.truncate(floor);
        if matches!(self.heap.get(coroutine).kind, Kind::Running) {
            self.heap.get_mut(coroutine).kind = Kind::Finished;
        }
        result
    }

    pub fn resume_generator(&mut self, host: &mut H, generator: Obj, with: Resume) -> Outcome {
        Ok(match self.resume(host, generator, with)? {
            Exit::Return(value) => {
                let result = self.step_result(None);
                if let Value::Object(result) = &result {
                    let key = self.known.value;
                    self.heap.define(*result, key, value, PLAIN);
                }
                result
            }
            Exit::Yield(value) | Exit::Await(value) => self.step_result(Some(value)),
        })
    }

    fn drive(&mut self, host: &mut H, coroutine: Obj, with: Resume) {
        let promise = match &self.heap.get(coroutine).kind {
            Kind::Coroutine(suspended) => suspended.frame.promise(),
            _ => None,
        };
        let Some(promise) = promise else {
            return;
        };
        match self.resume(host, coroutine, with) {
            Ok(Exit::Return(value)) => self.resolve(host, promise, value),
            Ok(Exit::Await(value) | Exit::Yield(value)) => {
                let awaited = self.promise_of(host, value);
                self.subscribe(
                    awaited,
                    Reaction {
                        on_value: Value::Undefined,
                        on_error: Value::Undefined,
                        result: None,
                        waiting: Some(coroutine),
                    },
                );
            }
            Err(error) => self.settle(promise, error, true),
        }
    }

    pub fn promise(&mut self) -> Obj {
        let state = PromiseState::Pending(Vec::new());
        self.heap.alloc(self.protos.promise, Kind::Promise(Box::new(state)))
    }

    pub fn promise_of(&mut self, host: &mut H, value: Value) -> Obj {
        if let Value::Object(o) = &value
            && matches!(self.heap.get(*o).kind, Kind::Promise(_))
        {
            return *o;
        }
        let promise = self.promise();
        self.resolve(host, promise, value);
        promise
    }

    pub fn settle(&mut self, promise: Obj, value: Value, is_error: bool) {
        let Kind::Promise(state) = &mut self.heap.get_mut(promise).kind else {
            return;
        };
        let PromiseState::Pending(reactions) = &mut **state else {
            return;
        };
        let reactions = std::mem::take(reactions);
        **state = if is_error {
            PromiseState::Rejected(value.clone())
        } else {
            PromiseState::Fulfilled(value.clone())
        };
        self.jobs
            .extend(reactions.into_iter().map(|r| Job::React(r, value.clone(), is_error)));
    }

    pub fn resolve(&mut self, host: &mut H, promise: Obj, value: Value) {
        let Value::Object(obj) = &value else {
            return self.settle(promise, value, false);
        };
        if *obj == promise {
            let error = self.fault(Fault::Type, "Chaining cycle detected for promise");
            return self.settle(promise, error, true);
        }
        self.heap.held.extend([promise, *obj]);
        let then = self.known.then;
        match self.get(host, &value, then) {
            Ok(then) if self.is_callable(&then) => self.jobs.push_back(Job::Adopt(promise, value, then)),
            Ok(_) => self.settle(promise, value, false),
            Err(error) => self.settle(promise, error, true),
        }
    }

    pub fn subscribe(&mut self, promise: Obj, reaction: Reaction) {
        let Kind::Promise(state) = &mut self.heap.get_mut(promise).kind else {
            return;
        };
        let (value, is_error) = match &mut **state {
            PromiseState::Pending(reactions) => return reactions.push(reaction),
            PromiseState::Fulfilled(value) => (value.clone(), false),
            PromiseState::Rejected(value) => (value.clone(), true),
        };
        self.jobs.push_back(Job::React(reaction, value, is_error));
    }

    pub fn resolvers(&mut self, promise: Obj) -> (Value, Value) {
        let proto = self.protos.function;
        let resolve = self.heap.alloc(proto, Kind::Resolver(promise, false));
        let reject = self.heap.alloc(proto, Kind::Resolver(promise, true));
        (resolve.into(), reject.into())
    }

    pub fn enqueue(&mut self, callback: Value) {
        self.jobs.push_back(Job::Call(callback));
    }

    pub fn run_jobs(&mut self, host: &mut H, mut report: impl FnMut(&mut Self, &mut H, Value)) {
        let held = self.heap.held.len();
        while let Some(job) = self.jobs.pop_front() {
            self.heap.held.truncate(held);
            if self.terminated {
                self.jobs.clear();
                return;
            }
            match job {
                Job::Call(callback) => {
                    if let Err(error) = self.call(host, &callback, Value::Undefined, &[]) {
                        report(self, host, error);
                    }
                }
                Job::Adopt(promise, value, then) => {
                    let (resolve, reject) = self.resolvers(promise);
                    self.pinned.extend([resolve.clone(), reject.clone()]);
                    let result = self.call(host, &then, value, &[resolve, reject]);
                    self.pinned.truncate(self.pinned.len().saturating_sub(2));
                    if let Err(error) = result {
                        self.settle(promise, error, true);
                    }
                }
                Job::React(reaction, value, is_error) => self.react(host, &reaction, value, is_error),
            }
        }
    }

    fn react(&mut self, host: &mut H, reaction: &Reaction, value: Value, is_error: bool) {
        if let Some(coroutine) = reaction.waiting {
            let with = if is_error {
                Resume::Throw(value)
            } else {
                Resume::Next(value)
            };
            return self.drive(host, coroutine, with);
        }
        let handler = if is_error {
            &reaction.on_error
        } else {
            &reaction.on_value
        };
        let height = self.pinned.len();
        self.pinned.extend(reaction.result.map(Value::Object));
        let outcome = match self.is_callable(handler) {
            true => self.call(host, handler, Value::Undefined, &[value]),
            false if is_error => Err(value),
            false => Ok(value),
        };
        self.pinned.truncate(height);
        match (reaction.result, outcome) {
            (Some(promise), Ok(value)) => self.resolve(host, promise, value),
            (Some(promise), Err(error)) => self.settle(promise, error, true),
            _ => {}
        }
    }

    fn collect(&mut self, host: &H) {
        let mut hosted = Vec::new();
        host.trace(&mut hosted);
        let mut roots = vec![self.global, self.lexicals];
        roots.extend(self.eval);
        let values = self.stack.iter().chain(&self.pinned).chain(&self.templates);
        reach_all(values.chain(&hosted), &mut roots);
        self.frames.iter().for_each(|f| f.trace(&mut roots));
        for job in &self.jobs {
            match job {
                Job::Call(value) => reach(value, &mut roots),
                Job::Adopt(promise, value, then) => {
                    roots.push(*promise);
                    reach_all([value, then], &mut roots);
                }
                Job::React(reaction, value, _) => {
                    reach(value, &mut roots);
                    reaction.trace(&mut roots);
                }
            }
        }
        let p = &self.protos;
        let protos = [
            p.object,
            p.function,
            p.array,
            p.string,
            p.number,
            p.boolean,
            p.symbol,
            p.big,
            p.error,
            p.type_error,
            p.range_error,
            p.reference_error,
            p.syntax_error,
            p.date,
            p.regex,
            p.map,
            p.set,
            p.weak_map,
            p.weak_set,
            p.promise,
            p.generator,
            p.async_generator,
            p.walker,
            p.buffer,
            p.regex_exec,
            p.array_class,
        ];
        roots.extend(protos.into_iter().flatten().chain(p.typed.iter().copied()));
        self.heap.collect(|out| out.append(&mut roots));
    }

    pub fn tidy(&mut self, host: &H) {
        if self.nested > 0 {
            return;
        }
        self.heap.held.clear();
        if self.heap.live > self.heap.limit {
            self.collect(host);
        }
    }

    fn check(&mut self, host: &H, held: usize) -> Outcome<()> {
        self.budget = CHECK_EVERY;
        self.heap.held.truncate(held);
        if self.heap.live > self.heap.limit {
            self.collect(host);
        }
        let is_late = self.deadline.is_some_and(|d| Instant::now() > d);
        if is_late || self.heap.live > MAX_LIVE {
            self.terminated = true;
        }
        if self.terminated {
            self.range_error("The script was stopped")
        } else {
            Ok(())
        }
    }

    fn unwind(&mut self, error: Value, floor: usize) -> Outcome<()> {
        while self.frames.len() > floor {
            let Some(frame) = self.frames.last_mut() else {
                break;
            };
            while let Some((target, height, is_finally)) = frame.rare.as_mut().and_then(|r| r.tries.pop()) {
                if self.terminated || matches!(error, Value::Hole) && !is_finally {
                    continue;
                }
                frame.pc = target as usize;
                self.stack.truncate(height);
                self.stack.push(error);
                return Ok(());
            }
            let down = frame.floor;
            self.frames.pop();
            self.stack.truncate(down);
        }
        Err(error)
    }

    fn refused(&mut self, error: &crate::lexer::SyntaxError) -> Value {
        let message = format!("{} (at {})", error.message, error.at);
        self.fault(Fault::Syntax, message)
    }

    fn program(
        &mut self,
        script: &crate::ast::Script,
        source: Rc<str>,
        around: Option<&Site>,
        cells: Rc<[Shared]>,
    ) -> Outcome<Obj> {
        let proto = match crate::compiler::compile(script, source, &mut self.heap, around) {
            Ok(proto) => Rc::new(proto),
            Err(error) => return Err(self.refused(&error)),
        };
        Ok(self.closure(proto, cells, Value::Object(self.global), None))
    }

    fn start(&mut self, host: &mut H, script: &crate::ast::Script, source: Rc<str>) -> Outcome {
        let closure = self.program(script, source, None, self.no_cells.clone())?;
        self.call(host, &closure.into(), Value::Object(self.global), &[])
    }

    fn prepare_eval(&mut self, proto: &Proto, base: usize, at: usize, site: u32) -> Outcome<usize> {
        let count = self.stack.len() - at - 2;
        let is_direct = self.eval.is_some() && self.stack[at].object() == self.eval;
        let Some(Value::String(text)) = self.stack.get(at + 2).filter(|_| is_direct) else {
            return Ok(count);
        };
        let source: Rc<str> = text.to_string().into();
        let script = match crate::parser::parse(&source) {
            Ok(script) => script,
            Err(error) => return Err(self.refused(&error)),
        };
        let site = &proto.sites[site as usize];
        let frame = self.frames.last();
        let cells: Vec<Shared> = site
            .visible
            .iter()
            .map(|v| match v.from.is_local {
                true => match &self.stack[base + v.from.index as usize] {
                    Value::Cell(cell) => cell.clone(),
                    other => Rc::new(RefCell::new(other.clone())),
                },
                false => frame.map_or_else(Shared::default, |f| f.cells[v.from.index as usize].clone()),
            })
            .collect();
        let this = frame.map_or(Value::Undefined, |f| f.this.clone());
        let closure = self.program(&script, source, Some(site), cells.into())?;
        self.stack.truncate(at);
        self.stack.push(closure.into());
        self.stack.push(this);
        Ok(0)
    }

    pub fn evaluate(&mut self, host: &mut H, source: &str) -> Outcome {
        let source: Rc<str> = source.into();
        match crate::parser::parse(&source) {
            Ok(script) => self.start(host, &script, source),
            Err(error) => Err(self.refused(&error)),
        }
    }

    pub fn module(&mut self, host: &mut H, source: &str) -> Outcome {
        let source: Rc<str> = source.into();
        let (script, module) = match crate::module::parse_module(&source) {
            Ok(parsed) => parsed,
            Err(error) => return Err(self.refused(&error)),
        };
        let run = self.start(host, &script, source)?;
        let names = |list: &[Rc<str>]| list.iter().map(|n| Value::from(&**n)).collect::<Vec<_>>();
        let numbers = |list: &[usize]| list.iter().map(|n| Value::from(*n as f64)).collect::<Vec<_>>();
        let (requests, fixed) = (names(&module.requests), names(&module.fixed));
        let (sources, stars) = (numbers(&module.sources), numbers(&module.stars));
        let mut parts = vec![run];
        for list in [requests, sources, stars, fixed] {
            parts.push(self.array(list).into());
        }
        Ok(self.array(parts).into())
    }

    fn closure(&mut self, proto: Rc<Proto>, cells: Rc<[Shared]>, this: Value, home: Option<Obj>) -> Obj {
        let closure = Closure {
            proto,
            cells,
            this,
            home,
            fields: Vec::new(),
            is_ready: false,
        };
        self.heap.alloc(self.protos.function, Kind::Function(Box::new(closure)))
    }

    #[inline(always)]
    fn cut(&mut self, height: usize) {
        while self.stack.len() > height
            && let Some(value) = self.stack.pop()
        {
            value.discard();
        }
    }

    #[inline(always)]
    fn pop(&mut self) -> Value {
        self.stack.pop().unwrap_or_default()
    }

    fn pop_held(&mut self) -> Value {
        let value = self.pop();
        self.heap.hold(&value);
        value
    }

    fn global_place(&mut self, key: Key, cache: Option<&std::cell::Cell<Cache>>) -> Option<(Obj, u32)> {
        if let Some(known) = cache.map(std::cell::Cell::get)
            && known.shape == GLOBAL_MARK
            && known.epoch == self.globals_epoch
        {
            return Some((Obj(known.holder), known.slot));
        }
        let found = [self.lexicals, self.global]
            .into_iter()
            .find_map(|o| Some((o, self.heap.find(o, key)?.slot)))?;
        if let Some(cache) = cache {
            cache.set(Cache {
                shape: GLOBAL_MARK,
                holder: found.0.0,
                slot: found.1,
                epoch: self.globals_epoch,
            });
        }
        Some(found)
    }

    fn get_global(&mut self, host: &mut H, proto: &Proto, name: u32) -> Outcome {
        let key = proto.names[name as usize];
        let place = self.global_place(key, proto.cache(name).map(Ways::first));
        let global = Value::Object(self.global);
        match place.map(|(o, slot)| self.heap.slot(o, slot).clone()) {
            Some(Value::Hole) => {
                let name = self.heap.text_of(key);
                Err(self.fault(
                    Fault::Reference,
                    format!("Cannot access '{name}' before initialization"),
                ))
            }
            Some(value) => self.finish_get(host, &global, value),
            None if self.has(host, self.global, key)? => self.get(host, &global, key),
            None => {
                let name = self.heap.text_of(key).to_string();
                match host.named(self, &name) {
                    Some(value) => Ok(value),
                    None => Err(self.fault(Fault::Reference, format!("{name} is not defined"))),
                }
            }
        }
    }

    fn put_global(&mut self, host: &mut H, key: Key, value: Value) -> Outcome<()> {
        if let Some(place) = self.heap.find(self.lexicals, key) {
            let Key::Name(id) = key else {
                return Ok(());
            };
            if self.consts.contains(&id) {
                return self.type_error("Assignment to constant variable.");
            }
            self.heap.set_slot(self.lexicals, place.slot, value);
            return Ok(());
        }
        self.set(host, &Value::Object(self.global), key, value)
    }

    #[inline]
    fn quick_field(&self, receiver: Option<&Value>, proto: &Proto, name: u32) -> Option<Value> {
        let Some(Value::Object(obj)) = receiver else {
            return None;
        };
        let shape = self.heap.shape_of(*obj)?;
        let known = proto.cache(name)?.known(shape)?;
        let holder = match known.holder {
            OWN_HOLDER => *obj,
            _ if known.epoch != self.heap.epoch => return None,
            ABSENT => return Some(Value::Undefined),
            holder => Obj(holder),
        };
        let value = self.heap.slot(holder, known.slot);
        (!matches!(value, Value::Accessor(_))).then(|| value.clone())
    }

    fn get_cached(&mut self, host: &mut H, receiver: &Value, proto: &Proto, name: u32) -> Outcome {
        let key = proto.names[name as usize];
        let Value::Object(obj) = receiver else {
            return self.get(host, receiver, key);
        };
        let Some(cache) = proto.cache(name) else {
            return self.get(host, receiver, key);
        };
        let shape = self.heap.shape_of(*obj);
        if let Some(known) = shape.and_then(|s| cache.known(s)) {
            if known.holder == OWN_HOLDER {
                let value = self.heap.slot(*obj, known.slot).clone();
                return self.finish_get(host, receiver, value);
            }
            if known.epoch == self.heap.epoch && known.holder != ABSENT {
                let value = self.heap.slot(Obj(known.holder), known.slot).clone();
                return self.finish_get(host, receiver, value);
            }
        }
        if key == self.known.length
            && let Kind::Array = self.heap.get(*obj).kind
        {
            return Ok(self.heap.length(*obj).into());
        }
        if let (Some(shape), Key::Name(_)) = (shape, key) {
            self.fill(cache, *obj, shape, key);
        }
        self.get(host, receiver, key)
    }

    fn fill(&mut self, cache: &Ways, obj: Obj, shape: u32, key: Key) {
        if let Some(place) = self.heap.find(obj, key) {
            return cache.keep(Cache {
                shape,
                holder: OWN_HOLDER,
                slot: place.slot,
                epoch: 0,
            });
        }
        let is_own_name = key == self.known.length || key == self.known.name || key == self.known.prototype;
        if is_own_name || matches!(self.heap.get(obj).kind, Kind::Proxy(..)) {
            return;
        }
        let mut at = self.heap.get(obj).proto;
        while let Some(holder) = at {
            if matches!(self.heap.get(holder).kind, Kind::Proxy(..)) {
                return;
            }
            if let Some(place) = self.heap.find(holder, key) {
                return cache.keep(Cache {
                    shape,
                    holder: holder.0,
                    slot: place.slot,
                    epoch: self.heap.epoch,
                });
            }
            at = self.heap.get(holder).proto;
        }
        cache.keep(Cache {
            shape,
            holder: ABSENT,
            slot: 0,
            epoch: self.heap.epoch,
        });
    }

    fn may_add(&self, obj: Obj, key: Key) -> bool {
        let is_plain = matches!(self.heap.get(obj).kind, Kind::Plain) && !self.heap.is_parent(obj);
        let mut at = Some(obj);
        while let Some(holder) = at {
            let object = self.heap.get(holder);
            if matches!(object.kind, Kind::Proxy(..)) || self.heap.find(holder, key).is_some() {
                return false;
            }
            at = object.proto;
        }
        is_plain && matches!(key, Key::Name(_))
    }

    fn set_cached(&mut self, host: &mut H, receiver: &Value, proto: &Proto, name: u32, value: Value) -> Outcome<()> {
        let key = proto.names[name as usize];
        if let (Value::Object(obj), Some(cache)) = (receiver, proto.cache(name)) {
            let shape = self.heap.shape_of(*obj);
            if let Some(known) = shape.and_then(|s| cache.known(s)) {
                if known.holder == ABSENT {
                    let object = self.heap.get(*obj);
                    let is_plain = matches!(object.kind, Kind::Plain) && object.extensible;
                    if is_plain && known.epoch == self.heap.epoch && !self.heap.is_parent(*obj) {
                        self.heap.extend(*obj, known.slot, value);
                        return Ok(());
                    }
                } else if !matches!(self.heap.slot(*obj, known.slot), Value::Accessor(_)) {
                    self.heap.set_slot(*obj, known.slot, value);
                    return Ok(());
                }
            }
            if let Some(shape) = shape
                && self.may_add(*obj, key)
            {
                self.set(host, receiver, key, value)?;
                if let Some(next) = self.heap.shape_of(*obj).filter(|next| *next != shape) {
                    cache.keep(Cache {
                        shape,
                        holder: ABSENT,
                        slot: next,
                        epoch: self.heap.epoch,
                    });
                }
                return Ok(());
            }
            if let (Some(shape), Key::Name(_)) = (shape, key)
                && let Some(place) = self.heap.find(*obj, key)
                && place.flags & WRITABLE != 0
            {
                cache.keep(Cache {
                    shape,
                    holder: OWN_HOLDER,
                    slot: place.slot,
                    epoch: 0,
                });
            }
        }
        self.set(host, receiver, key, value)
    }

    #[inline]
    fn element(&self, obj: Obj, number: f64) -> Option<Value> {
        let at = number as usize;
        let found = self.heap.get(obj).elements.get(at).filter(|_| at as f64 == number)?;
        (!matches!(found, Value::Hole)).then(|| found.clone())
    }

    fn get_index(&mut self, host: &mut H, receiver: &Value, index: &Value) -> Outcome {
        if let (Value::Object(obj), Value::Number(n)) = (receiver, index)
            && let Some(value) = self.element(*obj, *n)
        {
            return Ok(value);
        }
        if receiver.is_nullish() {
            let what = if matches!(receiver, Value::Null) {
                "null"
            } else {
                "undefined"
            };
            let name = self.to_text(host, index).map(|t| t.to_string()).unwrap_or_default();
            return self.type_error(format!("Cannot read properties of {what} (reading '{name}')"));
        }
        if matches!(index, Value::Object(_)) {
            self.heap.hold(receiver);
        }
        let key = self.to_key(host, index)?;
        self.get(host, receiver, key)
    }

    fn set_index(&mut self, host: &mut H, receiver: &Value, index: &Value, value: Value) -> Outcome<()> {
        if let (Value::Object(obj), Value::Number(n)) = (receiver, index) {
            let object = self.heap.get_mut(*obj);
            let at = *n as usize;
            if at as f64 == *n
                && !object.frozen
                && let Some(slot) = object.elements.get_mut(at)
                && !matches!(slot, Value::Hole)
            {
                *slot = value;
                return Ok(());
            }
        }
        if matches!(index, Value::Object(_)) {
            self.heap.hold(receiver);
            self.heap.hold(&value);
        }
        let key = self.to_key(host, index)?;
        self.set(host, receiver, key, value)
    }

    pub fn loosely_equals(&mut self, host: &mut H, a: &Value, b: &Value) -> Outcome<bool> {
        Ok(match (a, b) {
            (Value::Undefined | Value::Null, Value::Undefined | Value::Null) => true,
            (Value::Undefined | Value::Null, other) | (other, Value::Undefined | Value::Null) => {
                matches!(other, Value::Object(Obj::GHOST))
            }
            (Value::Big(x), Value::Number(y)) | (Value::Number(y), Value::Big(x)) => {
                x.compare_number(*y) == Some(Ordering::Equal)
            }
            (Value::Big(x), Value::String(y)) | (Value::String(y), Value::Big(x)) => {
                Big::parse(&y.to_string()).is_some_and(|y| y == **x)
            }
            (Value::Number(x), Value::String(y)) | (Value::String(y), Value::Number(x)) => *x == number::parse(y),
            (Value::Bool(x), other) | (other, Value::Bool(x)) if !matches!(other, Value::Bool(_)) => {
                let number = Value::Number(f64::from(u8::from(*x)));
                return self.loosely_equals(host, &number, other);
            }
            (Value::Object(_), Value::Object(_)) => a.strictly_equals(b),
            (Value::Object(_), other) => {
                let primitive = self.to_primitive(host, a, "default")?;
                return self.loosely_equals(host, &primitive, other);
            }
            (other, Value::Object(_)) => {
                let primitive = self.to_primitive(host, b, "default")?;
                return self.loosely_equals(host, other, &primitive);
            }
            _ => a.strictly_equals(b),
        })
    }

    pub fn instance_of(&mut self, host: &mut H, value: &Value, class: &Value) -> Outcome<bool> {
        let Value::Object(obj) = class else {
            return self.type_error("Right-hand side of 'instanceof' is not callable");
        };
        let special = self.get(host, class, Key::Symbol(self.symbols.has_instance))?;
        if !special.is_nullish() {
            return Ok(self
                .call(host, &special, class.clone(), std::slice::from_ref(value))?
                .truthy());
        }
        if !self.is_callable(class) {
            return self.type_error("Right-hand side of 'instanceof' is not callable");
        }
        if let Kind::Bound(bound) = &self.heap.get(*obj).kind {
            let target = bound.0.clone();
            return self.instance_of(host, value, &target);
        }
        let key = self.known.prototype;
        let Value::Object(wanted) = self.get(host, class, key)? else {
            return Ok(false);
        };
        let Value::Object(start) = value else {
            return Ok(false);
        };
        let mut at = self.parent_of(host, *start)?;
        while let Some(proto) = at {
            if proto == wanted {
                return Ok(true);
            }
            at = self.parent_of(host, proto)?;
        }
        Ok(false)
    }

    pub fn join(&mut self, a: &Str, b: &Str) -> Outcome {
        if a.len() + b.len() > MAX_TEXT {
            return self.range_error("Invalid string length");
        }
        Ok(a.join(b).into())
    }

    fn add(&mut self, host: &mut H, a: &Value, b: &Value) -> Outcome {
        if let (Value::String(a), Value::String(b)) = (a, b) {
            return self.join(a, b);
        }
        let a = self.to_primitive(host, a, "default")?;
        let b = self.to_primitive(host, b, "default")?;
        if matches!(a, Value::String(_)) || matches!(b, Value::String(_)) {
            let (a, b) = (self.to_text(host, &a)?, self.to_text(host, &b)?);
            return self.join(&a, &b);
        }
        if matches!(a, Value::Big(_)) || matches!(b, Value::Big(_)) {
            return self.big_arithmetic(Binary::Add, &a, &b);
        }
        Ok(Value::Number(self.to_number(host, &a)? + self.to_number(host, &b)?))
    }

    fn compare(&mut self, host: &mut H, operator: Binary, a: &Value, b: &Value) -> Outcome<bool> {
        let a = self.to_primitive(host, a, "number")?;
        let b = self.to_primitive(host, b, "number")?;
        if let (Value::String(a), Value::String(b)) = (&a, &b) {
            return Ok(match operator {
                Binary::Lt => a < b,
                Binary::Le => a <= b,
                Binary::Gt => a > b,
                _ => a >= b,
            });
        }
        if matches!(a, Value::Big(_)) || matches!(b, Value::Big(_)) {
            let order = self.big_order(host, &a, &b)?;
            return Ok(order.is_some_and(|o| match operator {
                Binary::Lt => o.is_lt(),
                Binary::Le => o.is_le(),
                Binary::Gt => o.is_gt(),
                _ => o.is_ge(),
            }));
        }
        let (a, b) = (self.to_number(host, &a)?, self.to_number(host, &b)?);
        Ok(match operator {
            Binary::Lt => a < b,
            Binary::Le => a <= b,
            Binary::Gt => a > b,
            _ => a >= b,
        })
    }

    fn make_numeric(&mut self, host: &mut H, value: &Value) -> Outcome {
        match self.to_primitive(host, value, "number")? {
            Value::Big(big) => Ok(Value::Big(big)),
            other => Ok(Value::Number(self.to_number(host, &other)?)),
        }
    }

    fn big_order(&mut self, host: &mut H, a: &Value, b: &Value) -> Outcome<Option<Ordering>> {
        Ok(match (a, b) {
            (Value::Big(a), Value::Big(b)) => Some(a.cmp(b)),
            (Value::Big(a), Value::String(b)) => Big::parse(&b.to_string()).map(|b| (**a).cmp(&b)),
            (Value::Big(a), b) => {
                let b = self.to_number(host, b)?;
                a.compare_number(b)
            }
            _ => self.big_order(host, b, a)?.map(Ordering::reverse),
        })
    }

    fn big_arithmetic(&mut self, operator: Binary, a: &Value, b: &Value) -> Outcome {
        let (Value::Big(a), Value::Big(b)) = (a, b) else {
            return self.type_error("Cannot mix BigInt and other types, use explicit conversions");
        };
        let made = match operator {
            Binary::Add => Some(a.add(b)),
            Binary::Sub => Some(a.subtract(b)),
            Binary::Mul => a.multiply(b),
            Binary::Div | Binary::Rem => match a.divide(b) {
                Some((quotient, _)) if operator == Binary::Div => Some(quotient),
                Some((_, rest)) => Some(rest),
                None => return self.range_error("Division by zero"),
            },
            Binary::Exp => a.power(b),
            Binary::Shl => a.shift(b, true),
            Binary::Shr => a.shift(b, false),
            Binary::BitAnd => Some(a.bitwise(Bitwise::And, b)),
            Binary::BitOr => Some(a.bitwise(Bitwise::Or, b)),
            Binary::BitXor => Some(a.bitwise(Bitwise::Xor, b)),
            _ => return self.type_error("BigInts have no unsigned right shift, use >> instead"),
        };
        match made {
            Some(made) => Ok(made.into()),
            None => self.range_error("Maximum BigInt size exceeded"),
        }
    }

    pub fn to_big(&mut self, host: &mut H, value: &Value) -> Outcome<Rc<Big>> {
        let value = self.to_primitive(host, value, "number")?;
        let made = match &value {
            Value::Big(big) => return Ok(big.clone()),
            Value::Bool(b) => Big::from_number(f64::from(u8::from(*b))),
            Value::String(text) => Big::parse(&text.to_string()),
            _ => return self.type_error("Cannot convert the value to a BigInt"),
        };
        match made {
            Some(big) => Ok(Rc::new(big)),
            None => Err(self.fault(Fault::Syntax, "Cannot convert the text to a BigInt")),
        }
    }

    fn stepped(&mut self, host: &mut H, value: &Value, by: i32) -> Outcome {
        Ok(match self.make_numeric(host, value)? {
            Value::Big(big) => {
                let step = Big::from_number(f64::from(by)).unwrap_or_default();
                big.add(&step).into()
            }
            value => Value::Number(self.to_number(host, &value)? + f64::from(by)),
        })
    }

    fn binary(&mut self, host: &mut H, operator: Binary, a: &Value, b: &Value) -> Outcome {
        if let (Value::Number(x), Value::Number(y)) = (a, b) {
            let (x, y) = (*x, *y);
            return Ok(match operator {
                Binary::Add => Value::Number(x + y),
                Binary::Lt => Value::Bool(x < y),
                Binary::Le => Value::Bool(x <= y),
                Binary::Gt => Value::Bool(x > y),
                Binary::Ge => Value::Bool(x >= y),
                Binary::Eq | Binary::StrictEq => Value::Bool(x == y),
                Binary::Ne | Binary::StrictNe => Value::Bool(x != y),
                Binary::InstanceOf => Value::Bool(self.instance_of(host, a, b)?),
                Binary::In => return self.type_error("Cannot use 'in' operator to search in a number"),
                operator => Value::Number(arithmetic(operator, x, y)),
            });
        }
        if matches!(operator, Binary::StrictEq | Binary::StrictNe) {
            return Ok(Value::Bool(a.strictly_equals(b) == (operator == Binary::StrictEq)));
        }
        self.heap.hold(a);
        self.heap.hold(b);
        Ok(match operator {
            Binary::Eq => Value::Bool(self.loosely_equals(host, a, b)?),
            Binary::Ne => Value::Bool(!self.loosely_equals(host, a, b)?),
            Binary::Add => return self.add(host, a, b),
            Binary::Lt | Binary::Le | Binary::Gt | Binary::Ge => Value::Bool(self.compare(host, operator, a, b)?),
            Binary::InstanceOf => Value::Bool(self.instance_of(host, a, b)?),
            Binary::In => {
                let Value::Object(obj) = b else {
                    return self.type_error("Cannot use 'in' operator to search in a primitive value");
                };
                let key = self.to_key(host, a)?;
                Value::Bool(self.has(host, *obj, key)?)
            }
            operator => {
                let (a, b) = (self.make_numeric(host, a)?, self.make_numeric(host, b)?);
                match (&a, &b) {
                    (Value::Number(x), Value::Number(y)) => Value::Number(arithmetic(operator, *x, *y)),
                    _ => return self.big_arithmetic(operator, &a, &b),
                }
            }
        })
    }

    fn type_of(&self, value: &Value) -> Str {
        let kind = match value {
            Value::Undefined | Value::Hole | Value::Object(Obj::GHOST) => 0,
            Value::Bool(_) => 1,
            Value::Number(_) => 2,
            Value::String(_) => 3,
            Value::Symbol(_) => 4,
            Value::Big(_) => 5,
            Value::Object(o) if self.heap.get(*o).is_callable() => 6,
            _ => KINDS.len(),
        };
        self.kinds[kind].clone()
    }

    pub fn define_accessor(&mut self, obj: Obj, key: Key, kind: MemberKind, function: Value, flags: u8) {
        let old = self.heap.find(obj, key).map(|p| self.heap.slot(obj, p.slot).clone());
        let (get, set) = match old {
            Some(Value::Accessor(pair)) => (pair.0.clone(), pair.1.clone()),
            _ => (Value::Undefined, Value::Undefined),
        };
        let pair = if kind == MemberKind::Getter {
            (function, set)
        } else {
            (get, function)
        };
        self.heap.define(obj, key, Value::Accessor(Rc::new(pair)), flags);
    }

    fn name_closure(&mut self, function: &Value, key: Key) {
        if let Value::Object(o) = function
            && let Kind::Function(closure) = &self.heap.get(*o).kind
            && closure.proto.name.is_empty()
        {
            let name = self.known.name;
            let text = self.heap.text_of(key);
            self.heap.define(*o, name, text.into(), crate::heap::CONFIGURABLE);
        }
    }

    pub fn copy_own(&mut self, host: &mut H, to: Obj, from: &Value, except: &[Key]) -> Outcome<()> {
        let source = match from {
            Value::Object(o) => *o,
            Value::String(_) => self.to_object(from)?,
            _ => return Ok(()),
        };
        for (key, flags) in self.enumerable_keys(host, source)? {
            if flags & crate::heap::ENUMERABLE != 0 && !except.contains(&key) {
                let value = self.get(host, &source.into(), key)?;
                self.heap.define(to, key, value, PLAIN);
            }
        }
        Ok(())
    }

    fn for_in_keys(&mut self, host: &mut H, value: &Value) -> Outcome<Obj> {
        let mut out = Vec::new();
        let mut seen = Vec::new();
        let mut at = if value.is_nullish() {
            None
        } else {
            Some(self.to_object(value)?)
        };
        while let Some(obj) = at {
            for (key, flags) in self.enumerable_keys(host, obj)? {
                let is_new = !matches!(key, Key::Symbol(_)) && (at == value.object() || !seen.contains(&key));
                if is_new && flags & crate::heap::ENUMERABLE != 0 {
                    out.push(self.key_value(key));
                }
                if is_new {
                    seen.push(key);
                }
            }
            at = self
                .heap
                .get(obj)
                .proto
                .filter(|p| Some(*p) != self.protos.object && Some(*p) != self.protos.array);
        }
        Ok(self.array(out))
    }

    fn make_class(&mut self, host: &mut H, is_derived: bool) -> Outcome<()> {
        let class = self.pop_held();
        let parent = self.pop_held();
        let Value::Object(function) = class else {
            return Ok(());
        };
        let mut above = self.protos.object;
        if is_derived {
            let key = self.known.prototype;
            above = match &parent {
                Value::Null => None,
                Value::Object(p) if self.heap.get(*p).is_callable() => {
                    self.heap.set_proto(function, Some(*p));
                    self.get(host, &parent, key)?.object()
                }
                _ => return self.type_error("Class extends value is not a constructor or null"),
            };
        }
        let holder = self.heap.alloc(above, Kind::Plain);
        let (constructor, prototype) = (self.known.constructor, self.known.prototype);
        self.heap.define(holder, constructor, function.into(), HIDDEN);
        self.heap.define(function, prototype, holder.into(), 0);
        if let Kind::Function(closure) = &mut self.heap.get_mut(function).kind {
            closure.home = Some(holder);
        }
        self.stack.push(function.into());
        self.stack.push(holder.into());
        Ok(())
    }

    fn set_home(&mut self, function: &Value, home: Obj) {
        if let Value::Object(o) = function
            && let Kind::Function(closure) = &mut self.heap.get_mut(*o).kind
        {
            closure.home = Some(home);
        }
    }

    fn class_member(&mut self, host: &mut H, kind: MemberKind, is_static: bool) -> Outcome<()> {
        let (function, key) = (self.pop(), self.pop());
        let key = self.to_key(host, &key)?;
        let height = self.stack.len();
        let target = &self.stack[height - if is_static { 2 } else { 1 }];
        let Value::Object(target) = *target else {
            return Ok(());
        };
        self.set_home(&function, target);
        self.name_closure(&function, key);
        match kind {
            MemberKind::Method => self.heap.define(target, key, function, HIDDEN),
            kind => self.define_accessor(target, key, kind, function, crate::heap::CONFIGURABLE),
        }
        Ok(())
    }

    fn class_field(&mut self, host: &mut H, is_static: bool) -> Outcome<()> {
        let (thunk, key) = (self.pop(), self.pop());
        let height = self.stack.len();
        let (Value::Object(class), Value::Object(holder)) = (&self.stack[height - 2], &self.stack[height - 1]) else {
            return Ok(());
        };
        let (class, holder) = (*class, *holder);
        self.set_home(&thunk, if is_static { class } else { holder });
        if is_static {
            let value = if thunk.is_undefined() {
                thunk
            } else {
                self.call(host, &thunk, class.into(), &[])?
            };
            let key = self.to_key(host, &key)?;
            self.heap.define(class, key, value, PLAIN);
        } else if let Kind::Function(closure) = &mut self.heap.get_mut(class).kind {
            closure.fields.push((key, thunk));
        }
        Ok(())
    }

    fn super_call(&mut self, host: &mut H, arguments: &[Value]) -> Outcome {
        let Some(frame) = self.frames.last() else {
            return Ok(Value::Undefined);
        };
        let (callee, new_target) = (frame.callee, frame.new_target);
        let (Some(new_target), Some(parent)) = (new_target, self.heap.get(callee).proto) else {
            return self.type_error("'super' keyword unexpected here");
        };
        if !matches!(frame.this, Value::Hole) {
            return Err(self.fault(Fault::Reference, "Super constructor may only be called once"));
        }
        let this = self.construct(host, parent, arguments, new_target)?;
        self.init_fields(host, callee, &this)?;
        if let Some(frame) = self.frames.last_mut() {
            frame.this = this.clone();
        }
        Ok(this)
    }

    fn uninitialized(&mut self) -> Value {
        self.fault(Fault::Reference, "Cannot access a variable before initialization")
    }

    fn template(&mut self, proto: &Proto, index: u32) -> Value {
        if let Some(known) = proto.template_objects[index as usize].get() {
            return known.into();
        }
        let parts = &proto.templates[index as usize];
        let cooked = self.array(parts.cooked.clone());
        let raw = self.array(parts.raw.clone());
        let key = self.heap.named("raw");
        self.heap.define(cooked, key, raw.into(), 0);
        self.templates.push(cooked.into());
        proto.template_objects[index as usize].set(Some(cooked));
        cooked.into()
    }

    fn run(&mut self, host: &mut H, floor: usize) -> Outcome<Exit> {
        let held = self.heap.held.len();
        loop {
            match self.execute(host, floor, held) {
                Ok(exit) => return Ok(exit),
                Err(error) => self.unwind(error, floor)?,
            }
        }
    }

    #[allow(clippy::too_many_lines)]
    fn execute(&mut self, host: &mut H, floor: usize, held: usize) -> Outcome<Exit> {
        let Some(frame) = self.frames.last() else {
            return Ok(Exit::Return(Value::Undefined));
        };
        let mut proto = frame.proto.clone();
        let mut pc = frame.pc;
        let mut base = frame.base;
        macro_rules! save {
            () => {
                if let Some(frame) = self.frames.last_mut() {
                    frame.pc = pc;
                }
            };
        }
        macro_rules! load {
            () => {
                if let Some(frame) = self.frames.last() {
                    proto = frame.proto.clone();
                    pc = frame.pc;
                    base = frame.base;
                }
            };
        }
        macro_rules! jump {
            ($target:expr) => {{
                let target = $target as usize;
                if target < pc {
                    self.budget -= 1;
                    if self.budget == 0 {
                        save!();
                        self.check(host, held)?;
                    }
                }
                pc = target;
            }};
        }
        macro_rules! enter {
            ($result:expr) => {{
                if $result {
                    self.budget -= 1;
                    if self.budget == 0 {
                        self.check(host, held)?;
                    }
                    load!();
                }
            }};
        }
        loop {
            let op = proto.code[pc];
            pc += 1;
            match op {
                Op::Const(index) => self.stack.push(proto.constants[index as usize].clone()),
                Op::Int(value) => self.stack.push(Value::Number(f64::from(value))),
                Op::Undefined => self.stack.push(Value::Undefined),
                Op::Null => self.stack.push(Value::Null),
                Op::True => self.stack.push(Value::Bool(true)),
                Op::False => self.stack.push(Value::Bool(false)),
                Op::Hole => self.stack.push(Value::Hole),
                Op::StrictThis => {
                    let this = self.frames.last().map_or(Value::Undefined, |f| f.this.clone());
                    if matches!(this, Value::Hole) {
                        save!();
                        return Err(self.fault(Fault::Reference, UNREADY_THIS));
                    }
                    self.stack.push(this);
                }
                Op::This => {
                    let this = self.frames.last().map_or(Value::Undefined, |f| f.this.clone());
                    self.stack.push(match this {
                        Value::Undefined | Value::Null => Value::Object(self.global),
                        Value::Hole => {
                            save!();
                            return Err(self.fault(Fault::Reference, UNREADY_THIS));
                        }
                        this => this,
                    });
                }
                Op::NewTarget => {
                    let target = self.frames.last().and_then(|f| f.new_target);
                    self.stack.push(target.map_or(Value::Undefined, Value::Object));
                }
                Op::Callee => {
                    let callee = self.frames.last().map_or(self.global, |f| f.callee);
                    self.stack.push(callee.into());
                }
                Op::Pop => {
                    self.stack.pop();
                }
                Op::Dup => {
                    let value = top!(self);
                    self.stack.push(value);
                }
                Op::Dup2 => {
                    let height = self.stack.len();
                    self.stack.extend_from_within(height - 2..);
                }
                Op::Swap => {
                    let height = self.stack.len();
                    self.stack.swap(height - 1, height - 2);
                }
                Op::Pick(depth) => {
                    let value = self.stack[self.stack.len() - 1 - depth as usize].clone();
                    self.stack.push(value);
                }
                Op::GetLocal(slot) => {
                    let value = self.stack[base + slot as usize].clone();
                    self.stack.push(value);
                }
                Op::GetLocals(first, second) => {
                    let value = self.stack[base + first as usize].clone();
                    self.stack.push(value);
                    let value = self.stack[base + second as usize].clone();
                    self.stack.push(value);
                }
                Op::SetLocal(slot) => {
                    let value = top!(self);
                    self.stack[base + slot as usize].put(value);
                }
                Op::PopLocal(slot) => {
                    let value = self.pop();
                    self.stack[base + slot as usize].put(value);
                }
                Op::GetCell(slot) => {
                    let value = match &self.stack[base + slot as usize] {
                        Value::Cell(cell) => cell.borrow().clone(),
                        other => other.clone(),
                    };
                    if matches!(value, Value::Hole) {
                        save!();
                        return Err(self.uninitialized());
                    }
                    self.stack.push(value);
                }
                Op::SetCell(slot) | Op::InitCell(slot) => {
                    let value = top!(self);
                    if let Value::Cell(cell) = &self.stack[base + slot as usize] {
                        *cell.borrow_mut() = value;
                    }
                }
                Op::NewCell(slot) => {
                    self.stack[base + slot as usize] = Value::Cell(Rc::new(RefCell::new(Value::Hole)));
                }
                Op::BoxLocal(slot) => {
                    let value = std::mem::take(&mut self.stack[base + slot as usize]);
                    self.stack[base + slot as usize] = Value::Cell(Rc::new(RefCell::new(value)));
                }
                Op::CopyCell(slot) => {
                    if let Value::Cell(cell) = &self.stack[base + slot as usize] {
                        let copy = Rc::new(RefCell::new(cell.borrow().clone()));
                        self.stack[base + slot as usize] = Value::Cell(copy);
                    }
                }
                Op::GetUp(index) => {
                    let value = self.frames.last().map(|f| f.cells[index as usize].borrow().clone());
                    match value.unwrap_or_default() {
                        Value::Hole => {
                            save!();
                            return Err(self.uninitialized());
                        }
                        value => self.stack.push(value),
                    }
                }
                Op::SetUp(index) => {
                    let value = top!(self);
                    if let Some(frame) = self.frames.last() {
                        *frame.cells[index as usize].borrow_mut() = value;
                    }
                }
                Op::GetGlobal(name) => {
                    save!();
                    let value = self.get_global(host, &proto, name)?;
                    self.stack.push(value);
                }
                Op::SetGlobal(name) => {
                    save!();
                    let value = top!(self);
                    self.put_global(host, proto.names[name as usize], value)?;
                }
                Op::TypeofGlobal(name) => {
                    save!();
                    let key = proto.names[name as usize];
                    let known = match self.global_place(key, None) {
                        Some((o, slot)) => self.heap.slot(o, slot).clone(),
                        None => {
                            let name = self.heap.text_of(key).to_string();
                            host.named(self, &name).unwrap_or_default()
                        }
                    };
                    let global = Value::Object(self.global);
                    let value = self.finish_get(host, &global, known)?;
                    let text = self.type_of(&value);
                    self.stack.push(text.into());
                }
                Op::DeclareVar(name) => {
                    let key = proto.names[name as usize];
                    if self.heap.find(self.global, key).is_none() {
                        self.heap
                            .define(self.global, key, Value::Undefined, WRITABLE | crate::heap::ENUMERABLE);
                    }
                }
                Op::DeclareLexical(name) => {
                    self.heap
                        .define(self.lexicals, proto.names[name as usize], Value::Hole, PLAIN);
                    self.globals_epoch += 1;
                }
                Op::InitLexical(name) => {
                    let value = top!(self);
                    self.heap
                        .define(self.lexicals, proto.names[name as usize], value, PLAIN);
                }
                Op::ConstAssign(_) => {
                    save!();
                    return self.type_error("Assignment to constant variable.");
                }
                Op::GetField(name) => {
                    if let Some(value) = self.quick_field(self.stack.last(), &proto, name) {
                        if let Some(top) = self.stack.last_mut() {
                            top.put(value);
                        }
                        continue;
                    }
                    save!();
                    let receiver = self.pop();
                    let value = self.get_cached(host, &receiver, &proto, name)?;
                    self.stack.push(value);
                }
                Op::GetLocalField(slot, name) => {
                    let receiver = &self.stack[base + slot as usize];
                    if let Some(value) = self.quick_field(Some(receiver), &proto, name) {
                        self.stack.push(value);
                        continue;
                    }
                    save!();
                    let receiver = receiver.clone();
                    let value = self.get_cached(host, &receiver, &proto, name)?;
                    self.stack.push(value);
                }
                Op::GetThisField(name) => {
                    let this = self.frames.last().map(|f| &f.this);
                    if let Some(value) = self.quick_field(this, &proto, name) {
                        self.stack.push(value);
                        continue;
                    }
                    let this = this.cloned().unwrap_or_default();
                    save!();
                    let receiver = match this {
                        Value::Undefined | Value::Null => Value::Object(self.global),
                        Value::Hole => return Err(self.fault(Fault::Reference, UNREADY_THIS)),
                        this => this,
                    };
                    let value = self.get_cached(host, &receiver, &proto, name)?;
                    self.stack.push(value);
                }
                Op::GetMethod(name) => {
                    if let Some(value) = self.quick_field(self.stack.last(), &proto, name) {
                        self.stack.push(value);
                        let height = self.stack.len();
                        self.stack.swap(height - 1, height - 2);
                        continue;
                    }
                    save!();
                    let receiver = self.pop();
                    let value = self.get_cached(host, &receiver, &proto, name)?;
                    self.stack.push(value);
                    self.stack.push(receiver);
                }
                Op::SetField(name) => {
                    save!();
                    let (value, receiver) = (self.pop(), self.pop());
                    self.set_cached(host, &receiver, &proto, name, value.clone())?;
                    self.stack.push(value);
                }
                Op::GetIndex => {
                    if let [.., Value::Object(obj), Value::Number(n)] = self.stack[..]
                        && let Some(value) = self.element(obj, n)
                    {
                        self.stack.pop();
                        if let Some(top) = self.stack.last_mut() {
                            *top = value;
                        }
                        continue;
                    }
                    save!();
                    let (index, receiver) = (self.pop(), self.pop());
                    let value = self.get_index(host, &receiver, &index)?;
                    self.stack.push(value);
                }
                Op::GetIndexMethod => {
                    save!();
                    let (index, receiver) = (self.pop(), self.pop());
                    let value = self.get_index(host, &receiver, &index)?;
                    self.stack.push(value);
                    self.stack.push(receiver);
                }
                Op::SetIndex => {
                    save!();
                    let (value, index, receiver) = (self.pop(), self.pop(), self.pop());
                    self.set_index(host, &receiver, &index, value.clone())?;
                    self.stack.push(value);
                }
                Op::GetSuper | Op::SetSuper => {
                    save!();
                    let value = if matches!(op, Op::SetSuper) {
                        Some(self.pop_held())
                    } else {
                        None
                    };
                    let key = self.pop_held();
                    let key = self.to_key(host, &key)?;
                    let frame = self.frames.last();
                    let this = frame.map(|f| f.this.clone()).unwrap_or_default();
                    let parent = frame.and_then(|f| f.home).and_then(|h| self.heap.get(h).proto);
                    if let Some(value) = value {
                        if let Some(parent) = parent
                            && !self.set_for(host, parent, key, value.clone(), &this)?
                        {
                            return Err(self.fault(Fault::Type, "Cannot assign through super"));
                        }
                        self.stack.push(value);
                        continue;
                    }
                    let mut found = Value::Undefined;
                    let mut at = parent;
                    while let Some(obj) = at {
                        if let Some((value, _)) = self.get_own(obj, key) {
                            found = self.finish_get(host, &this, value)?;
                            break;
                        }
                        at = self.heap.get(obj).proto;
                    }
                    self.stack.push(found);
                }
                Op::Delete => {
                    save!();
                    let (key, target) = (self.pop_held(), self.pop_held());
                    let key = self.to_key(host, &key)?;
                    let obj = self.to_object(&target)?;
                    let done = self.delete(host, obj, key)?;
                    self.stack.push(done.into());
                }
                Op::SetHome(depth) => {
                    let height = self.stack.len();
                    let (function, holder) = (&self.stack[height - 1], &self.stack[height - 1 - depth as usize]);
                    if let (function @ Value::Object(_), Value::Object(home)) = (function.clone(), holder) {
                        self.set_home(&function, *home);
                    }
                }
                Op::DefineField(name) => {
                    let value = self.pop_held();
                    let key = proto.names[name as usize];
                    if let Some(Value::Object(obj)) = self.stack.last() {
                        let obj = *obj;
                        if key == self.known.proto {
                            if matches!(value, Value::Object(_) | Value::Null) {
                                self.heap.set_proto(obj, value.object());
                            }
                            continue;
                        }
                        self.heap.define(obj, key, value, PLAIN);
                    }
                }
                Op::DefineComputed => {
                    save!();
                    let (value, key) = (self.pop_held(), self.pop_held());
                    let key = self.to_key(host, &key)?;
                    if let Some(Value::Object(obj)) = self.stack.last() {
                        let obj = *obj;
                        self.name_closure(&value, key);
                        self.heap.define(obj, key, value, PLAIN);
                    }
                }
                Op::DefineAccessor(kind) => {
                    save!();
                    let (function, key) = (self.pop_held(), self.pop_held());
                    let key = self.to_key(host, &key)?;
                    if let Some(Value::Object(obj)) = self.stack.last() {
                        let obj = *obj;
                        self.set_home(&function, obj);
                        let flags = crate::heap::ENUMERABLE | crate::heap::CONFIGURABLE;
                        self.define_accessor(obj, key, kind, function, flags);
                    }
                }
                Op::SpreadObject => {
                    save!();
                    let source = self.pop_held();
                    if let Some(Value::Object(obj)) = self.stack.last() {
                        self.copy_own(host, *obj, &source, &[])?;
                    }
                }
                Op::NewObject(count) => {
                    let object = self.object();
                    if count > 0 {
                        self.heap.expect(object, count as usize);
                    }
                    self.stack.push(object.into());
                }
                Op::NewArray(count) => {
                    let elements = self.stack.split_off(self.stack.len() - count as usize);
                    let array = self.array(elements);
                    self.stack.push(array.into());
                }
                Op::Append => {
                    let value = self.pop_held();
                    if let Some(Value::Object(array)) = self.stack.last() {
                        self.heap.get_mut(*array).elements.push(value);
                    }
                }
                Op::AppendHole => {
                    if let Some(Value::Object(array)) = self.stack.last() {
                        self.heap.get_mut(*array).elements.push(Value::Hole);
                    }
                }
                Op::AppendSpread => {
                    save!();
                    let source = self.pop_held();
                    if let Some(Value::Object(array)) = self.stack.last() {
                        let array = *array;
                        self.iterate(host, &source, |vm, _, value| {
                            vm.heap.get_mut(array).elements.push(value);
                            Ok(())
                        })?;
                    }
                }
                Op::RestObject(count) => {
                    save!();
                    let keys = self.stack.split_off(self.stack.len() - count as usize);
                    let keys = keys.iter().map(|k| self.to_key(host, k)).collect::<Outcome<Vec<_>>>()?;
                    let source = self.pop_held();
                    let rest = self.object();
                    self.stack.push(rest.into());
                    self.copy_own(host, rest, &source, &keys)?;
                }
                Op::RestArguments(from) => {
                    let rest = self
                        .frames
                        .last()
                        .map(|f| f.arguments().iter().skip(from as usize).cloned().collect());
                    let rest = self.array(rest.unwrap_or_default());
                    self.stack.push(rest.into());
                }
                Op::Arguments => {
                    let list = self.frames.last().map(|f| f.arguments().to_vec()).unwrap_or_default();
                    let arguments = self.heap.alloc(self.protos.object, Kind::Arguments);
                    let length = self.known.length;
                    self.heap.define(arguments, length, list.len().into(), HIDDEN);
                    let array = self.protos.array.map(Value::Object).unwrap_or_default();
                    let iterator = Key::Symbol(self.symbols.iterator);
                    let values = self.get(host, &array, iterator)?;
                    self.heap.define(arguments, iterator, values, HIDDEN);
                    let callee = self.frames.last().map_or(self.global, |f| f.callee);
                    let key = self.heap.named("callee");
                    self.heap.define(arguments, key, callee.into(), HIDDEN);
                    self.heap.get_mut(arguments).elements = list;
                    self.stack.push(arguments.into());
                }
                Op::Binary(operator) => {
                    let height = self.stack.len();
                    if let [.., Value::Number(a), Value::Number(b)] = &self.stack[..] {
                        let (a, b) = (*a, *b);
                        if let Some(value) = numeric(operator, a, b) {
                            if let Some(value) = self.stack.pop() {
                                value.discard();
                            }
                            self.stack[height - 2].put(value);
                            continue;
                        }
                    }
                    save!();
                    let (b, a) = (self.pop(), self.pop());
                    let value = self.binary(host, operator, &a, &b)?;
                    self.stack.push(value);
                }
                Op::BinaryInt(operator, by) => {
                    if let Some(Value::Number(a)) = self.stack.last()
                        && let Some(value) = numeric(operator, *a, f64::from(by))
                    {
                        if let Some(top) = self.stack.last_mut() {
                            top.put(value);
                        }
                        continue;
                    }
                    save!();
                    let a = self.pop();
                    let value = self.binary(host, operator, &a, &Value::Number(f64::from(by)))?;
                    self.stack.push(value);
                }
                Op::JumpUnless(operator, target) => {
                    let is_met = if let [.., Value::Number(a), Value::Number(b)] = self.stack[..] {
                        self.cut(self.stack.len() - 2);
                        holds(operator, a, b)
                    } else {
                        save!();
                        let (b, a) = (self.pop(), self.pop());
                        self.binary(host, operator, &a, &b)?.truthy()
                    };
                    if !is_met {
                        jump!(target);
                    }
                }
                Op::JumpUnlessInt(operator, slot, by, target) => {
                    let by = f64::from(by);
                    let is_met = if let Value::Number(a) = self.stack[base + slot as usize] {
                        holds(operator, a, by)
                    } else {
                        save!();
                        let a = self.stack[base + slot as usize].clone();
                        self.binary(host, operator, &a, &Value::Number(by))?.truthy()
                    };
                    if !is_met {
                        jump!(target);
                    }
                }
                Op::JumpUnlessLocals(operator, first, second, target) => {
                    let (first, second) = (base + first as usize, base + second as usize);
                    let is_met = if let (Value::Number(a), Value::Number(b)) = (&self.stack[first], &self.stack[second])
                    {
                        holds(operator, *a, *b)
                    } else {
                        save!();
                        let (a, b) = (self.stack[first].clone(), self.stack[second].clone());
                        self.binary(host, operator, &a, &b)?.truthy()
                    };
                    if !is_met {
                        jump!(target);
                    }
                }
                Op::Combine(operator, first, second, to) => {
                    let (first, second) = (base + first as usize, base + second as usize);
                    let quick = match (&self.stack[first], &self.stack[second]) {
                        (Value::Number(a), Value::Number(b)) => numeric(operator, *a, *b),
                        _ => None,
                    };
                    let value = match quick {
                        Some(value) => value,
                        None => {
                            save!();
                            let (a, b) = (self.stack[first].clone(), self.stack[second].clone());
                            self.binary(host, operator, &a, &b)?
                        }
                    };
                    self.stack[base + to as usize].put(value);
                }
                Op::StepLocal(slot, by) => {
                    let at = base + slot as usize;
                    if let Value::Number(n) = &mut self.stack[at] {
                        *n += f64::from(by);
                        continue;
                    }
                    save!();
                    let value = self.stack[at].clone();
                    self.stack[at] = self.stepped(host, &value, i32::from(by))?;
                }
                Op::Negate => {
                    save!();
                    let value = self.pop();
                    let value = match self.make_numeric(host, &value)? {
                        Value::Big(big) => big.negate().into(),
                        value => Value::Number(-self.to_number(host, &value)?),
                    };
                    self.stack.push(value);
                }
                Op::ToNumber => {
                    if !matches!(self.stack.last(), Some(Value::Number(_))) {
                        save!();
                        let value = self.pop();
                        let number = self.to_number(host, &value)?;
                        self.stack.push(Value::Number(number));
                    }
                }
                Op::ToNumeric => {
                    if !matches!(self.stack.last(), Some(Value::Number(_))) {
                        save!();
                        let value = self.pop();
                        let value = self.make_numeric(host, &value)?;
                        self.stack.push(value);
                    }
                }
                Op::Not => {
                    let value = self.pop();
                    self.stack.push(Value::Bool(!value.truthy()));
                }
                Op::BitNot => {
                    save!();
                    let value = self.pop();
                    let value = match self.make_numeric(host, &value)? {
                        Value::Big(big) => big.invert().into(),
                        value => Value::Number(f64::from(!number::to_int32(self.to_number(host, &value)?))),
                    };
                    self.stack.push(value);
                }
                Op::Typeof => {
                    let value = self.pop_held();
                    let text = self.type_of(&value);
                    self.stack.push(text.into());
                }
                Op::Increment(by) => {
                    if let Some(Value::Number(n)) = self.stack.last_mut() {
                        *n += f64::from(by);
                        continue;
                    }
                    save!();
                    let value = self.pop();
                    let value = self.stepped(host, &value, by)?;
                    self.stack.push(value);
                }
                Op::Jump(target) => {
                    let end = pc as u32;
                    jump!(target);
                    if target < end
                        && let Some(next) = jit::enter(&proto, target, end, &mut self.stack, base, &mut self.budget)
                    {
                        pc = next as usize;
                    }
                }
                Op::JumpIfFalse(target) => {
                    if !self.pop().truthy() {
                        jump!(target);
                    }
                }
                Op::JumpIfTrue(target) => {
                    if self.pop().truthy() {
                        jump!(target);
                    }
                }
                Op::JumpIfFalseKeep(target) => match self.stack.last().is_some_and(Value::truthy) {
                    true => drop(self.stack.pop()),
                    false => jump!(target),
                },
                Op::JumpIfTrueKeep(target) => match self.stack.last().is_some_and(Value::truthy) {
                    true => jump!(target),
                    false => drop(self.stack.pop()),
                },
                Op::JumpIfPresentKeep(target) => match self.stack.last().is_none_or(Value::is_nullish) {
                    true => drop(self.stack.pop()),
                    false => jump!(target),
                },
                Op::JumpIfNullish(target) => {
                    if let Some(value) = self.stack.last_mut().filter(|v| v.is_nullish()) {
                        *value = Value::Undefined;
                        jump!(target);
                    }
                }
                Op::JumpIfCalleeNullish(target) => {
                    let height = self.stack.len();
                    if self.stack[height - 2].is_nullish() {
                        self.stack.pop();
                        self.stack[height - 2] = Value::Undefined;
                        jump!(target);
                    }
                }
                Op::JumpIfDefined(target) => match self.stack.last().is_none_or(Value::is_undefined) {
                    true => drop(self.stack.pop()),
                    false => jump!(target),
                },
                Op::Call(count) => {
                    save!();
                    let at = self.stack.len() - count as usize - 2;
                    enter!(self.invoke(host, at, count as usize)?);
                }
                Op::Eval(count, site) => {
                    save!();
                    let at = self.stack.len() - count as usize - 2;
                    let count = self.prepare_eval(&proto, base, at, site)?;
                    enter!(self.invoke(host, at, count)?);
                }
                Op::CallSpread => {
                    save!();
                    let list = self.pop_held();
                    let list = self.list(host, &list)?;
                    let at = self.stack.len() - 2;
                    let count = list.len();
                    self.stack.extend(list);
                    enter!(self.invoke(host, at, count)?);
                }
                Op::New(_) | Op::NewSpread => {
                    save!();
                    let list = match op {
                        Op::New(count) => self.stack.split_off(self.stack.len() - count as usize),
                        _ => {
                            let list = self.pop_held();
                            self.list(host, &list)?
                        }
                    };
                    let at = self.stack.len() - 1;
                    let target = self.stack[at].object().unwrap_or(self.global);
                    let count = list.len();
                    self.stack.push(Value::Undefined);
                    self.stack.extend(list);
                    enter!(self.build(host, at, count, target)?);
                }
                Op::SuperCall(count) => {
                    save!();
                    let list = self.stack[self.stack.len() - count as usize..].to_vec();
                    let this = self.super_call(host, &list)?;
                    self.stack.truncate(self.stack.len() - count as usize);
                    self.stack.push(this);
                }
                Op::SuperSpread => {
                    save!();
                    let list = top!(self);
                    let list = self.list(host, &list)?;
                    let this = self.super_call(host, &list)?;
                    self.stack.pop();
                    self.stack.push(this);
                }
                Op::SuperForward => {
                    save!();
                    let list = self.frames.last().map(|f| f.arguments().to_vec()).unwrap_or_default();
                    let this = self.super_call(host, &list)?;
                    self.stack.push(this);
                }
                Op::Closure(index) => {
                    let inner = proto.functions[index as usize].clone();
                    let frame = self.frames.last();
                    let cells = inner.captures.iter().map(|capture| match capture.is_local {
                        true => match &self.stack[base + capture.index as usize] {
                            Value::Cell(cell) => cell.clone(),
                            other => Rc::new(RefCell::new(other.clone())),
                        },
                        false => match frame {
                            Some(frame) => frame.cells[capture.index as usize].clone(),
                            None => Shared::default(),
                        },
                    });
                    let cells: Rc<[Shared]> = match inner.captures.is_empty() {
                        true => self.no_cells.clone(),
                        false => cells.collect(),
                    };
                    let (this, home) = match frame.filter(|_| inner.is_arrow) {
                        Some(frame) => (frame.this.clone(), frame.home),
                        None => (Value::Undefined, None),
                    };
                    let closure = self.closure(inner, cells, this, home);
                    self.stack.push(closure.into());
                }
                Op::MakeClass(is_derived) => {
                    save!();
                    self.make_class(host, is_derived)?;
                }
                Op::ClassMember(kind, is_static) => {
                    save!();
                    self.class_member(host, kind, is_static)?;
                }
                Op::ClassField(is_static) => {
                    save!();
                    self.class_field(host, is_static)?;
                }
                Op::ClassBlock => {
                    save!();
                    let body = self.pop_held();
                    let class = self.stack[self.stack.len() - 2].clone();
                    if let Value::Object(home) = class {
                        self.set_home(&body, home);
                    }
                    self.call(host, &body, class, &[])?;
                }
                Op::ToKey => {
                    save!();
                    if !matches!(
                        self.stack.last(),
                        Some(Value::Number(_) | Value::String(_) | Value::Symbol(_) | Value::Big(_))
                    ) {
                        let value = self.pop_held();
                        let key = self.to_key(host, &value)?;
                        let key = self.key_value(key);
                        self.stack.push(key);
                    }
                }
                Op::TemplateObject(index) => {
                    let object = self.template(&proto, index);
                    self.stack.push(object);
                }
                Op::Regex(index) => {
                    save!();
                    let (body, flags) = &proto.regexes[index as usize];
                    let regex = self.new_regex(&Str::from(&**body), &Str::from(&**flags))?;
                    self.stack.push(regex);
                }
                Op::Join(count) => {
                    save!();
                    let from = self.stack.len() - count as usize;
                    let mut whole = Str::from("");
                    for at in from..from + count as usize {
                        let part = self.stack[at].clone();
                        let part = self.to_text(host, &part)?;
                        if let Value::String(joined) = self.join(&whole, &part)? {
                            whole = joined;
                        }
                    }
                    self.stack.truncate(from);
                    self.stack.push(whole.into());
                }
                Op::Iterate => {
                    save!();
                    let source = self.pop_held();
                    let (iterator, next) = self.walk(host, &source)?;
                    self.stack.extend([iterator, next]);
                }
                Op::IterateAsync => {
                    save!();
                    let source = self.pop_held();
                    let key = Key::Symbol(self.symbols.async_iterator);
                    let method = self.get(host, &source, key)?;
                    let iterator = match self.is_callable(&method) {
                        true => self.call(host, &method, source, &[])?,
                        false => {
                            let global = Value::Object(self.global);
                            let wrap = self.get_named(host, &global, "\0asyncFromSync")?;
                            self.call(host, &wrap, Value::Undefined, &[source])?
                        }
                    };
                    let next = self.known.next;
                    let next = self.get(host, &iterator, next)?;
                    self.stack.extend([iterator, next]);
                }
                Op::IterNext(slot, target) => {
                    let at = base + slot as usize;
                    save!();
                    let iterator = self.stack[at].clone();
                    let mut next = std::mem::take(&mut self.stack[at + 1]);
                    let step = self.step(host, &iterator, &mut next);
                    if step.is_err() {
                        self.stack[at] = Value::Undefined;
                    }
                    self.stack[at + 1] = next;
                    match step? {
                        Some(value) => self.stack.push(value),
                        None => {
                            self.stack[at] = Value::Undefined;
                            jump!(target);
                        }
                    }
                }
                Op::IterCallNext(slot) => {
                    save!();
                    let at = base + slot as usize;
                    let (iterator, next) = (self.stack[at].clone(), self.stack[at + 1].clone());
                    let result = self.call(host, &next, iterator, &[])?;
                    self.stack.push(result);
                }
                Op::IterResult(target) => {
                    save!();
                    let result = self.pop_held();
                    match self.unwrap_step(host, &result)? {
                        Some(value) => self.stack.push(value),
                        None => jump!(target),
                    }
                }
                Op::IterTake(slot) => {
                    save!();
                    let at = base + slot as usize;
                    let iterator = self.stack[at].clone();
                    let mut next = std::mem::take(&mut self.stack[at + 1]);
                    let step = self.step(host, &iterator, &mut next)?;
                    self.stack[at + 1] = next;
                    if step.is_none() {
                        self.stack[at] = Value::Undefined;
                    }
                    self.stack.push(step.unwrap_or_default());
                }
                Op::IterRest(slot) => {
                    save!();
                    let at = base + slot as usize;
                    let iterator = self.stack[at].clone();
                    let mut next = std::mem::take(&mut self.stack[at + 1]);
                    let mut rest = Vec::new();
                    while let Some(value) = self.step(host, &iterator, &mut next)? {
                        rest.push(value);
                    }
                    let rest = self.array(rest);
                    self.stack.push(rest.into());
                }
                Op::IterAbort(slot) => {
                    save!();
                    let at = base + slot as usize;
                    let iterator = std::mem::take(&mut self.stack[at]);
                    let next = std::mem::take(&mut self.stack[at + 1]);
                    drop(self.close(host, &iterator, &next));
                }
                Op::IterClose(slot) => {
                    save!();
                    let at = base + slot as usize;
                    let iterator = std::mem::take(&mut self.stack[at]);
                    let next = std::mem::take(&mut self.stack[at + 1]);
                    self.close(host, &iterator, &next)?;
                }
                Op::ForInKeys => {
                    save!();
                    let source = self.pop_held();
                    let keys = self.for_in_keys(host, &source)?;
                    self.stack.extend([keys.into(), Value::Number(0.0)]);
                }
                Op::PushTry(target) | Op::PushFinally(target) => {
                    let height = self.stack.len();
                    if let Some(frame) = self.frames.last_mut() {
                        frame
                            .rare()
                            .tries
                            .push((target, height, matches!(op, Op::PushFinally(_))));
                    }
                }
                Op::PopTry => {
                    if let Some(frame) = self.frames.last_mut() {
                        frame.rare().tries.pop();
                    }
                }
                Op::Throw => {
                    save!();
                    return Err(self.pop_held());
                }
                Op::Return => {
                    let mut value = self.pop();
                    let Some(frame) = self.frames.pop() else {
                        return Ok(Exit::Return(value));
                    };
                    if frame.new_target.is_some() && !matches!(value, Value::Object(_)) {
                        value = frame.this;
                        if matches!(value, Value::Hole) {
                            let message = "Must call super constructor before returning from a derived constructor";
                            return Err(self.fault(Fault::Reference, message));
                        }
                    }
                    self.cut(frame.floor);
                    if self.frames.len() == floor {
                        return Ok(Exit::Return(value));
                    }
                    self.stack.push(value);
                    load!();
                }
                Op::Yield | Op::Await => {
                    save!();
                    let value = self.pop_held();
                    if matches!(op, Op::Await)
                        && !self
                            .frames
                            .last()
                            .is_some_and(|f| f.promise().is_some() || f.proto.is_async)
                    {
                        return self.type_error("await is only valid in async functions");
                    }
                    self.park();
                    return Ok(if matches!(op, Op::Yield) {
                        Exit::Yield(value)
                    } else {
                        Exit::Await(value)
                    });
                }
                Op::YieldAll => {
                    save!();
                    let received = self.pop_held();
                    match self.delegate(host, received)? {
                        Exit::Return(value) => {
                            self.stack.truncate(self.stack.len() - 2);
                            self.stack.push(value);
                        }
                        Exit::Yield(value) | Exit::Await(value) => {
                            pc -= 1;
                            save!();
                            self.park();
                            return Ok(Exit::Yield(value));
                        }
                    }
                }
                Op::CheckObject => {
                    if self.stack.last().is_none_or(Value::is_nullish) {
                        save!();
                        return self.type_error("Cannot destructure an undefined or null value");
                    }
                }
                Op::PrivateIn(name) => {
                    let target = self.pop_held();
                    let key = proto.names[name as usize];
                    let found = match target.object() {
                        Some(obj) => self.has(host, obj, key)?,
                        None => false,
                    };
                    self.stack.push(found.into());
                }
            }
        }
    }

    fn park(&mut self) {
        if let Some(suspended) = self.suspend()
            && let Some(coroutine) = suspended.frame.coroutine()
        {
            self.heap.get_mut(coroutine).kind = Kind::Coroutine(Box::new(suspended));
        }
    }
}

#[inline]
fn holds(operator: Binary, a: f64, b: f64) -> bool {
    match operator {
        Binary::Lt => a < b,
        Binary::Le => a <= b,
        Binary::Gt => a > b,
        Binary::Ge => a >= b,
        Binary::Ne | Binary::StrictNe => a != b,
        _ => a == b,
    }
}

#[inline]
fn numeric(operator: Binary, a: f64, b: f64) -> Option<Value> {
    Some(match operator {
        Binary::Add => Value::Number(a + b),
        Binary::Sub => Value::Number(a - b),
        Binary::In | Binary::InstanceOf => return None,
        operator if operator.compares() => Value::Bool(holds(operator, a, b)),
        operator => Value::Number(arithmetic(operator, a, b)),
    })
}

fn arithmetic(operator: Binary, a: f64, b: f64) -> f64 {
    let int = number::to_int32;
    let shift = |b| int(b) as u32 & 31;
    match operator {
        Binary::Add => a + b,
        Binary::Sub => a - b,
        Binary::Mul => a * b,
        Binary::Div => a / b,
        Binary::Rem => a % b,
        Binary::Exp => power(a, b),
        Binary::Shl => f64::from(int(a) << shift(b)),
        Binary::Shr => f64::from(int(a) >> shift(b)),
        Binary::UShr => f64::from(int(a) as u32 >> shift(b)),
        Binary::BitAnd => f64::from(int(a) & int(b)),
        Binary::BitOr => f64::from(int(a) | int(b)),
        Binary::BitXor => f64::from(int(a) ^ int(b)),
        _ => f64::NAN,
    }
}

pub fn power(a: f64, b: f64) -> f64 {
    if b.is_nan() || a.abs() == 1.0 && b.is_infinite() {
        f64::NAN
    } else {
        a.powf(b)
    }
}
