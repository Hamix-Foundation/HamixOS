use std::rc::Rc;

use super::Methods;
use crate::heap::{Kind, PLAIN, WRITABLE};
use crate::regex::{Captures, Regex};
use crate::value::{Str, Units, Value};
use crate::vm::{Call, Fault, Host, Outcome, Vm};

const CACHED: usize = 256;

impl<H: Host> Vm<H> {
    pub fn new_regex(&mut self, body: &Str, flags: &Str) -> Outcome {
        let key = (body.clone(), flags.clone());
        let regex = match self.regexes.get(&key) {
            Some(known) => known.clone(),
            None => {
                let made = match Regex::new(body, flags) {
                    Ok(regex) => Rc::new(regex),
                    Err(message) => return Err(self.fault(Fault::Syntax, message)),
                };
                if self.regexes.len() >= CACHED {
                    self.regexes.clear();
                }
                self.regexes.insert(key, made.clone());
                made
            }
        };
        let object = self.heap.alloc(self.protos.regex, Kind::Regex(regex));
        let key = self.known.last_index;
        self.heap.define(object, key, 0.0.into(), WRITABLE);
        Ok(object.into())
    }

    pub fn match_regex(&mut self, regex: &Regex, text: &Str, from: usize) -> Outcome<Option<Captures>> {
        match regex.exec(&text.units(), from) {
            Ok(Some(found)) => {
                self.last_match = Some((text.clone(), found.clone()));
                Ok(Some(found))
            }
            Ok(None) => Ok(None),
            Err(_) => self.range_error("The regular expression takes too long"),
        }
    }

    fn last_group(&self, index: usize) -> Value {
        let found = self.last_match.as_ref().and_then(|(text, found)| {
            let (from, to) = (*found.get(index)?)?;
            Some(text.slice(from, to))
        });
        found.unwrap_or_else(|| "".into()).into()
    }

    fn named_groups(&mut self, regex: &Regex, values: &[Value]) -> Value {
        if regex.names.is_empty() {
            return Value::Undefined;
        }
        let groups = self.heap.alloc(None, Kind::Plain);
        for (name, index) in &regex.names {
            let key = self.heap.named(name);
            let value = values.get(*index as usize).cloned().unwrap_or_default();
            if !value.is_undefined() || self.heap.find(groups, key).is_none() {
                self.heap.define(groups, key, value, PLAIN);
            }
        }
        groups.into()
    }

    pub fn match_result(&mut self, regex: &Regex, text: &Str, found: &Captures) -> Value {
        let values = captured(text, found);
        let groups = self.named_groups(regex, &values);
        let array = self.array(values);
        let start = found[0].map_or(0, |f| f.0);
        let (index, input, groups_key) = (self.known.index, self.known.input, self.known.groups);
        self.heap.define(array, index, start.into(), PLAIN);
        self.heap.define(array, input, text.clone().into(), PLAIN);
        self.heap.define(array, groups_key, groups, PLAIN);
        array.into()
    }

    fn regex_of(&self, value: &Value) -> Option<Rc<Regex>> {
        match self.kind_of(value) {
            Some(Kind::Regex(regex)) => Some(regex.clone()),
            _ => None,
        }
    }

    fn exec(&mut self, host: &mut H, this: &Value, regex: &Regex, text: &Str) -> Outcome<Option<Captures>> {
        let key = self.known.last_index;
        let is_moving = regex.flags.global || regex.flags.sticky;
        let from = match is_moving {
            true => {
                let last = self.get(host, this, key)?;
                self.to_integer(host, &last)?
            }
            false => 0.0,
        };
        let found = match from >= 0.0 && from <= text.len() as f64 {
            true => self.match_regex(regex, text, from as usize)?,
            false => None,
        };
        if is_moving {
            let next = found.as_ref().and_then(|f| f[0]).map_or(0, |f| f.1);
            self.set(host, this, key, next.into())?;
        }
        Ok(found)
    }
}

fn captured(text: &Str, found: &Captures) -> Vec<Value> {
    let units = text.units();
    let slice = |range: &Option<(usize, usize)>| range.map_or(Value::Undefined, |(a, b)| units.slice(a, b).into());
    found.iter().map(slice).collect()
}

fn all<H: Host>(vm: &mut Vm<H>, regex: &Regex, text: &Str) -> Outcome<Vec<Captures>> {
    let mut out = Vec::new();
    let mut from = 0;
    while from <= text.len()
        && let Some(found) = vm.match_regex(regex, text, from)?
    {
        let (start, end) = found[0].unwrap_or_default();
        from = if start == end { end + 1 } else { end };
        out.push(found);
        if !regex.flags.global {
            break;
        }
    }
    Ok(out)
}

fn expand(template: &Units, text: &Units, found: &Captures, names: &[(Rc<str>, u32)], out: &mut Vec<u16>) {
    let range = |out: &mut Vec<u16>, from: usize, to: usize| out.extend((from..to).filter_map(|i| text.at(i)));
    let (start, end) = found[0].unwrap_or_default();
    let digit = |at: usize| {
        template
            .at(at)
            .filter(|u| (48..58).contains(u))
            .map(|u| usize::from(u - 48))
    };
    let mut at = 0;
    while let Some(unit) = template.at(at) {
        at += 1;
        if unit != 36 {
            out.push(unit);
            continue;
        }
        match template.at(at).and_then(|u| char::from_u32(u32::from(u))) {
            Some('$') => {
                out.push(36);
                at += 1;
            }
            Some('&') => {
                range(out, start, end);
                at += 1;
            }
            Some('`') => {
                range(out, 0, start);
                at += 1;
            }
            Some('\'') => {
                range(out, end, text.len());
                at += 1;
            }
            Some('0'..='9') => {
                let one = digit(at).unwrap_or(0);
                let two = digit(at + 1)
                    .map(|d| one * 10 + d)
                    .filter(|n| (1..found.len()).contains(n));
                let (group, width) = two.map_or((one, 1), |n| (n, 2));
                if (1..found.len()).contains(&group) {
                    if let Some((a, b)) = found[group] {
                        range(out, a, b);
                    }
                    at += width;
                } else {
                    out.push(36);
                }
            }
            Some('<') if !names.is_empty() => {
                let close = (at..template.len()).find(|i| template.at(*i) == Some(62));
                let Some(close) = close else {
                    out.push(36);
                    continue;
                };
                let name = template.slice(at + 1, close).to_string();
                let group = names.iter().find(|n| *n.0 == *name).map(|n| n.1 as usize);
                if let Some((a, b)) = group.and_then(|g| found.get(g).copied().flatten()) {
                    range(out, a, b);
                }
                at = close + 1;
            }
            _ => out.push(36),
        }
    }
}

fn replace<H: Host>(vm: &mut Vm<H>, host: &mut H, call: &Call, every: bool) -> Outcome {
    let (pattern, with) = (vm.arg(call, 0), vm.arg(call, 1));
    let text = vm.to_text(host, &call.this)?;
    let units = text.units();
    let regex = vm.regex_of(&pattern);
    let found = match &regex {
        Some(regex) => {
            if regex.flags.global || regex.flags.sticky {
                let key = vm.known.last_index;
                vm.set(host, &pattern, key, 0.0.into())?;
            }
            all(vm, regex, &text)?
        }
        None => {
            let needle = vm.to_text(host, &pattern)?.units();
            let mut out = Vec::new();
            let mut from = 0;
            while let Some(at) = units.find(&needle, from) {
                out.push(vec![Some((at, at + needle.len()))]);
                from = at + needle.len().max(1);
                if !every || from > units.len() {
                    break;
                }
            }
            out
        }
    };
    if found.is_empty() {
        return Ok(text.into());
    }
    let is_function = vm.is_callable(&with);
    let template = if is_function {
        Units::Narrow(Rc::from([]))
    } else {
        vm.to_text(host, &with)?.units()
    };
    let is_simple = template.find(&Str::from("$").units(), 0).is_none();
    let mut out: Vec<u16> = Vec::with_capacity(text.len());
    let mut done = 0;
    let extend = |out: &mut Vec<u16>, from: usize, to: usize| match &units {
        Units::Narrow(bytes) => out.extend(bytes[from..to].iter().map(|b| u16::from(*b))),
        Units::Wide(units) => out.extend_from_slice(&units[from..to]),
    };
    for one in &found {
        let (start, end) = one[0].unwrap_or_default();
        extend(&mut out, done, start);
        done = end;
        if is_function {
            let mut arguments = captured(&text, one);
            let groups = regex
                .as_ref()
                .map_or(Value::Undefined, |r| vm.named_groups(r, &arguments));
            arguments.extend([start.into(), text.clone().into()]);
            if !groups.is_undefined() {
                arguments.push(groups);
            }
            let made = vm.call(host, &with, Value::Undefined, &arguments)?;
            out.extend(vm.to_text(host, &made)?.units().to_vec());
        } else if is_simple {
            out.extend(template.to_vec());
        } else {
            expand(
                &template,
                &units,
                one,
                regex.as_ref().map_or(&[], |r| &r.names),
                &mut out,
            );
        }
    }
    extend(&mut out, done, units.len());
    Ok(Str::from_units(&out).into())
}

fn to_regex<H: Host>(vm: &mut Vm<H>, host: &mut H, value: &Value, flags: &str) -> Outcome {
    if vm.regex_of(value).is_some() {
        return Ok(value.clone());
    }
    let body = if value.is_undefined() {
        "(?:)".into()
    } else {
        vm.to_text(host, value)?
    };
    vm.new_regex(&body, &flags.into())
}

fn match_text<H: Host>(vm: &mut Vm<H>, host: &mut H, call: Call) -> Outcome {
    let text = vm.to_text(host, &call.this)?;
    let pattern = vm.arg(&call, 0);
    let pattern = to_regex(vm, host, &pattern, "")?;
    let Some(regex) = vm.regex_of(&pattern) else {
        return Ok(Value::Null);
    };
    if !regex.flags.global {
        let found = vm.exec(host, &pattern, &regex, &text)?;
        return Ok(found.map_or(Value::Null, |f| vm.match_result(&regex, &text, &f)));
    }
    let found = all(vm, &regex, &text)?;
    if found.is_empty() {
        return Ok(Value::Null);
    }
    let units = text.units();
    let whole = found
        .iter()
        .filter_map(|f| f[0])
        .map(|(a, b)| units.slice(a, b).into())
        .collect();
    Ok(vm.array(whole).into())
}

fn split<H: Host>(vm: &mut Vm<H>, host: &mut H, call: Call) -> Outcome {
    let text = vm.to_text(host, &call.this)?;
    let (by, limit) = (vm.arg(&call, 0), vm.arg(&call, 1));
    let limit = if limit.is_undefined() {
        f64::from(u32::MAX)
    } else {
        vm.to_number(host, &limit)?
    };
    if by.is_undefined() {
        return Ok(vm.array(vec![text.into()]).into());
    }
    let Some(regex) = vm.regex_of(&by) else {
        let by = vm.to_text(host, &by)?;
        let plain = vm.get_named(host, &call.this, "\0split")?;
        return vm.call(host, &plain, Value::Undefined, &[text.into(), by.into(), limit.into()]);
    };
    let units = text.units();
    let mut out: Vec<Value> = Vec::new();
    let (mut from, mut at) = (0, 0);
    while at < units.len()
        && let Some(found) = vm.match_regex(&regex, &text, at)?
    {
        let (start, end) = found[0].unwrap_or_default();
        if start >= units.len() {
            break;
        }
        if end == from || start == end && start == from {
            at = at.max(start) + 1;
            continue;
        }
        out.push(units.slice(from, start).into());
        out.extend(captured(&text, &found).into_iter().skip(1));
        from = end;
        at = if start == end { end + 1 } else { end };
    }
    let is_empty_match = units.is_empty() && vm.match_regex(&regex, &text, 0)?.is_some();
    if !is_empty_match {
        out.push(units.slice(from, units.len()).into());
    }
    out.truncate(limit as usize);
    Ok(vm.array(out).into())
}

pub fn install<H: Host>(vm: &mut Vm<H>) {
    let proto = vm.plain_proto();
    vm.protos.regex = Some(proto);
    fn this<H: Host>(vm: &mut Vm<H>, call: &Call) -> Outcome<Rc<Regex>> {
        match vm.regex_of(&call.this) {
            Some(regex) => Ok(regex),
            None => vm.type_error("Receiver is not a RegExp"),
        }
    }
    let methods: &Methods<H> = &[
        ("exec", 1, |vm, host, call| {
            let regex = this(vm, &call)?;
            let text = vm.text_arg(host, &call, 0)?;
            let found = vm.exec(host, &call.this, &regex, &text)?;
            Ok(found.map_or(Value::Null, |f| vm.match_result(&regex, &text, &f)))
        }),
        ("test", 1, |vm, host, call| {
            let regex = this(vm, &call)?;
            let text = vm.text_arg(host, &call, 0)?;
            let exec = vm.get_named(host, &call.this, "exec")?;
            if exec.object() != vm.protos.regex_exec && vm.is_callable(&exec) {
                let found = vm.call(host, &exec, call.this.clone(), &[text.into()])?;
                return Ok((!matches!(found, Value::Null)).into());
            }
            Ok(vm.exec(host, &call.this, &regex, &text)?.is_some().into())
        }),
        ("toString", 0, |vm, _, call| {
            let regex = this(vm, &call)?;
            Ok(format!("/{}/{}", regex.source, regex.flag_text).into())
        }),
        ("compile", 0, |_, _, call| Ok(call.this)),
    ];
    vm.methods(proto, methods);
    let exec = vm.heap.named("exec");
    vm.protos.regex_exec = vm.get_own(proto, exec).and_then(|(value, _)| value.object());
    macro_rules! flags {
        ($($name:literal => $field:ident),*) => {
            $(vm.getter(proto, $name, |vm, _, call| Ok(this(vm, &call)?.flags.$field.into()), None);)*
        };
    }
    flags!("global" => global, "ignoreCase" => ignore_case, "multiline" => multiline, "dotAll" => dot_all,
        "unicode" => unicode, "sticky" => sticky, "hasIndices" => indices);
    vm.getter(
        proto,
        "source",
        |vm, _, call| Ok(this(vm, &call)?.source.clone().into()),
        None,
    );
    vm.getter(
        proto,
        "flags",
        |vm, _, call| Ok(this(vm, &call)?.flag_text.clone().into()),
        None,
    );
    let class = vm.class(
        "RegExp",
        2,
        |vm, host, call| {
            let (body, flags) = (vm.arg(&call, 0), vm.arg(&call, 1));
            let known = vm.regex_of(&body);
            let source = match &known {
                Some(regex) => regex.source.clone(),
                None if body.is_undefined() => "(?:)".into(),
                None => vm.to_text(host, &body)?,
            };
            let flags = match (&flags, &known) {
                (Value::Undefined, Some(regex)) => regex.flag_text.clone(),
                (Value::Undefined, None) => "".into(),
                _ => vm.to_text(host, &flags)?,
            };
            vm.new_regex(&source, &flags)
        },
        proto,
    );
    macro_rules! last_groups {
        ($($index:literal $name:literal),*) => {
            $(vm.getter(class, $name, |vm, _, _| Ok(vm.last_group($index)), None);)*
        };
    }
    last_groups!(1 "$1", 2 "$2", 3 "$3", 4 "$4", 5 "$5", 6 "$6", 7 "$7", 8 "$8", 9 "$9");
    let Some(string) = vm.protos.string else {
        return;
    };
    let methods: &Methods<H> = &[
        ("replace", 2, |vm, host, call| replace(vm, host, &call, false)),
        ("replaceAll", 2, |vm, host, call| replace(vm, host, &call, true)),
        ("match", 1, match_text),
        ("matchAll", 1, |vm, host, call| {
            let text = vm.to_text(host, &call.this)?;
            let pattern = vm.arg(&call, 0);
            if vm.regex_of(&pattern).is_some_and(|regex| !regex.flags.global) {
                return vm.type_error("matchAll needs a global regular expression");
            }
            let pattern = to_regex(vm, host, &pattern, "g")?;
            let Some(regex) = vm.regex_of(&pattern) else {
                return Ok(Value::Undefined);
            };
            Ok(vm
                .heap
                .alloc(vm.protos.walker, Kind::MatchWalk(Box::new((regex, text, 0, false))))
                .into())
        }),
        ("search", 1, |vm, host, call| {
            let text = vm.to_text(host, &call.this)?;
            let pattern = vm.arg(&call, 0);
            let pattern = to_regex(vm, host, &pattern, "")?;
            let Some(regex) = vm.regex_of(&pattern) else {
                return Ok((-1.0).into());
            };
            let found = vm.match_regex(&regex, &text, 0)?.and_then(|f| f[0]);
            Ok(found.map_or((-1.0).into(), |f| f.0.into()))
        }),
        ("split", 2, split),
    ];
    vm.methods(string, methods);
}
