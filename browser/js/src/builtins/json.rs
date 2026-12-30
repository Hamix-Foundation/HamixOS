use std::collections::HashMap;

use super::Methods;
use crate::heap::{ENUMERABLE, HIDDEN, Key, Kind, PLAIN};
use crate::number;
use crate::value::{Obj, Str, Value};
use crate::vm::{Call, Fault, Host, Outcome, Vm};

const MAX_DEPTH: u32 = 500;
const RAW_MARK: &str = "\0raw";

struct Reader<'a> {
    units: &'a [u16],
    at: usize,
    depth: u32,
    last: (usize, usize),
    spans: Option<Spans>,
}

type Spans = HashMap<(Obj, Key), (Value, usize, usize)>;

impl Reader<'_> {
    fn space(&mut self) {
        while matches!(self.units.get(self.at), Some(9 | 10 | 13 | 32)) {
            self.at += 1;
        }
    }

    fn fail<H: Host, T>(&self, vm: &mut Vm<H>) -> Outcome<T> {
        let message = match self.units.get(self.at) {
            Some(unit) => {
                let shown = String::from_utf16_lossy(&[*unit]);
                format!("Unexpected token '{shown}' in JSON at position {}", self.at)
            }
            None => "Unexpected end of JSON input".into(),
        };
        Err(vm.fault(Fault::Syntax, message))
    }

    fn eat(&mut self, unit: u8) -> bool {
        let found = self.units.get(self.at) == Some(&u16::from(unit));
        self.at += usize::from(found);
        found
    }

    fn word(&mut self, text: &str) -> bool {
        let found = text
            .bytes()
            .enumerate()
            .all(|(i, b)| self.units.get(self.at + i) == Some(&u16::from(b)));
        self.at += if found { text.len() } else { 0 };
        found
    }

    fn string<H: Host>(&mut self, vm: &mut Vm<H>) -> Outcome<Str> {
        let from = self.at;
        while let Some(unit) = self.units.get(self.at) {
            match unit {
                34 => {
                    self.at += 1;
                    return Ok(Str::from_units(&self.units[from..self.at - 1]));
                }
                92 | 0..=31 => break,
                _ => self.at += 1,
            }
        }
        let mut out = self.units[from..self.at].to_vec();
        loop {
            let Some(unit) = self.units.get(self.at).copied() else {
                return self.fail(vm);
            };
            self.at += 1;
            match unit {
                34 => return Ok(Str::from_units(&out)),
                92 => {
                    let escaped = self.units.get(self.at).and_then(|u| u8::try_from(*u).ok()).unwrap_or(0);
                    self.at += 1;
                    out.push(match escaped {
                        b'n' => 10,
                        b't' => 9,
                        b'r' => 13,
                        b'b' => 8,
                        b'f' => 12,
                        b'"' | b'\\' | b'/' => u16::from(escaped),
                        b'u' => {
                            let digits = self.units.get(self.at..self.at + 4).unwrap_or(&[]);
                            let digit = |u: &u16| char::from_u32(u32::from(*u)).and_then(|c| c.to_digit(16));
                            let digits: Option<Vec<u32>> = digits.iter().map(digit).collect();
                            let Some(digits) = digits.filter(|d| d.len() == 4) else {
                                return self.fail(vm);
                            };
                            self.at += 4;
                            digits.iter().fold(0, |v, d| v << 4 | *d as u16)
                        }
                        _ => {
                            self.at -= 1;
                            return self.fail(vm);
                        }
                    });
                }
                0..=31 => {
                    self.at -= 1;
                    return self.fail(vm);
                }
                unit => out.push(unit),
            }
        }
    }

    fn number<H: Host>(&mut self, vm: &mut Vm<H>) -> Outcome {
        let from = self.at;
        self.eat(b'-');
        let first = self.at;
        while matches!(self.units.get(self.at), Some(48..=57 | 43 | 45 | 46 | 69 | 101)) {
            self.at += 1;
        }
        let text: String = self.units[from..self.at].iter().map(|u| char::from(*u as u8)).collect();
        let is_padded = self.units.get(first) == Some(&48) && matches!(self.units.get(first + 1), Some(48..=57));
        match text.parse::<f64>() {
            Ok(value) if self.at > first && !is_padded && !text.ends_with('.') => Ok(value.into()),
            _ => {
                self.at = from;
                self.fail(vm)
            }
        }
    }

    fn value<H: Host>(&mut self, vm: &mut Vm<H>) -> Outcome {
        self.space();
        self.depth += 1;
        if self.depth > MAX_DEPTH {
            return vm.range_error("The JSON text is nested too deeply");
        }
        let start = self.at;
        let value = match self.units.get(self.at).and_then(|u| u8::try_from(*u).ok()) {
            Some(b'"') => {
                self.at += 1;
                self.string(vm)?.into()
            }
            Some(b'{') => {
                self.at += 1;
                self.members(vm)?.into()
            }
            Some(b'[') => {
                self.at += 1;
                self.elements(vm)?.into()
            }
            Some(b't') if self.word("true") => true.into(),
            Some(b'f') if self.word("false") => false.into(),
            Some(b'n') if self.word("null") => Value::Null,
            Some(b'-' | b'0'..=b'9') => self.number(vm)?,
            _ => return self.fail(vm),
        };
        self.depth -= 1;
        self.last = (start, self.at);
        Ok(value)
    }

    fn members<H: Host>(&mut self, vm: &mut Vm<H>) -> Outcome<Obj> {
        let object = vm.object();
        self.space();
        if self.eat(b'}') {
            return Ok(object);
        }
        loop {
            self.space();
            if !self.eat(b'"') {
                return self.fail(vm);
            }
            let name = self.string(vm)?;
            self.space();
            if !self.eat(b':') {
                return self.fail(vm);
            }
            let value = self.value(vm)?;
            let key = vm.heap.key(&name);
            if let Some(spans) = &mut self.spans
                && value.object().is_none()
            {
                spans.insert((object, key), (value.clone(), self.last.0, self.last.1));
            }
            vm.heap.define(object, key, value, PLAIN);
            self.space();
            if self.eat(b'}') {
                return Ok(object);
            }
            if !self.eat(b',') {
                return self.fail(vm);
            }
        }
    }

    fn elements<H: Host>(&mut self, vm: &mut Vm<H>) -> Outcome<Obj> {
        let mut list = Vec::new();
        let mut places = Vec::new();
        self.space();
        if self.eat(b']') {
            return Ok(vm.array(list));
        }
        loop {
            list.push(self.value(vm)?);
            if self.spans.is_some() {
                places.push(self.last);
            }
            self.space();
            if self.eat(b']') {
                let primitives: Vec<(usize, Value, (usize, usize))> = places
                    .into_iter()
                    .enumerate()
                    .filter(|(i, _)| list[*i].object().is_none())
                    .map(|(i, place)| (i, list[i].clone(), place))
                    .collect();
                let array = vm.array(list);
                if let Some(spans) = &mut self.spans {
                    for (index, value, (from, to)) in primitives {
                        spans.insert((array, Key::Index(index as u32)), (value, from, to));
                    }
                }
                return Ok(array);
            }
            if !self.eat(b',') {
                return self.fail(vm);
            }
        }
    }
}

struct Writer {
    out: Vec<u16>,
    indent: Vec<u16>,
    depth: usize,
    open: Vec<Obj>,
    replacer: Value,
    allowed: Option<Vec<Key>>,
}

fn quote(text: &Str, out: &mut Vec<u16>) {
    out.push(34);
    let units = text.units().to_vec();
    let is_high = |unit: &u16| (0xd800..0xdc00).contains(unit);
    let is_low = |unit: &u16| (0xdc00..0xe000).contains(unit);
    for (at, &unit) in units.iter().enumerate() {
        match unit {
            34 | 92 => out.extend([92, unit]),
            10 => out.extend([92, 110]),
            13 => out.extend([92, 114]),
            9 => out.extend([92, 116]),
            8 => out.extend([92, 98]),
            12 => out.extend([92, 102]),
            0..=31 => out.extend(format!("\\u{unit:04x}").encode_utf16()),
            _ if is_high(&unit) && !units.get(at + 1).is_some_and(is_low)
                || is_low(&unit) && !at.checked_sub(1).is_some_and(|before| is_high(&units[before])) =>
            {
                out.extend(format!("\\u{unit:04x}").encode_utf16())
            }
            _ => out.push(unit),
        }
    }
    out.push(34);
}

impl Writer {
    fn text(&mut self, text: &str) {
        self.out.extend(text.encode_utf16());
    }

    fn line(&mut self) {
        if !self.indent.is_empty() {
            self.out.push(10);
            for _ in 0..self.depth {
                self.out.extend_from_slice(&self.indent);
            }
        }
    }

    fn property<H: Host>(&mut self, vm: &mut Vm<H>, host: &mut H, holder: Obj, key: Key) -> Outcome<bool> {
        let mut value = vm.get(host, &holder.into(), key)?;
        if let Value::Object(_) = value {
            let to_json = vm.known.to_json;
            let method = vm.get(host, &value, to_json)?;
            if vm.is_callable(&method) {
                let name = vm.key_value(key);
                value = vm.call(host, &method, value, &[name])?;
            }
        }
        if !self.replacer.is_undefined() {
            let replacer = self.replacer.clone();
            let name = vm.key_value(key);
            value = vm.call(host, &replacer, holder.into(), &[name, value])?;
        }
        if let Some(Kind::Boxed(inner)) = vm.kind_of(&value)
            && !matches!(inner, Value::Symbol(_))
        {
            value = inner.clone();
        }
        match &value {
            Value::Null => self.text("null"),
            Value::Bool(b) => self.text(if *b { "true" } else { "false" }),
            Value::Number(n) if n.is_finite() => self.text(&number::to_text(*n)),
            Value::Number(_) => self.text("null"),
            Value::String(text) => quote(text, &mut self.out),
            Value::Big(_) => return vm.type_error("Do not know how to serialize a BigInt"),
            Value::Object(o) if !vm.is_callable(&value) => self.object(vm, host, *o)?,
            _ => return Ok(false),
        }
        Ok(true)
    }

    fn object<H: Host>(&mut self, vm: &mut Vm<H>, host: &mut H, object: Obj) -> Outcome<()> {
        if is_raw(vm, &object.into()) {
            let name = vm.heap.named("rawJSON");
            if let Value::String(text) = vm.get(host, &object.into(), name)? {
                self.out.extend(text.units().to_vec());
                return Ok(());
            }
        }
        if self.open.contains(&object) {
            return vm.type_error("Converting circular structure to JSON");
        }
        if self.open.len() > MAX_DEPTH as usize {
            return vm.range_error("Maximum call stack size exceeded");
        }
        self.open.push(object);
        self.depth += 1;
        let is_array = matches!(vm.heap.get(object).kind, Kind::Array);
        self.text(if is_array { "[" } else { "{" });
        let mut is_first = true;
        if is_array {
            for i in 0..vm.heap.get(object).elements.len() as u32 {
                if !std::mem::replace(&mut is_first, false) {
                    self.out.push(44);
                }
                self.line();
                if !self.property(vm, host, object, Key::Index(i))? {
                    self.text("null");
                }
            }
        } else {
            for (key, flags) in vm.enumerable_keys(host, object)? {
                let is_allowed = self.allowed.as_ref().is_none_or(|a| a.contains(&key));
                if flags & ENUMERABLE == 0 || matches!(key, Key::Symbol(_)) || !is_allowed {
                    continue;
                }
                let before = self.out.len();
                if !is_first {
                    self.out.push(44);
                }
                self.line();
                quote(&vm.heap.text_of(key), &mut self.out);
                self.out.push(58);
                if !self.indent.is_empty() {
                    self.out.push(32);
                }
                match self.property(vm, host, object, key)? {
                    true => is_first = false,
                    false => self.out.truncate(before),
                }
            }
        }
        self.depth -= 1;
        if !is_first {
            self.line();
        }
        self.text(if is_array { "]" } else { "}" });
        self.open.pop();
        Ok(())
    }
}

struct Reviver<'a> {
    function: Value,
    units: &'a [u16],
    spans: Spans,
}

impl Reviver<'_> {
    fn revive<H: Host>(&self, vm: &mut Vm<H>, host: &mut H, holder: Obj, key: Key) -> Outcome {
        let value = vm.get(host, &holder.into(), key)?;
        if let Value::Object(object) = value {
            for (inner, flags) in vm.enumerable_keys(host, object)? {
                if flags & ENUMERABLE == 0 {
                    continue;
                }
                let new = self.revive(vm, host, object, inner)?;
                if new.is_undefined() {
                    vm.delete(host, object, inner)?;
                } else {
                    vm.heap.define(object, inner, new, PLAIN);
                }
            }
        }
        let context = vm.object();
        if let Some((parsed, from, to)) = self.spans.get(&(holder, key))
            && parsed.strictly_equals(&value)
        {
            let source = Str::from_units(&self.units[*from..*to]);
            let name = vm.heap.named("source");
            vm.heap.define(context, name, source.into(), PLAIN);
        }
        let name = vm.key_value(key);
        vm.call(host, &self.function, holder.into(), &[name, value, context.into()])
    }
}

fn read<H: Host>(
    vm: &mut Vm<H>,
    units: &[u16],
    spans: Option<Spans>,
) -> Outcome<(Value, (usize, usize), Option<Spans>)> {
    let mut reader = Reader {
        units,
        at: 0,
        depth: 0,
        last: (0, 0),
        spans,
    };
    let value = reader.value(vm)?;
    reader.space();
    if reader.at < units.len() {
        return reader.fail(vm);
    }
    Ok((value, reader.last, reader.spans))
}

impl<H: Host> Vm<H> {
    pub fn parse_json(&mut self, text: &Str) -> Outcome {
        read(self, &text.units().to_vec(), None).map(|found| found.0)
    }
}

fn parse<H: Host>(vm: &mut Vm<H>, host: &mut H, call: Call) -> Outcome {
    let text = vm.text_arg(host, &call, 0)?;
    let function = vm.arg(&call, 1);
    if !vm.is_callable(&function) {
        return vm.parse_json(&text);
    }
    let units = text.units().to_vec();
    let (value, (from, to), spans) = read(vm, &units, Some(Spans::new()))?;
    let holder = vm.object();
    let key = vm.heap.named("");
    let mut spans = spans.unwrap_or_default();
    if value.object().is_none() {
        spans.insert((holder, key), (value.clone(), from, to));
    }
    vm.heap.define(holder, key, value, PLAIN);
    let reviver = Reviver {
        function,
        units: &units,
        spans,
    };
    reviver.revive(vm, host, holder, key)
}

fn raw_json<H: Host>(vm: &mut Vm<H>, host: &mut H, call: Call) -> Outcome {
    let text = vm.text_arg(host, &call, 0)?;
    let units = text.units().to_vec();
    let is_space = |unit: Option<&u16>| matches!(unit, Some(9 | 10 | 13 | 32));
    if is_space(units.first()) || is_space(units.last()) || vm.parse_json(&text)?.object().is_some() {
        return Err(vm.fault(Fault::Syntax, "JSON.rawJSON needs the text of a primitive value"));
    }
    let object = vm.heap.alloc(None, Kind::Plain);
    let mark = vm.heap.named(RAW_MARK);
    vm.heap.define(object, mark, true.into(), 0);
    let name = vm.heap.named("rawJSON");
    vm.heap.define(object, name, text.into(), ENUMERABLE);
    let made = vm.heap.get_mut(object);
    made.extensible = false;
    made.frozen = true;
    Ok(object.into())
}

fn is_raw<H: Host>(vm: &mut Vm<H>, value: &Value) -> bool {
    let mark = vm.heap.named(RAW_MARK);
    value
        .object()
        .is_some_and(|object| vm.heap.find(object, mark).is_some())
}

pub fn install<H: Host>(vm: &mut Vm<H>) {
    let json = vm.object();
    let methods: &Methods<H> = &[
        ("parse", 2, parse),
        ("rawJSON", 1, raw_json),
        ("isRawJSON", 1, |vm, _, call| {
            let value = vm.arg(&call, 0);
            Ok(is_raw(vm, &value).into())
        }),
        ("stringify", 3, stringify),
    ];
    vm.methods(json, methods);
    let tag = Key::Symbol(vm.symbols.to_string_tag);
    vm.heap.define(json, tag, "JSON".into(), HIDDEN);
    vm.set_global("JSON", json.into());
}

fn stringify<H: Host>(vm: &mut Vm<H>, host: &mut H, call: Call) -> Outcome {
    let replacer = vm.arg(&call, 1);
    let is_function = vm.is_callable(&replacer);
    let allowed = match vm.kind_of(&replacer) {
        Some(Kind::Array) => {
            let list = vm.list(host, &replacer)?;
            Some(list.iter().map(|k| vm.to_key(host, k)).collect::<Outcome<Vec<_>>>()?)
        }
        _ => None,
    };
    let indent = match vm.arg(&call, 2) {
        Value::Number(n) => vec![32; n.clamp(0.0, 10.0) as usize],
        Value::String(text) => text.slice(0, text.len().min(10)).units().to_vec(),
        _ => Vec::new(),
    };
    let mut writer = Writer {
        out: Vec::new(),
        indent,
        depth: 0,
        open: Vec::new(),
        replacer: if is_function { replacer } else { Value::Undefined },
        allowed,
    };
    let holder = vm.object();
    let key = vm.heap.named("");
    let value = vm.arg(&call, 0);
    vm.heap.define(holder, key, value, PLAIN);
    Ok(match writer.property(vm, host, holder, key)? {
        true => Str::from_units(&writer.out).into(),
        false => Value::Undefined,
    })
}
