use std::cmp::Ordering;

use super::{Methods, relative, typed};
use crate::heap::{HIDDEN, Key, Kind, MAX_ARRAY, PLAIN, Walk};
use crate::number;
use crate::value::{Obj, Str, Value};
use crate::vm::{Call, Host, Outcome, Vm};

const MAX_SAFE_LENGTH: f64 = 9_007_199_254_740_991.0;

fn own_array<H: Host>(vm: &Vm<H>, call: &Call) -> Option<Obj> {
    let array = call.this.object()?;
    let object = vm.heap.get(array);
    (matches!(object.kind, Kind::Array) && !object.frozen && !object.fixed_length).then_some(array)
}

fn demand_this<H: Host>(vm: &mut Vm<H>, call: &Call) -> Outcome<()> {
    match call.this.is_nullish() {
        true => vm.type_error("Array method called on null or undefined"),
        false => Ok(()),
    }
}

fn index_key<H: Host>(vm: &mut Vm<H>, index: f64) -> Key {
    match index < f64::from(u32::MAX) {
        true => Key::Index(index as u32),
        false => vm.heap.named(&number::to_text(index)),
    }
}

fn put<H: Host>(vm: &mut Vm<H>, host: &mut H, target: Obj, key: Key, value: Value) -> Outcome<()> {
    match vm.set_for(host, target, key, value, &Value::Object(target))? {
        true => Ok(()),
        false => vm.type_error("Cannot write to a read-only property"),
    }
}

fn species<H: Host>(vm: &mut Vm<H>, host: &mut H, original: &Value) -> Outcome<Option<Obj>> {
    if !original
        .object()
        .is_some_and(|o| matches!(vm.heap.get(o).kind, Kind::Array))
    {
        return Ok(None);
    }
    let key = vm.known.constructor;
    let mut made = vm.get(host, original, key)?;
    if made.object().is_some() && made.object() != vm.protos.array_class {
        made = vm.get(host, &made, Key::Symbol(vm.symbols.species))?;
        if made.is_nullish() {
            return Ok(None);
        }
    }
    match made.object() {
        Some(object) if Some(object) != vm.protos.array_class => Ok(Some(object)),
        Some(_) => Ok(None),
        None if made.is_undefined() => Ok(None),
        None => vm.type_error("The array species is not a constructor"),
    }
}

fn collected<H: Host>(vm: &mut Vm<H>, host: &mut H, made: Option<Obj>, items: Vec<Value>) -> Outcome {
    let Some(class) = made else {
        return Ok(vm.array(items).into());
    };
    let length = items.len();
    let out = vm.construct(host, class, &[length.into()], class)?;
    let Some(target) = out.object() else {
        return vm.type_error("The array species did not create an object");
    };
    vm.pinned.push(out.clone());
    for (index, value) in items.into_iter().enumerate() {
        if !matches!(value, Value::Hole) {
            let key = index_key(vm, index as f64);
            vm.heap.define(target, key, value, PLAIN);
        }
    }
    let key = vm.known.length;
    let written = put(vm, host, target, key, length.into());
    vm.pinned.pop();
    written.map(|()| out)
}

fn length_of<H: Host>(vm: &mut Vm<H>, host: &mut H, this: &Value) -> Outcome<f64> {
    let key = vm.known.length;
    let length = vm.get(host, this, key)?;
    Ok(vm.to_integer(host, &length)?.max(0.0))
}

fn write_back<H: Host>(vm: &mut Vm<H>, host: &mut H, this: &Value, list: Vec<Value>, old: f64) -> Outcome<()> {
    if let Some(array) = this.object().filter(|o| matches!(vm.heap.get(*o).kind, Kind::Array)) {
        if vm.heap.get(array).frozen || vm.heap.get(array).fixed_length {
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
    demand_this(vm, &call)?;
    let added = vm.args(&call, 0);
    if let Some(array) = own_array(vm, &call)
        && vm.heap.get(array).reach == 0
        && vm.heap.get(array).extensible
        && vm.heap.get(array).elements.len() + added.len() <= MAX_ARRAY
    {
        vm.heap.live += added.len() / 8;
        let elements = &mut vm.heap.get_mut(array).elements;
        elements.extend(added);
        return Ok(elements.len().into());
    }
    let target = vm.to_object(&call.this)?;
    let receiver = Value::Object(target);
    let mut length = length_of(vm, host, &receiver)?;
    if length + added.len() as f64 > MAX_SAFE_LENGTH {
        return vm.type_error("Array is too long");
    }
    for value in added {
        let key = index_key(vm, length);
        put(vm, host, target, key, value)?;
        length += 1.0;
    }
    let key = vm.known.length;
    put(vm, host, target, key, length.into())?;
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
    demand_this(vm, &call)?;
    if call.count == 0 && own_array(vm, &call).is_none() {
        let target = vm.to_object(&call.this)?;
        let length = length_of(vm, host, &target.into())?;
        let key = vm.known.length;
        put(vm, host, target, key, length.into())?;
        return Ok(length.into());
    }
    let mut list = vm.sparse_list(host, &call.this)?;
    let old = list.len() as f64;
    list.splice(0..0, vm.args(&call, 0));
    let length = list.len();
    write_back(vm, host, &call.this, list, old)?;
    Ok(length.into())
}

fn slice<H: Host>(vm: &mut Vm<H>, host: &mut H, call: Call) -> Outcome {
    demand_this(vm, &call)?;
    let source = Value::Object(vm.to_object(&call.this)?);
    let length = length_of(vm, host, &source)? as usize;
    let from = relative(vm.integer_arg(host, &call, 0)?, length);
    let to = vm.end_arg(host, &call, 1, length)?.max(from);
    let made = species(vm, host, &source)?;
    if let Some(array) = source.object()
        && made.is_none()
        && matches!(vm.heap.get(array).kind, Kind::Array)
        && vm.heap.get(array).proto == vm.protos.array
        && let Some(part) = vm.heap.get(array).elements.get(from..to)
        && !part.iter().any(|v| matches!(v, Value::Hole | Value::Accessor(_)))
    {
        let part = part.to_vec();
        part.iter().for_each(|v| vm.heap.hold(v));
        return Ok(vm.array(part).into());
    }
    if to - from > MAX_ARRAY {
        return vm.range_error("Invalid array length");
    }
    let mut part = Vec::with_capacity(to - from);
    for index in from..to {
        let key = index_key(vm, index as f64);
        part.push(match source.object() {
            Some(object) if vm.has(host, object, key)? => vm.get(host, &source, key)?,
            _ => Value::Hole,
        });
    }
    collected(vm, host, made, part)
}

fn splice<H: Host>(vm: &mut Vm<H>, host: &mut H, call: Call) -> Outcome {
    demand_this(vm, &call)?;
    let made = species(vm, host, &call.this)?;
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
    collected(vm, host, made, removed)
}

fn concat<H: Host>(vm: &mut Vm<H>, host: &mut H, call: Call) -> Outcome {
    demand_this(vm, &call)?;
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
    let made = species(vm, host, &call.this)?;
    collected(vm, host, made, out)
}

fn join<H: Host>(vm: &mut Vm<H>, host: &mut H, call: Call) -> Outcome {
    demand_this(vm, &call)?;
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
    visits_holes: bool,
) -> Outcome<Option<usize>> {
    demand_this(vm, call)?;
    let wanted = vm.arg(call, 0);
    let source = Value::Object(vm.to_object(&call.this)?);
    let length = match own_array(vm, call) {
        Some(array) => vm.heap.get(array).elements.len(),
        None => length_of(vm, host, &source)? as usize,
    };
    if length == 0 {
        return Ok(None);
    }
    let mut from = relative(vm.integer_arg(host, call, 1)?, length);
    if let Some(array) = own_array(vm, call) {
        let elements = vm.heap.get(array).elements.get(from..).unwrap_or_default();
        match elements
            .iter()
            .position(|v| matches!(v, Value::Accessor(_)) || same(v, &wanted))
        {
            Some(at) if !matches!(elements[at], Value::Accessor(_)) => return Ok(Some(at + from)),
            Some(at) => from += at,
            None => return Ok(None),
        }
    }
    if let Some(Kind::Typed(typed)) = vm.kind_of(&call.this) {
        return Ok(typed::find(typed, &wanted, from, same));
    }
    for index in from..length {
        let key = index_key(vm, index as f64);
        let is_there = match source.object() {
            Some(object) => visits_holes || vm.has(host, object, key)?,
            None => false,
        };
        if is_there && same(&vm.get(host, &source, key)?, &wanted) {
            return Ok(Some(index));
        }
    }
    Ok(None)
}

fn last_index_of<H: Host>(vm: &mut Vm<H>, host: &mut H, call: Call) -> Outcome {
    demand_this(vm, &call)?;
    let wanted = vm.arg(&call, 0);
    let source = Value::Object(vm.to_object(&call.this)?);
    let length = length_of(vm, host, &source)?;
    if length == 0.0 {
        return Ok((-1.0).into());
    }
    let mut end = match call.count {
        0 | 1 => length,
        _ => {
            let from = vm.integer_arg(host, &call, 1)?;
            let from = if from < 0.0 { from + length } else { from };
            (from + 1.0).clamp(0.0, length)
        }
    };
    while end > 0.0 {
        end -= 1.0;
        let key = index_key(vm, end);
        if let Some(object) = source.object()
            && vm.has(host, object, key)?
            && vm.get(host, &source, key)?.strictly_equals(&wanted)
        {
            return Ok(end.into());
        }
    }
    Ok((-1.0).into())
}

fn fill<H: Host>(vm: &mut Vm<H>, host: &mut H, call: Call) -> Outcome {
    demand_this(vm, &call)?;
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
            Ok(search(vm, host, &call, Value::strictly_equals, false)?.map_or((-1.0).into(), Value::from))
        }),
        ("includes", 1, |vm, host, call| {
            let same = |found: &Value, wanted: &Value| match found {
                Value::Hole => wanted.is_undefined(),
                _ => found.same_value_zero(wanted),
            };
            Ok(search(vm, host, &call, same, true)?.is_some().into())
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
    vm.protos.array_class = Some(class);
    vm.method(class, "isArray", 1, |vm, _, call| {
        let value = vm.arg(&call, 0);
        Ok(match vm.kind_of(&value) {
            Some(Kind::Array) => true,
            Some(Kind::Proxy(pair, _)) => matches!(vm.kind_of(&pair.0), Some(Kind::Array)),
            _ => false,
        }
        .into())
    });
}
