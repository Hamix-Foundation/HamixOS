use std::cmp::Ordering;

use super::{Methods, relative, typed};
use crate::heap::{HIDDEN, Key, Kind, MAX_ARRAY, Walk};
use crate::value::{Obj, Str, Value};
use crate::vm::{Call, Host, Outcome, Vm};

fn own_array<H: Host>(vm: &Vm<H>, call: &Call) -> Option<Obj> {
    let array = call.this.object()?;
    let object = vm.heap.get(array);
    (matches!(object.kind, Kind::Array) && !object.frozen).then_some(array)
}

fn length_of<H: Host>(vm: &mut Vm<H>, host: &mut H, this: &Value) -> Outcome<f64> {
    let key = vm.known.length;
    let length = vm.get(host, this, key)?;
    Ok(vm.to_integer(host, &length)?.max(0.0))
}

fn write_back<H: Host>(vm: &mut Vm<H>, host: &mut H, this: &Value, list: Vec<Value>, old: f64) -> Outcome<()> {
    if let Some(array) = this.object().filter(|o| matches!(vm.heap.get(*o).kind, Kind::Array)) {
        if vm.heap.get(array).frozen {
            return vm.type_error("Cannot change a frozen array");
        }
        vm.heap.get_mut(array).elements = list;
        return Ok(());
    }
    let length = list.len();
    let present = |(_, value): &(usize, Value)| !matches!(value, Value::Hole);
    for (i, value) in list.into_iter().enumerate().filter(present) {
        vm.set(host, this, Key::Index(i as u32), value)?;
    }
    if let Value::Object(target) = this {
        for i in length..old as usize {
            vm.delete(host, *target, Key::Index(i as u32))?;
        }
    }
    let key = vm.known.length;
    vm.set(host, this, key, length.into())
}

fn push<H: Host>(vm: &mut Vm<H>, host: &mut H, call: Call) -> Outcome {
    let added = vm.args(&call, 0);
    if let Some(array) = own_array(vm, &call) {
        if vm.heap.get(array).reach > 0 {
            for value in added {
                let end = vm.heap.length(array) as u32;
                vm.set(host, &call.this, Key::Index(end), value)?;
            }
            return Ok(vm.heap.length(array).into());
        }
        let elements = &mut vm.heap.get_mut(array).elements;
        if elements.len() + added.len() > MAX_ARRAY {
            return vm.range_error("Invalid array length");
        }
        elements.extend(added);
        let length = elements.len();
        if length.is_multiple_of(64) {
            vm.heap.live += 8;
        }
        return Ok(length.into());
    }
    let mut list = vm.list(host, &call.this)?;
    let old = list.len() as f64;
    list.extend(added);
    let length = list.len();
    write_back(vm, host, &call.this, list, old)?;
    Ok(length.into())
}

fn pop<H: Host>(vm: &mut Vm<H>, host: &mut H, call: Call) -> Outcome {
    if let Some(array) = own_array(vm, &call) {
        let value = vm.heap.get_mut(array).elements.pop().unwrap_or_default();
        return Ok(if matches!(value, Value::Hole) {
            Value::Undefined
        } else {
            value
        });
    }
    let mut list = vm.list(host, &call.this)?;
    let old = list.len() as f64;
    let value = list.pop().unwrap_or_default();
    write_back(vm, host, &call.this, list, old)?;
    Ok(value)
}

fn shift<H: Host>(vm: &mut Vm<H>, host: &mut H, call: Call) -> Outcome {
    if let Some(array) = own_array(vm, &call) {
        let elements = &mut vm.heap.get_mut(array).elements;
        if elements.is_empty() {
            return Ok(Value::Undefined);
        }
        let value = elements.remove(0);
        return Ok(if matches!(value, Value::Hole) {
            Value::Undefined
        } else {
            value
        });
    }
    let mut list = vm.list(host, &call.this)?;
    if list.is_empty() {
        return Ok(Value::Undefined);
    }
    let old = list.len() as f64;
    let value = list.remove(0);
    write_back(vm, host, &call.this, list, old)?;
    Ok(value)
}

fn unshift<H: Host>(vm: &mut Vm<H>, host: &mut H, call: Call) -> Outcome {
    let mut list = vm.sparse_list(host, &call.this)?;
    let old = list.len() as f64;
    list.splice(0..0, vm.args(&call, 0));
    let length = list.len();
    write_back(vm, host, &call.this, list, old)?;
    Ok(length.into())
}

fn slice<H: Host>(vm: &mut Vm<H>, host: &mut H, call: Call) -> Outcome {
    let list = vm.sparse_list(host, &call.this)?;
    let from = relative(vm.integer_arg(host, &call, 0)?, list.len());
    let to = vm.end_arg(host, &call, 1, list.len())?;
    Ok(vm.array(list[from..to.max(from)].to_vec()).into())
}

fn splice<H: Host>(vm: &mut Vm<H>, host: &mut H, call: Call) -> Outcome {
    let mut list = vm.sparse_list(host, &call.this)?;
    let old = list.len();
    let from = relative(vm.integer_arg(host, &call, 0)?, old);
    let count = match call.count {
        0 => 0,
        1 => old - from,
        _ => vm.integer_arg(host, &call, 1)?.clamp(0.0, (old - from) as f64) as usize,
    };
    let removed: Vec<Value> = list.splice(from..from + count, vm.args(&call, 2)).collect();
    write_back(vm, host, &call.this, list, old as f64)?;
    Ok(vm.array(removed).into())
}

fn concat<H: Host>(vm: &mut Vm<H>, host: &mut H, call: Call) -> Outcome {
    let mut out = Vec::new();
    let mut parts = vec![call.this.clone()];
    parts.extend(vm.args(&call, 0));
    for part in parts {
        let mut spreads = matches!(vm.kind_of(&part), Some(Kind::Array));
        if let Value::Object(_) = part {
            let key = Key::Symbol(vm.symbols.is_concat_spreadable);
            let special = vm.get(host, &part, key)?;
            spreads = if special.is_undefined() {
                spreads
            } else {
                special.truthy()
            };
        }
        if spreads {
            out.extend(vm.sparse_list(host, &part)?);
        } else {
            out.push(part);
        }
        if out.len() > MAX_ARRAY {
            return vm.range_error("Invalid array length");
        }
    }
    Ok(vm.array(out).into())
}

fn join<H: Host>(vm: &mut Vm<H>, host: &mut H, call: Call) -> Outcome {
    let by = match vm.arg(&call, 0) {
        Value::Undefined => ",".into(),
        value => vm.to_text(host, &value)?,
    };
    if vm.pinned.iter().any(|p| p.strictly_equals(&call.this)) {
        return Ok("".into());
    }
    let height = vm.pinned.len();
    vm.pinned.push(call.this.clone());
    let result = joined(vm, host, &call.this, &by);
    vm.pinned.truncate(height);
    result
}

fn joined<H: Host>(vm: &mut Vm<H>, host: &mut H, this: &Value, by: &Str) -> Outcome {
    let mut whole = Str::from("");
    for (i, value) in vm.list(host, this)?.into_iter().enumerate() {
        if i > 0 {
            whole = joined_text(vm, &whole, by)?;
        }
        if !value.is_nullish() {
            let part = vm.to_text(host, &value)?;
            whole = joined_text(vm, &whole, &part)?;
        }
    }
    Ok(whole.into())
}

fn joined_text<H: Host>(vm: &mut Vm<H>, a: &Str, b: &Str) -> Outcome<Str> {
    match vm.join(a, b)? {
        Value::String(text) => Ok(text),
        _ => Ok(a.clone()),
    }
}

fn reverse<H: Host>(vm: &mut Vm<H>, host: &mut H, call: Call) -> Outcome {
    let mut list = vm.sparse_list(host, &call.this)?;
    let old = list.len() as f64;
    list.reverse();
    write_back(vm, host, &call.this, list, old)?;
    Ok(call.this)
}

fn search<H: Host>(
    vm: &mut Vm<H>,
    host: &mut H,
    call: &Call,
    same: fn(&Value, &Value) -> bool,
) -> Outcome<Option<usize>> {
    let wanted = vm.arg(call, 0);
    let from = vm.integer_arg(host, call, 1)?;
    if let Some(array) = own_array(vm, call) {
        let elements = &vm.heap.get(array).elements;
        let from = relative(from, elements.len());
        return Ok(elements[from..].iter().position(|v| same(v, &wanted)).map(|i| i + from));
    }
    if let Some(Kind::Typed(typed)) = vm.kind_of(&call.this) {
        return Ok(typed::find(typed, &wanted, relative(from, typed.length), same));
    }
    let list = vm.list(host, &call.this)?;
    let from = relative(from, list.len());
    Ok(list[from..].iter().position(|v| same(v, &wanted)).map(|i| i + from))
}

fn last_index_of<H: Host>(vm: &mut Vm<H>, host: &mut H, call: Call) -> Outcome {
    let wanted = vm.arg(&call, 0);
    let list = vm.list(host, &call.this)?;
    let end = match call.count {
        0 | 1 => list.len(),
        _ => {
            let from = vm.integer_arg(host, &call, 1)?;
            let from = if from < 0.0 { from + list.len() as f64 } else { from };
            (from + 1.0).clamp(0.0, list.len() as f64) as usize
        }
    };
    let found = list[..end].iter().rposition(|v| v.strictly_equals(&wanted));
    Ok(found.map_or((-1.0).into(), Value::from))
}

fn fill<H: Host>(vm: &mut Vm<H>, host: &mut H, call: Call) -> Outcome {
    let value = vm.arg(&call, 0);
    let length = length_of(vm, host, &call.this)? as usize;
    let from = relative(vm.integer_arg(host, &call, 1)?, length);
    let to = vm.end_arg(host, &call, 2, length)?;
    if let Some(array) = own_array(vm, &call) {
        vm.heap.get_mut(array).elements[from..to.max(from)].fill(value);
        return Ok(call.this);
    }
    if let Some(Kind::Typed(typed)) = vm.kind_of(&call.this) {
        let typed = typed.clone();
        let number = vm.to_number(host, &value)?;
        typed::flood(&typed, from, to, number);
        return Ok(call.this);
    }
    for i in from..to {
        vm.set(host, &call.this, Key::Index(i as u32), value.clone())?;
    }
    Ok(call.this)
}

fn walker<H: Host>(vm: &mut Vm<H>, call: Call, walk: Walk) -> Outcome {
    let source = vm.to_object(&call.this)?;
    Ok(vm
        .heap
        .alloc(vm.protos.walker, Kind::ArrayWalk(source.into(), 0, walk))
        .into())
}

fn text_order(a: &(Option<Str>, Value), b: &(Option<Str>, Value)) -> Ordering {
    match (&a.0, &b.0) {
        (Some(x), Some(y)) => x.cmp(y),
        (None, None) => Ordering::Equal,
        (None, _) => Ordering::Greater,
        _ => Ordering::Less,
    }
}

fn sort_by_text<H: Host>(vm: &mut Vm<H>, host: &mut H, call: Call) -> Outcome {
    let list = vm.arg(&call, 0);
    let mut keyed = Vec::new();
    for value in vm.list(host, &list)? {
        let text = if value.is_undefined() {
            None
        } else {
            Some(vm.to_text(host, &value)?)
        };
        keyed.push((text, value));
    }
    keyed.sort_by(text_order);
    Ok(vm.array(keyed.into_iter().map(|k| k.1).collect()).into())
}

pub fn install<H: Host>(vm: &mut Vm<H>) {
    let proto = vm.heap.alloc(vm.protos.object, Kind::Array);
    vm.protos.array = Some(proto);
    let methods: &Methods<H> = &[
        ("push", 1, push),
        ("pop", 0, pop),
        ("shift", 0, shift),
        ("unshift", 1, unshift),
        ("slice", 2, slice),
        ("splice", 2, splice),
        ("concat", 1, concat),
        ("join", 1, join),
        ("reverse", 0, reverse),
        ("indexOf", 1, |vm, host, call| {
            Ok(search(vm, host, &call, Value::strictly_equals)?.map_or((-1.0).into(), Value::from))
        }),
        ("includes", 1, |vm, host, call| {
            Ok(search(vm, host, &call, Value::same_value_zero)?.is_some().into())
        }),
        ("lastIndexOf", 1, last_index_of),
        ("fill", 1, fill),
        ("keys", 0, |vm, _, call| walker(vm, call, Walk::Keys)),
        ("entries", 0, |vm, _, call| walker(vm, call, Walk::Entries)),
        ("values", 0, |vm, _, call| walker(vm, call, Walk::Values)),
        ("toString", 0, |vm, host, call| {
            join(vm, host, Call { count: 0, ..call })
        }),
        ("\0sort", 1, sort_by_text),
    ];
    vm.methods(proto, methods);
    let values = vm.heap.named("values");
    if let Some((values, _)) = vm.get_own(proto, values) {
        vm.heap.define(proto, Key::Symbol(vm.symbols.iterator), values, HIDDEN);
    }
    let class = vm.class(
        "Array",
        1,
        |vm, host, call| {
            let mut list = vm.args(&call, 0);
            let mut empty = 0.0;
            if let [Value::Number(length)] = list[..] {
                if length < 0.0 || length.fract() != 0.0 || length > f64::from(u32::MAX) {
                    return vm.range_error("Invalid array length");
                }
                empty = length;
                list.clear();
            }
            let array = vm.array(list);
            if empty > 0.0 {
                vm.set_length(array, empty)?;
            }
            if let Some(target) = call.new_target.filter(|t| *t != call.callee) {
                let proto = vm.prototype_for(host, target, vm.protos.array)?;
                vm.heap.set_proto(array, proto);
            }
            Ok(array.into())
        },
        proto,
    );
    vm.method(class, "isArray", 1, |vm, _, call| {
        let value = vm.arg(&call, 0);
        Ok(match vm.kind_of(&value) {
            Some(Kind::Array) => true,
            Some(Kind::Proxy(target, ..)) => matches!(vm.kind_of(target), Some(Kind::Array)),
            _ => false,
        }
        .into())
    });
}
