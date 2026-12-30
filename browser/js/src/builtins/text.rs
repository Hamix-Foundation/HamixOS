use super::{Methods, relative};
use crate::big::Big;
use crate::heap::{HIDDEN, Key, Kind};
use crate::number;
use crate::value::{Str, Units, Value};
use crate::vm::{Call, Fault, Host, MAX_TEXT, Native, Outcome, Vm};

const COMPONENT: &str = "-_.!~*'()";
const WHOLE: &str = "-_.!~*'();/?:@&=+$,#";

pub fn install<H: Host>(vm: &mut Vm<H>) {
    install_string(vm);
    install_number(vm);
    install_symbol(vm);
    install_big(vm);
    let proto = vm.plain_proto();
    vm.protos.boolean = Some(proto);
    let methods: &Methods<H> = &[
        ("toString", 0, |vm, host, call| {
            let value = unboxed(vm, &call);
            Ok(vm.to_text(host, &value)?.into())
        }),
        ("valueOf", 0, |vm, _, call| Ok(unboxed(vm, &call))),
    ];
    vm.methods(proto, methods);
    vm.class(
        "Boolean",
        1,
        |vm, _, call| Ok(boxed(vm, &call, vm.arg(&call, 0).truthy().into())),
        proto,
    );
    for (name, native) in [
        (
            "encodeURIComponent",
            (|vm, host, call| encode(vm, host, &call, COMPONENT)) as Native<H>,
        ),
        ("encodeURI", |vm, host, call| encode(vm, host, &call, WHOLE)),
        ("decodeURIComponent", |vm, host, call| decode(vm, host, &call, "")),
        ("decodeURI", |vm, host, call| decode(vm, host, &call, ";/?:@&=+$,#")),
        ("escape", escape),
        ("unescape", unescape),
    ] {
        let function = vm.native(name, 1, native);
        vm.set_global(name, function.into());
    }
}

fn unboxed<H: Host>(vm: &Vm<H>, call: &Call) -> Value {
    match vm.kind_of(&call.this) {
        Some(Kind::Boxed(value)) => value.clone(),
        _ => call.this.clone(),
    }
}

fn this_number<H: Host>(vm: &mut Vm<H>, call: &Call) -> Outcome<f64> {
    match unboxed(vm, call) {
        Value::Number(value) => Ok(value),
        _ => vm.type_error("this is not a number"),
    }
}

fn boxed<H: Host>(vm: &mut Vm<H>, call: &Call, value: Value) -> Value {
    if call.new_target.is_none() {
        return value;
    }
    vm.to_object(&value).map_or(value, Value::Object)
}

fn this_text<H: Host>(vm: &mut Vm<H>, host: &mut H, call: &Call) -> Outcome<Str> {
    if call.this.is_nullish() {
        return vm.type_error("String.prototype method called on null or undefined");
    }
    vm.to_text(host, &call.this)
}

const fn is_space(unit: u16) -> bool {
    matches!(unit, 9..=13 | 32 | 0xa0 | 0x1680 | 0x2000..=0x200a | 0x2028 | 0x2029 | 0x202f | 0x205f | 0x3000 | 0xfeff)
}

fn trim(text: &Str, start: bool, end: bool) -> Value {
    let units = text.units();
    let (mut from, mut to) = (0, units.len());
    while start && from < to && units.at(from).is_some_and(is_space) {
        from += 1;
    }
    while end && to > from && units.at(to - 1).is_some_and(is_space) {
        to -= 1;
    }
    text.slice(from, to).into()
}

fn pad<H: Host>(vm: &mut Vm<H>, host: &mut H, call: &Call, at_start: bool) -> Outcome {
    let text = this_text(vm, host, call)?;
    let length = vm.integer_arg(host, call, 0)?.clamp(0.0, MAX_TEXT as f64) as usize;
    let filler = match vm.arg(call, 1) {
        Value::Undefined => " ".into(),
        value => vm.to_text(host, &value)?,
    };
    if length <= text.len() || filler.is_empty() {
        return Ok(text.into());
    }
    let missing = length - text.len();
    let filler = filler.units().to_vec();
    let padding: Vec<u16> = filler.iter().copied().cycle().take(missing).collect();
    let padding = Str::from_units(&padding);
    if at_start {
        vm.join(&padding, &text)
    } else {
        vm.join(&text, &padding)
    }
}

fn code_at(text: &Str, at: usize) -> Option<u32> {
    let high = text.at(at)?;
    if (0xd800..0xdc00).contains(&high)
        && let Some(low) = text.at(at + 1).filter(|l| (0xdc00..0xe000).contains(l))
    {
        return Some(0x10000 + ((u32::from(high) - 0xd800) << 10) + (u32::from(low) - 0xdc00));
    }
    Some(u32::from(high))
}

fn find<H: Host>(vm: &mut Vm<H>, host: &mut H, call: &Call) -> Outcome<(Units, Units, f64)> {
    let text = this_text(vm, host, call)?.units();
    let pattern = vm.arg(call, 0);
    if pattern.object().is_some() {
        let global = Value::Object(vm.global);
        let symbol = vm.get_named(host, &global, "Symbol")?;
        let key = vm.get_named(host, &symbol, "match")?;
        let marked = match key {
            Value::Symbol(id) => vm.get(host, &pattern, Key::Symbol(id))?,
            _ => Value::Undefined,
        };
        let is_pattern = match marked.is_undefined() {
            true => matches!(vm.kind_of(&pattern), Some(Kind::Regex(_))),
            false => marked.truthy(),
        };
        if is_pattern {
            return vm.type_error("The first argument must not be a regular expression");
        }
    }
    let needle = vm.text_arg(host, call, 0)?.units();
    Ok((text, needle, vm.integer_arg(host, call, 1)?))
}

fn matches_at(text: &Units, needle: &Units, at: usize) -> bool {
    at + needle.len() <= text.len() && (0..needle.len()).all(|i| text.at(at + i) == needle.at(i))
}

fn cased<H: Host>(vm: &mut Vm<H>, host: &mut H, call: &Call, upper: bool) -> Outcome {
    let text = this_text(vm, host, call)?;
    if let Units::Narrow(bytes) = text.units()
        && bytes.is_ascii()
    {
        let is_same = !bytes.iter().any(if upper {
            u8::is_ascii_lowercase
        } else {
            u8::is_ascii_uppercase
        });
        if is_same {
            return Ok(text.into());
        }
        let mapped = if upper {
            bytes.to_ascii_uppercase()
        } else {
            bytes.to_ascii_lowercase()
        };
        return Ok(Str::narrow(mapped.into()).into());
    }
    let text = text.to_string();
    Ok(if upper {
        text.to_uppercase()
    } else {
        text.to_lowercase()
    }
    .into())
}

fn install_string<H: Host>(vm: &mut Vm<H>) {
    let proto = vm.heap.alloc(vm.protos.object, Kind::Boxed("".into()));
    vm.protos.string = Some(proto);
    let methods: &Methods<H> = &[
        ("toString", 0, |vm, _, call| Ok(unboxed(vm, &call))),
        ("valueOf", 0, |vm, _, call| Ok(unboxed(vm, &call))),
        ("charAt", 1, |vm, host, call| {
            let text = this_text(vm, host, &call)?;
            let at = vm.integer_arg(host, &call, 0)?;
            let is_inside = at >= 0.0 && at < text.len() as f64;
            Ok(if is_inside {
                text.slice(at as usize, at as usize + 1).into()
            } else {
                "".into()
            })
        }),
        ("charCodeAt", 1, |vm, host, call| {
            let text = this_text(vm, host, &call)?;
            let at = vm.integer_arg(host, &call, 0)?;
            let unit = if at >= 0.0 { text.at(at as usize) } else { None };
            Ok(unit.map_or(f64::NAN, f64::from).into())
        }),
        ("codePointAt", 1, |vm, host, call| {
            let text = this_text(vm, host, &call)?;
            let at = vm.integer_arg(host, &call, 0)?;
            let code = if at >= 0.0 { code_at(&text, at as usize) } else { None };
            Ok(code.map_or(Value::Undefined, |c| f64::from(c).into()))
        }),
        ("at", 1, |vm, host, call| {
            let text = this_text(vm, host, &call)?;
            let at = vm.integer_arg(host, &call, 0)?;
            let at = if at < 0.0 { at + text.len() as f64 } else { at };
            let is_inside = at >= 0.0 && at < text.len() as f64;
            Ok(if is_inside {
                text.slice(at as usize, at as usize + 1).into()
            } else {
                Value::Undefined
            })
        }),
        ("indexOf", 1, |vm, host, call| {
            let (text, needle, from) = find(vm, host, &call)?;
            let found = text.find(&needle, from.clamp(0.0, text.len() as f64) as usize);
            Ok(found.map_or((-1.0).into(), Value::from))
        }),
        ("lastIndexOf", 1, |vm, host, call| {
            let (text, needle, _) = find(vm, host, &call)?;
            let from = vm.number_arg(host, &call, 1)?;
            let from = if from.is_nan() {
                usize::MAX
            } else {
                from.max(0.0) as usize
            };
            Ok(text.rfind(&needle, from).map_or((-1.0).into(), Value::from))
        }),
        ("includes", 1, |vm, host, call| {
            let (text, needle, from) = find(vm, host, &call)?;
            Ok(text
                .find(&needle, from.clamp(0.0, text.len() as f64) as usize)
                .is_some()
                .into())
        }),
        ("startsWith", 1, |vm, host, call| {
            let (text, needle, from) = find(vm, host, &call)?;
            Ok(matches_at(&text, &needle, from.clamp(0.0, text.len() as f64) as usize).into())
        }),
        ("endsWith", 1, |vm, host, call| {
            let (text, needle, _) = find(vm, host, &call)?;
            let end = vm.end_arg(host, &call, 1, text.len())?;
            Ok(end
                .checked_sub(needle.len())
                .is_some_and(|at| matches_at(&text, &needle, at))
                .into())
        }),
        ("slice", 2, |vm, host, call| {
            let text = this_text(vm, host, &call)?;
            let from = relative(vm.integer_arg(host, &call, 0)?, text.len());
            let to = vm.end_arg(host, &call, 1, text.len())?;
            Ok(text.slice(from, to.max(from)).into())
        }),
        ("substring", 2, |vm, host, call| {
            let text = this_text(vm, host, &call)?;
            let length = text.len() as f64;
            let from = vm.integer_arg(host, &call, 0)?.clamp(0.0, length) as usize;
            let to = match vm.arg(&call, 1) {
                Value::Undefined => text.len(),
                value => vm.to_integer(host, &value)?.clamp(0.0, length) as usize,
            };
            Ok(text.slice(from.min(to), from.max(to)).into())
        }),
        ("substr", 2, |vm, host, call| {
            let text = this_text(vm, host, &call)?;
            let from = relative(vm.integer_arg(host, &call, 0)?, text.len());
            let left = (text.len() - from) as f64;
            let count = match vm.arg(&call, 1) {
                Value::Undefined => left,
                value => vm.to_integer(host, &value)?.clamp(0.0, left),
            };
            Ok(text.slice(from, from + count as usize).into())
        }),
        ("toLowerCase", 0, |vm, host, call| cased(vm, host, &call, false)),
        ("toUpperCase", 0, |vm, host, call| cased(vm, host, &call, true)),
        ("toLocaleLowerCase", 0, |vm, host, call| cased(vm, host, &call, false)),
        ("toLocaleUpperCase", 0, |vm, host, call| cased(vm, host, &call, true)),
        ("trim", 0, |vm, host, call| {
            Ok(trim(&this_text(vm, host, &call)?, true, true))
        }),
        ("trimStart", 0, |vm, host, call| {
            Ok(trim(&this_text(vm, host, &call)?, true, false))
        }),
        ("trimEnd", 0, |vm, host, call| {
            Ok(trim(&this_text(vm, host, &call)?, false, true))
        }),
        ("padStart", 2, |vm, host, call| pad(vm, host, &call, true)),
        ("padEnd", 2, |vm, host, call| pad(vm, host, &call, false)),
        ("repeat", 1, |vm, host, call| {
            let text = this_text(vm, host, &call)?;
            let count = vm.integer_arg(host, &call, 0)?;
            if count < 0.0 || count * text.len() as f64 > MAX_TEXT as f64 {
                return vm.range_error("Invalid count value");
            }
            if text.is_empty() {
                return Ok(text.into());
            }
            Ok(match text.units() {
                Units::Narrow(bytes) => Str::narrow(bytes.repeat(count as usize).into()),
                Units::Wide(units) => Str::from_units(&units.repeat(count as usize)),
            }
            .into())
        }),
        ("concat", 1, |vm, host, call| {
            let mut whole = this_text(vm, host, &call)?;
            for i in 0..call.count {
                let part = vm.text_arg(host, &call, i)?;
                if let Value::String(joined) = vm.join(&whole, &part)? {
                    whole = joined;
                }
            }
            Ok(whole.into())
        }),
        ("normalize", 0, |vm, host, call| Ok(this_text(vm, host, &call)?.into())),
        ("localeCompare", 1, |vm, host, call| {
            let (a, b) = (
                this_text(vm, host, &call)?.to_string(),
                vm.text_arg(host, &call, 0)?.to_string(),
            );
            let order = collation_order(&a, &b);
            Ok(f64::from(order as i8).into())
        }),
        ("\0split", 2, |vm, host, call| {
            let (text, by) = (vm.text_arg(host, &call, 0)?, vm.text_arg(host, &call, 1)?);
            let limit = vm.number_arg(host, &call, 2)? as usize;
            let (text, by) = (text.units(), by.units());
            let mut out: Vec<Value> = Vec::new();
            if by.is_empty() {
                out.extend((0..text.len().min(limit)).map(|i| text.slice(i, i + 1).into()));
                return Ok(vm.array(out).into());
            }
            let mut from = 0;
            while out.len() < limit {
                let Some(at) = text.find(&by, from) else {
                    out.push(text.slice(from, text.len()).into());
                    break;
                };
                out.push(text.slice(from, at).into());
                from = at + by.len();
            }
            Ok(vm.array(out).into())
        }),
    ];
    vm.methods(proto, methods);
    vm.symbol_method(proto, vm.symbols.iterator, "[Symbol.iterator]", |vm, host, call| {
        let text = this_text(vm, host, &call)?;
        Ok(vm.heap.alloc(vm.protos.walker, Kind::TextWalk(text, 0)).into())
    });
    let class = vm.class(
        "String",
        1,
        |vm, host, call| {
            let value = match vm.arg(&call, 0) {
                _ if call.count == 0 => "".into(),
                Value::Symbol(id) if call.new_target.is_none() => {
                    format!("Symbol({})", vm.heap.symbols[id as usize]).into()
                }
                value => vm.to_text(host, &value)?,
            };
            Ok(boxed(vm, &call, value.into()))
        },
        proto,
    );
    let methods: &Methods<H> = &[
        ("fromCharCode", 1, |vm, host, call| {
            let mut units = Vec::new();
            for i in 0..call.count {
                units.push(number::to_int32(vm.number_arg(host, &call, i)?) as u16);
            }
            Ok(Str::from_units(&units).into())
        }),
        ("fromCodePoint", 1, |vm, host, call| {
            let mut units = Vec::new();
            for i in 0..call.count {
                let code = vm.number_arg(host, &call, i)?;
                if !(0.0..=1_114_111.0).contains(&code) || code.fract() != 0.0 {
                    return vm.range_error("Invalid code point");
                }
                match char::from_u32(code as u32) {
                    Some(c) => units.extend_from_slice(c.encode_utf16(&mut [0; 2])),
                    None => units.push(code as u16),
                }
            }
            Ok(Str::from_units(&units).into())
        }),
    ];
    vm.methods(class, methods);
}

fn digits<H: Host>(vm: &mut Vm<H>, host: &mut H, call: &Call, least: f64) -> Outcome<usize> {
    let count = vm.integer_arg(host, call, 0)?;
    if !(least..=100.0).contains(&count) {
        return vm.range_error("The number of digits is out of range");
    }
    Ok(count as usize)
}

fn install_number<H: Host>(vm: &mut Vm<H>) {
    let proto = vm.plain_proto();
    vm.protos.number = Some(proto);
    let methods: &Methods<H> = &[
        ("toString", 1, |vm, host, call| {
            let this = unboxed(vm, &call);
            let value = vm.to_number(host, &this)?;
            let radix = match vm.arg(&call, 0) {
                Value::Undefined => 10.0,
                radix => vm.to_integer(host, &radix)?,
            };
            if !(2.0..=36.0).contains(&radix) {
                return vm.range_error("toString() radix must be between 2 and 36");
            }
            Ok(number::to_radix(value, radix as u32).into())
        }),
        ("valueOf", 0, |vm, _, call| Ok(unboxed(vm, &call))),
        ("toFixed", 1, |vm, host, call| {
            let value = this_number(vm, &call)?;
            Ok(number::to_fixed(value, digits(vm, host, &call, 0.0)?).into())
        }),
        ("toPrecision", 1, |vm, host, call| {
            let value = this_number(vm, &call)?;
            if vm.arg(&call, 0).is_undefined() {
                return Ok(number::to_text(value).into());
            }
            Ok(number::to_precision(value, digits(vm, host, &call, 1.0)?).into())
        }),
        ("toExponential", 1, |vm, host, call| {
            let value = this_number(vm, &call)?;
            if !value.is_finite() {
                return Ok(number::to_text(value).into());
            }
            let count = if vm.arg(&call, 0).is_undefined() {
                None
            } else {
                Some(digits(vm, host, &call, 0.0)?)
            };
            Ok(number::to_exponential(value, count).into())
        }),
    ];
    vm.methods(proto, methods);
    let class = vm.class(
        "Number",
        1,
        |vm, host, call| {
            let value = if call.count == 0 {
                0.0
            } else {
                let given = vm.arg(&call, 0);
                match vm.to_primitive(host, &given, "number")? {
                    Value::Big(big) => big.to_number(),
                    other => vm.to_number(host, &other)?,
                }
            };
            Ok(boxed(vm, &call, value.into()))
        },
        proto,
    );
    for (name, value) in [
        ("MAX_SAFE_INTEGER", 9_007_199_254_740_991.0),
        ("MIN_SAFE_INTEGER", -9_007_199_254_740_991.0),
        ("MAX_VALUE", f64::MAX),
        ("MIN_VALUE", 5e-324),
        ("EPSILON", f64::EPSILON),
        ("POSITIVE_INFINITY", f64::INFINITY),
        ("NEGATIVE_INFINITY", f64::NEG_INFINITY),
        ("NaN", f64::NAN),
    ] {
        let key = vm.heap.named(name);
        vm.heap.define(class, key, value.into(), 0);
    }
    let methods: &Methods<H> = &[
        ("isInteger", 1, |vm, _, call| {
            let value = vm.arg(&call, 0);
            Ok(matches!(value, Value::Number(n) if n.is_finite() && n.fract() == 0.0).into())
        }),
        ("isSafeInteger", 1, |vm, _, call| {
            let value = vm.arg(&call, 0);
            Ok(matches!(value, Value::Number(n) if n.fract() == 0.0 && n.abs() <= 9_007_199_254_740_991.0).into())
        }),
        ("isFinite", 1, |vm, _, call| {
            let value = vm.arg(&call, 0);
            Ok(matches!(value, Value::Number(n) if n.is_finite()).into())
        }),
        ("isNaN", 1, |vm, _, call| {
            Ok(matches!(vm.arg(&call, 0), Value::Number(n) if n.is_nan()).into())
        }),
    ];
    vm.methods(class, methods);
    for (name, native) in [
        (
            "isNaN",
            (|vm, host, call| Ok(vm.number_arg(host, &call, 0)?.is_nan().into())) as Native<H>,
        ),
        ("isFinite", |vm, host, call| {
            Ok(vm.number_arg(host, &call, 0)?.is_finite().into())
        }),
        ("parseFloat", |vm, host, call| {
            Ok(number::parse_float(&vm.text_arg(host, &call, 0)?.to_string()).into())
        }),
        ("parseInt", |vm, host, call| {
            let text = vm.text_arg(host, &call, 0)?.to_string();
            let radix = number::to_int32(vm.number_arg(host, &call, 1)?);
            Ok(number::parse_int(&text, radix).into())
        }),
    ] {
        let function = vm.native(name, 1, native);
        vm.set_global(name, function.into());
        if name.starts_with("parse") {
            let key = vm.heap.named(name);
            vm.heap.define(class, key, function.into(), HIDDEN);
        }
    }
}

fn install_symbol<H: Host>(vm: &mut Vm<H>) {
    let proto = vm.plain_proto();
    vm.protos.symbol = Some(proto);
    let methods: &Methods<H> = &[
        ("toString", 0, |vm, _, call| match unboxed(vm, &call) {
            Value::Symbol(id) => Ok(format!("Symbol({})", vm.heap.symbols[id as usize]).into()),
            _ => vm.type_error("not a symbol"),
        }),
        ("valueOf", 0, |vm, _, call| Ok(unboxed(vm, &call))),
    ];
    vm.methods(proto, methods);
    vm.getter(
        proto,
        "description",
        |vm, _, call| match unboxed(vm, &call) {
            Value::Symbol(id) if vm.heap.bare_symbols.contains(&id) => Ok(Value::Undefined),
            Value::Symbol(id) => Ok(vm.heap.symbols[id as usize].clone().into()),
            _ => Ok(Value::Undefined),
        },
        None,
    );
    let class = vm.class(
        "Symbol",
        0,
        |vm, host, call| {
            if call.new_target.is_some() {
                return vm.type_error("Symbol is not a constructor");
            }
            if vm.arg(&call, 0).is_undefined() {
                let id = vm.heap.symbol("");
                vm.heap.bare_symbols.insert(id);
                return Ok(Value::Symbol(id));
            }
            let text = vm.text_arg(host, &call, 0)?;
            Ok(Value::Symbol(vm.heap.symbol(&text.to_string())))
        },
        proto,
    );
    let known = vm.symbols;
    for (name, id) in [
        ("iterator", known.iterator),
        ("asyncIterator", known.async_iterator),
        ("hasInstance", known.has_instance),
        ("toPrimitive", known.to_primitive),
        ("toStringTag", known.to_string_tag),
        ("species", known.species),
        ("isConcatSpreadable", known.is_concat_spreadable),
        ("unscopables", known.unscopables),
    ] {
        let key = vm.heap.named(name);
        vm.heap.define(class, key, Value::Symbol(id), 0);
    }
    let methods: &Methods<H> = &[
        ("for", 1, |vm, host, call| {
            let text = vm.text_arg(host, &call, 0)?;
            let name = vm.heap.name(&text);
            if let Some(id) = vm.registry.get(&name) {
                return Ok(Value::Symbol(*id));
            }
            let id = vm.heap.symbol(&text.to_string());
            vm.registry.insert(name, id);
            Ok(Value::Symbol(id))
        }),
        ("keyFor", 1, |vm, _, call| {
            let Value::Symbol(wanted) = vm.arg(&call, 0) else {
                return vm.type_error("not a symbol");
            };
            let name = vm.registry.iter().find(|(_, id)| **id == wanted).map(|(name, _)| *name);
            Ok(name.map_or(Value::Undefined, |name| vm.heap.text_of(Key::Name(name)).into()))
        }),
    ];
    vm.methods(class, methods);
}

fn encode<H: Host>(vm: &mut Vm<H>, host: &mut H, call: &Call, kept: &str) -> Outcome {
    let text = vm.text_arg(host, call, 0)?.to_string();
    let mut out = String::with_capacity(text.len());
    for byte in text.bytes() {
        let c = char::from(byte);
        if c.is_ascii_alphanumeric() || kept.contains(c) {
            out.push(c);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    Ok(out.into())
}

fn decode<H: Host>(vm: &mut Vm<H>, host: &mut H, call: &Call, kept: &str) -> Outcome {
    let text = vm.text_arg(host, call, 0)?.to_string();
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        if bytes[at] != b'%' {
            out.push(bytes[at]);
            at += 1;
            continue;
        }
        let digits = text.get(at + 1..at + 3).and_then(|d| u8::from_str_radix(d, 16).ok());
        let Some(byte) = digits else {
            return Err(vm.fault(Fault::Type, "URI malformed"));
        };
        if kept.contains(char::from(byte)) {
            out.extend_from_slice(&bytes[at..at + 3]);
        } else {
            out.push(byte);
        }
        at += 3;
    }
    match String::from_utf8(out) {
        Ok(text) => Ok(text.into()),
        Err(_) => Err(vm.fault(Fault::Type, "URI malformed")),
    }
}

fn escape<H: Host>(vm: &mut Vm<H>, host: &mut H, call: Call) -> Outcome {
    let mut out = String::new();
    for unit in vm.text_arg(host, &call, 0)?.units().to_vec() {
        match u8::try_from(unit) {
            Ok(byte) if byte.is_ascii_alphanumeric() || b"@*_+-./".contains(&byte) => out.push(char::from(byte)),
            Ok(byte) => out.push_str(&format!("%{byte:02X}")),
            Err(_) => out.push_str(&format!("%u{unit:04X}")),
        }
    }
    Ok(out.into())
}

fn unescape<H: Host>(vm: &mut Vm<H>, host: &mut H, call: Call) -> Outcome {
    let units = vm.text_arg(host, &call, 0)?.units().to_vec();
    let mut out = Vec::new();
    let mut at = 0;
    let hex = |from: usize, count: usize| {
        let digits = units.get(from..from + count)?;
        digits.iter().try_fold(0u16, |v, u| {
            Some(v << 4 | char::from_u32(u32::from(*u))?.to_digit(16)? as u16)
        })
    };
    while at < units.len() {
        let is_escape = units[at] == 37;
        let long = if is_escape && units.get(at + 1) == Some(&117) {
            hex(at + 2, 4)
        } else {
            None
        };
        let short = if is_escape { hex(at + 1, 2) } else { None };
        let (unit, width) = match (long, short) {
            (Some(unit), _) => (unit, 6),
            (_, Some(unit)) => (unit, 3),
            _ => (units[at], 1),
        };
        out.push(unit);
        at += width;
    }
    Ok(Str::from_units(&out).into())
}

fn install_big<H: Host>(vm: &mut Vm<H>) {
    let proto = vm.object();
    vm.protos.big = Some(proto);
    let methods: &Methods<H> = &[
        ("toString", 0, |vm, host, call| {
            let Value::Big(big) = unboxed(vm, &call) else {
                return vm.type_error("not a BigInt");
            };
            let radix = match vm.arg(&call, 0).is_undefined() {
                true => 10.0,
                false => vm.integer_arg(host, &call, 0)?,
            };
            if !(2.0..=36.0).contains(&radix) {
                return vm.range_error("toString() radix must be between 2 and 36");
            }
            Ok(big.to_text(radix as u32).into())
        }),
        ("toLocaleString", 0, |vm, _, call| {
            let Value::Big(big) = unboxed(vm, &call) else {
                return vm.type_error("not a BigInt");
            };
            let digits = big.to_text(10);
            let mut out = String::new();
            for (i, c) in digits.chars().enumerate() {
                let left = digits.len() - i;
                if left % 3 == 0 && i > 0 && !out.ends_with('-') {
                    out.push(',');
                }
                out.push(c);
            }
            Ok(out.into())
        }),
        ("valueOf", 0, |vm, _, call| Ok(unboxed(vm, &call))),
    ];
    vm.methods(proto, methods);
    let class = vm.class(
        "BigInt",
        1,
        |vm, host, call| {
            if call.new_target.is_some() {
                return vm.type_error("BigInt is not a constructor");
            }
            let given = vm.arg(&call, 0);
            match vm.to_primitive(host, &given, "number")? {
                Value::Number(n) => match Big::from_number(n) {
                    Some(big) => Ok(big.into()),
                    None => vm.range_error("The number is not an integer"),
                },
                other => Ok(Value::Big(vm.to_big(host, &other)?)),
            }
        },
        proto,
    );
    let tag = Key::Symbol(vm.symbols.to_string_tag);
    vm.heap.define(proto, tag, "BigInt".into(), crate::heap::CONFIGURABLE);
    let methods: &Methods<H> = &[
        ("asIntN", 2, |vm, host, call| wrap_big(vm, host, &call, true)),
        ("asUintN", 2, |vm, host, call| wrap_big(vm, host, &call, false)),
    ];
    vm.methods(class, methods);
}

fn wrap_big<H: Host>(vm: &mut Vm<H>, host: &mut H, call: &Call, is_signed: bool) -> Outcome {
    let bits = vm.integer_arg(host, call, 0)?.max(0.0) as usize;
    let given = vm.arg(call, 1);
    let big = vm.to_big(host, &given)?;
    match big.wrap(bits, is_signed) {
        Some(big) => Ok(big.into()),
        None => vm.range_error("Maximum BigInt size exceeded"),
    }
}

const CYRILLIC_ORDER: &str = "абвгґдђѓеёєжзѕиіїйјклљмнњопрстћќуўфхцчџшщъыьэюя";

fn collation_order(a: &str, b: &str) -> std::cmp::Ordering {
    let rank = |c: char| {
        CYRILLIC_ORDER
            .chars()
            .position(|known| known == c)
            .map_or(u32::from(c), |at| u32::from('а') + at as u32)
    };
    let key = |text: &str| text.to_lowercase().chars().map(rank).collect::<Vec<_>>();
    key(a).cmp(&key(b)).then_with(|| b.cmp(a))
}
