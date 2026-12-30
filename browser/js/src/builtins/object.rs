use std::rc::Rc;

use super::Methods;
use crate::code::MemberKind;
use crate::heap::{CONFIGURABLE, ENUMERABLE, HIDDEN, Key, Kind, PLAIN, WRITABLE};
use crate::value::{Obj, Str, Value};
use crate::vm::{Call, Fault, Host, Outcome, Vm};

pub fn install<H: Host>(vm: &mut Vm<H>) {
    let (Some(object), Some(function)) = (vm.protos.object, vm.protos.function) else {
        return;
    };
    let methods: &Methods<H> = &[
        ("hasOwnProperty", 1, has_own_property),
        ("isPrototypeOf", 1, is_prototype_of),
        ("propertyIsEnumerable", 1, is_enumerable),
        ("toString", 0, to_string),
        ("valueOf", 0, |_, _, call| Ok(call.this)),
    ];
    vm.methods(object, methods);
    vm.getter(object, "__proto__", get_proto, Some(set_proto));
    let key = vm.heap.named("__proto__");
    if let Some(place) = vm.heap.find(object, key) {
        let pair = vm.heap.slot(object, place.slot).clone();
        vm.heap.define(object, key, pair, CONFIGURABLE);
    }
    let class = vm.class("Object", 1, construct, object);
    let methods: &Methods<H> = &[
        ("keys", 1, |vm, host, call| listed(vm, host, &call, true, false)),
        ("values", 1, |vm, host, call| listed(vm, host, &call, false, true)),
        ("entries", 1, |vm, host, call| listed(vm, host, &call, true, true)),
        ("assign", 2, assign),
        ("create", 2, create),
        ("defineProperty", 3, define_property),
        ("getOwnPropertyDescriptor", 2, descriptor),
        ("getOwnPropertyNames", 1, |vm, host, call| {
            own_names(vm, host, &call, false)
        }),
        ("getOwnPropertySymbols", 1, |vm, host, call| {
            own_names(vm, host, &call, true)
        }),
        ("getPrototypeOf", 1, |vm, host, call| {
            let this = vm.arg(&call, 0);
            get_proto(vm, host, Call { this, ..call })
        }),
        ("setPrototypeOf", 2, set_prototype_of),
        ("freeze", 1, |vm, _, call| Ok(restrict(vm, &call, true))),
        ("seal", 1, |vm, _, call| Ok(restrict(vm, &call, false))),
        ("preventExtensions", 1, prevent_extensions),
        ("isExtensible", 1, |vm, _, call| {
            let target = vm.arg(&call, 0).object();
            Ok(target.is_some_and(|o| vm.heap.get(o).extensible).into())
        }),
        ("isFrozen", 1, |vm, host, call| {
            is_restricted(vm, host, &call, WRITABLE | CONFIGURABLE)
        }),
        ("isSealed", 1, |vm, host, call| {
            is_restricted(vm, host, &call, CONFIGURABLE)
        }),
        ("is", 2, |vm, _, call| {
            let (a, b) = (vm.arg(&call, 0), vm.arg(&call, 1));
            Ok(match (&a, &b) {
                (Value::Number(x), Value::Number(y)) => x.to_bits() == y.to_bits() || x.is_nan() && y.is_nan(),
                _ => a.strictly_equals(&b),
            }
            .into())
        }),
        ("hasOwn", 2, |vm, host, call| {
            let (target, key) = (vm.arg(&call, 0), vm.arg(&call, 1));
            let target = vm.to_object(&target)?;
            let key = vm.to_key(host, &key)?;
            Ok(vm.get_own(target, key).is_some().into())
        }),
    ];
    vm.methods(class, methods);
    let methods: &Methods<H> = &[
        ("call", 1, |vm, host, call| {
            let (this, list) = (vm.arg(&call, 0), vm.args(&call, 1));
            vm.call(host, &call.this, this, &list)
        }),
        ("apply", 2, |vm, host, call| {
            let (this, list) = (vm.arg(&call, 0), vm.arg(&call, 1));
            let list = vm.list(host, &list)?;
            vm.call(host, &call.this, this, &list)
        }),
        ("bind", 1, bind),
        ("toString", 0, source_of),
    ];
    vm.methods(function, methods);
    vm.note_forwards(function);
    vm.class("Function", 1, make_function, function);
    let methods: &Methods<H> = &[
        ("construct", 2, |vm, host, call| {
            let (target, list) = (vm.arg(&call, 0), vm.arg(&call, 1));
            if list.object().is_none() {
                return vm.type_error("The argument list is not an object");
            }
            let list = vm.list(host, &list)?;
            let Some(target) = target.object() else {
                return vm.type_error("Reflect.construct needs a constructor");
            };
            let new_target = vm.arg(&call, 2).object().unwrap_or(target);
            vm.construct(host, target, &list, new_target)
        }),
        ("ownKeys", 1, |vm, host, call| {
            let target = vm.arg(&call, 0);
            let target = vm.to_object(&target)?;
            let keys = vm.own_keys(host, target)?;
            let keys = keys.into_iter().map(|k| vm.key_value(k.0)).collect();
            Ok(vm.array(keys).into())
        }),
        ("get", 2, reflect_get),
        ("set", 3, |vm, host, call| {
            let (target, key, value) = (vm.arg(&call, 0), vm.arg(&call, 1), vm.arg(&call, 2));
            let receiver = match call.count > 3 {
                true => vm.arg(&call, 3),
                false => target.clone(),
            };
            let Some(target) = target.object() else {
                return vm.type_error("Reflect.set needs an object");
            };
            let key = vm.to_key(host, &key)?;
            Ok(vm.set_for(host, target, key, value, &receiver)?.into())
        }),
        ("has", 2, |vm, host, call| {
            let (target, key) = (vm.arg(&call, 0), vm.arg(&call, 1));
            let key = vm.to_key(host, &key)?;
            let target = vm.to_object(&target)?;
            Ok(vm.has(host, target, key)?.into())
        }),
        ("deleteProperty", 2, |vm, host, call| {
            let (target, key) = (vm.arg(&call, 0), vm.arg(&call, 1));
            let key = vm.to_key(host, &key)?;
            let target = vm.to_object(&target)?;
            Ok(vm.delete(host, target, key)?.into())
        }),
    ];
    let reflect = vm.object();
    vm.methods(reflect, methods);
    vm.set_global("Reflect", reflect.into());
    let proxy = vm.native("Proxy", 2, make_proxy);
    vm.set_global("Proxy", proxy.into());
    install_errors(vm);
    let hide = vm.native("\0hide", 2, |vm, host, call| {
        let (Some(to), from) = (vm.arg(&call, 0).object(), vm.arg(&call, 1)) else {
            return Ok(Value::Undefined);
        };
        let Some(from) = from.object() else {
            return Ok(Value::Undefined);
        };
        for (key, _) in vm.own_keys(host, from)? {
            if let Some((value, _)) = vm.get_own(from, key) {
                vm.heap.define(to, key, value, HIDDEN);
            }
        }
        Ok(Value::Undefined)
    });
    vm.set_global("\0hide", hide.into());
    let eval = vm.native("eval", 1, |vm, host, call| match vm.arg(&call, 0) {
        Value::String(text) => vm.evaluate(host, &text.to_string()),
        other => Ok(other),
    });
    vm.eval = Some(eval);
    vm.set_global("eval", eval.into());
}

fn install_errors<H: Host>(vm: &mut Vm<H>) {
    let base = vm.plain_proto();
    let class = vm.class("Error", 1, make_error, base);
    vm.protos.error = Some(base);
    let (name, message) = (vm.known.name, vm.known.message);
    vm.heap.define(base, name, "Error".into(), HIDDEN);
    vm.heap.define(base, message, "".into(), HIDDEN);
    vm.method(base, "toString", 0, |vm, host, call| {
        let (name, message) = (vm.known.name, vm.known.message);
        let name = vm.get(host, &call.this, name)?;
        let name = if name.is_undefined() {
            "Error".into()
        } else {
            vm.to_text(host, &name)?
        };
        let message = vm.get(host, &call.this, message)?;
        let message = if message.is_undefined() {
            "".into()
        } else {
            vm.to_text(host, &message)?
        };
        Ok(match (name.is_empty(), message.is_empty()) {
            (true, _) => message.into(),
            (_, true) => name.into(),
            _ => format!("{name}: {message}").into(),
        })
    });
    vm.method(class, "captureStackTrace", 1, |vm, _, call| {
        if let Some(target) = vm.arg(&call, 0).object() {
            vm.add_stack(target);
        }
        Ok(Value::Undefined)
    });
    for kind in [
        "TypeError",
        "RangeError",
        "ReferenceError",
        "SyntaxError",
        "EvalError",
        "URIError",
        "AggregateError",
    ] {
        let proto = vm.heap.alloc(Some(base), Kind::Plain);
        let derived = vm.class(kind, 1, make_error, proto);
        vm.heap.set_proto(derived, Some(class));
        vm.heap.define(proto, name, kind.into(), HIDDEN);
        vm.heap.define(proto, message, "".into(), HIDDEN);
        match kind {
            "TypeError" => vm.protos.type_error = Some(proto),
            "RangeError" => vm.protos.range_error = Some(proto),
            "ReferenceError" => vm.protos.reference_error = Some(proto),
            "SyntaxError" => vm.protos.syntax_error = Some(proto),
            _ => {}
        }
    }
}

fn make_error<H: Host>(vm: &mut Vm<H>, host: &mut H, call: Call) -> Outcome {
    let target = call.new_target.unwrap_or(call.callee);
    let proto = vm.prototype_for(host, target, vm.protos.error)?;
    let error = vm.heap.alloc(proto, Kind::Error);
    let name = vm.known.name;
    let kind = vm.get(host, &call.callee.into(), name)?;
    let is_group = matches!(&kind, Value::String(s) if s.is("AggregateError"));
    let first = usize::from(is_group);
    if is_group {
        let list = vm.arg(&call, 0);
        let mut errors = Vec::new();
        vm.iterate(host, &list, |_, _, value| {
            errors.push(value);
            Ok(())
        })?;
        let errors = vm.array(errors);
        let key = vm.heap.named("errors");
        vm.heap.define(error, key, errors.into(), HIDDEN);
    }
    let message = vm.arg(&call, first);
    if !message.is_undefined() {
        let text = vm.to_text(host, &message)?;
        let key = vm.known.message;
        vm.heap.define(error, key, text.into(), HIDDEN);
    }
    let options = vm.arg(&call, first + 1);
    let cause = vm.known.cause;
    if let Value::Object(o) = &options
        && vm.has(host, *o, cause)?
    {
        let value = vm.get(host, &options, cause)?;
        vm.heap.define(error, cause, value, HIDDEN);
    }
    vm.add_stack(error);
    Ok(error.into())
}

fn construct<H: Host>(vm: &mut Vm<H>, host: &mut H, call: Call) -> Outcome {
    if call.new_target.is_some_and(|t| t != call.callee) {
        let proto = vm.proto_from(host, &call, vm.protos.object)?;
        return Ok(vm.heap.alloc(proto, Kind::Plain).into());
    }
    match vm.arg(&call, 0) {
        value if value.is_nullish() => Ok(vm.object().into()),
        value => Ok(vm.to_object(&value)?.into()),
    }
}

fn has_own_property<H: Host>(vm: &mut Vm<H>, host: &mut H, call: Call) -> Outcome {
    let key = vm.arg(&call, 0);
    let key = vm.to_key(host, &key)?;
    let target = vm.to_object(&call.this)?;
    if matches!(vm.heap.get(target).kind, Kind::Proxy(..)) {
        return Ok(vm.has(host, target, key)?.into());
    }
    Ok(vm.get_own(target, key).is_some().into())
}

fn is_enumerable<H: Host>(vm: &mut Vm<H>, host: &mut H, call: Call) -> Outcome {
    let key = vm.arg(&call, 0);
    let key = vm.to_key(host, &key)?;
    let target = vm.to_object(&call.this)?;
    Ok(vm.get_own(target, key).is_some_and(|p| p.1 & ENUMERABLE != 0).into())
}

fn is_prototype_of<H: Host>(vm: &mut Vm<H>, _: &mut H, call: Call) -> Outcome {
    let mut at = vm.arg(&call, 0).object().and_then(|o| vm.heap.get(o).proto);
    while let Some(proto) = at {
        if Some(proto) == call.this.object() {
            return Ok(true.into());
        }
        at = vm.heap.get(proto).proto;
    }
    Ok(false.into())
}

fn to_string<H: Host>(vm: &mut Vm<H>, host: &mut H, call: Call) -> Outcome {
    let name = match &call.this {
        Value::Undefined => "Undefined",
        Value::Null => "Null",
        this => {
            let tag = Key::Symbol(vm.symbols.to_string_tag);
            if let Value::String(tag) = vm.get(host, this, tag)? {
                return Ok(format!("[object {tag}]").into());
            }
            match (this, vm.kind_of(this)) {
                (Value::String(_), _) | (_, Some(Kind::Boxed(Value::String(_)))) => "String",
                (Value::Number(_), _) | (_, Some(Kind::Boxed(Value::Number(_)))) => "Number",
                (Value::Bool(_), _) | (_, Some(Kind::Boxed(Value::Bool(_)))) => "Boolean",
                (_, Some(Kind::Array)) => "Array",
                (_, Some(Kind::Arguments)) => "Arguments",
                (_, Some(Kind::Error)) => "Error",
                (_, Some(Kind::Date(_))) => "Date",
                (_, Some(Kind::Regex(_))) => "RegExp",
                (_, Some(_)) if vm.is_callable(this) => "Function",
                _ => "Object",
            }
        }
    };
    Ok(format!("[object {name}]").into())
}

fn get_proto<H: Host>(vm: &mut Vm<H>, host: &mut H, call: Call) -> Outcome {
    let target = vm.to_object(&call.this)?;
    Ok(vm.parent_of(host, target)?.map_or(Value::Null, Value::Object))
}

fn change_proto<H: Host>(vm: &mut Vm<H>, target: Obj, proto: &Value) -> Outcome<()> {
    if !matches!(proto, Value::Object(_) | Value::Null) {
        return Ok(());
    }
    let mut at = proto.object();
    while let Some(above) = at {
        if above == target {
            return vm.type_error("Cyclic __proto__ value");
        }
        at = vm.heap.get(above).proto;
    }
    if vm.heap.get(target).proto != proto.object() {
        vm.heap.set_proto(target, proto.object());
    }
    Ok(())
}

fn set_proto<H: Host>(vm: &mut Vm<H>, _: &mut H, call: Call) -> Outcome {
    if let Value::Object(target) = call.this {
        let proto = vm.arg(&call, 0);
        change_proto(vm, target, &proto)?;
    }
    Ok(Value::Undefined)
}

fn set_prototype_of<H: Host>(vm: &mut Vm<H>, _: &mut H, call: Call) -> Outcome {
    let (target, proto) = (vm.arg(&call, 0), vm.arg(&call, 1));
    if let Value::Object(target) = target {
        change_proto(vm, target, &proto)?;
    }
    Ok(target)
}

fn listed<H: Host>(vm: &mut Vm<H>, host: &mut H, call: &Call, keys: bool, values: bool) -> Outcome {
    let source = vm.arg(call, 0);
    let source = vm.to_object(&source)?;
    let mut out = Vec::new();
    for (key, flags) in vm.enumerable_keys(host, source)? {
        if !stays_listed(vm, source, key, flags) || matches!(key, Key::Symbol(_)) {
            continue;
        }
        let name = vm.key_value(key);
        if !values {
            out.push(name);
            continue;
        }
        let value = vm.get(host, &source.into(), key)?;
        out.push(if keys {
            vm.array(vec![name, value]).into()
        } else {
            value
        });
    }
    Ok(vm.array(out).into())
}

fn stays_listed<H: Host>(vm: &mut Vm<H>, source: Obj, key: Key, flags: u8) -> bool {
    let now = match vm.heap.get(source).kind {
        Kind::Proxy(..) => Some(flags),
        _ => vm.get_own(source, key).map(|found| found.1),
    };
    now.is_some_and(|flags| flags & ENUMERABLE != 0)
}

fn assign<H: Host>(vm: &mut Vm<H>, host: &mut H, call: Call) -> Outcome {
    let target = vm.arg(&call, 0);
    let target = Value::Object(vm.to_object(&target)?);
    for source in vm.args(&call, 1) {
        if source.is_nullish() {
            continue;
        }
        let source = vm.to_object(&source)?;
        for (key, flags) in vm.enumerable_keys(host, source)? {
            if stays_listed(vm, source, key, flags) {
                let value = vm.get(host, &source.into(), key)?;
                vm.set(host, &target, key, value)?;
            }
        }
    }
    Ok(target)
}

fn create<H: Host>(vm: &mut Vm<H>, host: &mut H, call: Call) -> Outcome {
    let proto = vm.arg(&call, 0);
    if !matches!(proto, Value::Object(_) | Value::Null) {
        return vm.type_error("Object prototype may only be an Object or null");
    }
    let object = vm.heap.alloc(proto.object(), Kind::Plain);
    let props = vm.arg(&call, 1);
    if let Value::Object(source) = props {
        for (key, flags) in vm.enumerable_keys(host, source)? {
            if flags & ENUMERABLE != 0 {
                let descriptor = vm.get(host, &props, key)?;
                define(vm, host, object, key, &descriptor)?;
            }
        }
    }
    Ok(object.into())
}

fn keeps_property<H: Host>(vm: &mut Vm<H>, host: &mut H, given: Obj, old: Option<&(Value, u8)>) -> Outcome<bool> {
    let Some((value, flags)) = old else {
        return Ok(true);
    };
    let from: Value = given.into();
    for (name, wanted) in [
        ("configurable", false),
        ("writable", false),
        ("enumerable", flags & ENUMERABLE != 0),
    ] {
        let name = vm.heap.named(name);
        if vm.has(host, given, name)? && vm.get(host, &from, name)?.truthy() != wanted {
            return Ok(false);
        }
    }
    let (get, set, field) = (vm.known.get, vm.known.set, vm.known.value);
    if vm.has(host, given, get)? || vm.has(host, given, set)? {
        return Ok(false);
    }
    let is_same = !vm.has(host, given, field)? || vm.get(host, &from, field)?.same_value_zero(value);
    Ok(is_same)
}

fn define<H: Host>(vm: &mut Vm<H>, host: &mut H, target: Obj, key: Key, descriptor: &Value) -> Outcome<()> {
    let Value::Object(source) = descriptor else {
        return vm.type_error("Property description must be an object");
    };
    let source = *source;
    let old = vm.get_own(target, key);
    if old
        .as_ref()
        .is_some_and(|o| o.1 & (CONFIGURABLE | WRITABLE) == 0 && !matches!(o.0, Value::Accessor(_)))
    {
        if keeps_property(vm, host, source, old.as_ref())? {
            return Ok(());
        }
        let name = vm.key_value(key);
        let name = if matches!(name, Value::Symbol(_)) {
            "symbol".into()
        } else {
            vm.to_text(host, &name)?
        };
        return vm.type_error(format!("Cannot redefine property: {name}"));
    }
    if old.is_none() && !vm.heap.get(target).extensible {
        return vm.type_error("Cannot define a property, object is not extensible");
    }
    let mut flags = 0;
    for (name, flag) in [
        ("enumerable", ENUMERABLE),
        ("configurable", CONFIGURABLE),
        ("writable", WRITABLE),
    ] {
        let name = vm.heap.named(name);
        let is_on = match vm.has(host, source, name)? {
            true => vm.get(host, descriptor, name)?.truthy(),
            false => old.as_ref().is_some_and(|o| o.1 & flag != 0),
        };
        flags |= if is_on { flag } else { 0 };
    }
    let (get, set, value) = (vm.known.get, vm.known.set, vm.known.value);
    let (has_get, has_set) = (vm.has(host, source, get)?, vm.has(host, source, set)?);
    if has_get || has_set {
        for (is_there, name, kind) in [(has_get, get, MemberKind::Getter), (has_set, set, MemberKind::Setter)] {
            if is_there {
                let function = vm.get(host, descriptor, name)?;
                vm.define_accessor(target, key, kind, function, flags & !WRITABLE);
            }
        }
        return Ok(());
    }
    let value = match vm.has(host, source, value)? {
        true => vm.get(host, descriptor, value)?,
        false => old.map(|o| o.0).unwrap_or_default(),
    };
    if key == vm.known.length && matches!(vm.heap.get(target).kind, Kind::Array) {
        let length = vm.to_number(host, &value)?;
        vm.set_length(target, length)?;
        vm.heap.get_mut(target).fixed_length |= flags & WRITABLE == 0;
        return Ok(());
    }
    if let Key::Index(index) = key
        && flags != PLAIN
        && let Some(element) = vm.heap.get_mut(target).elements.get_mut(index as usize)
    {
        *element = value;
        return Ok(());
    }
    vm.heap.define(target, key, value, flags);
    Ok(())
}

fn define_property<H: Host>(vm: &mut Vm<H>, host: &mut H, call: Call) -> Outcome {
    let (target, key, descriptor) = (vm.arg(&call, 0), vm.arg(&call, 1), vm.arg(&call, 2));
    let Value::Object(object) = target else {
        return vm.type_error("Object.defineProperty called on non-object");
    };
    let name = vm.to_key(host, &key)?;
    if let Kind::Proxy(pair, _) = &vm.heap.get(object).kind {
        let (inner, handler) = &**pair;
        let (inner, handler) = (inner.clone(), handler.clone());
        let trap = vm.heap.named("defineProperty");
        if let Some(trap) = vm.trap(host, &handler, trap)? {
            let name = vm.key_value(name);
            vm.call(host, &trap, handler, &[inner, name, descriptor])?;
        } else if let Value::Object(inner) = inner {
            define(vm, host, inner, name, &descriptor)?;
        }
        return Ok(target);
    }
    define(vm, host, object, name, &descriptor)?;
    Ok(target)
}

fn descriptor<H: Host>(vm: &mut Vm<H>, host: &mut H, call: Call) -> Outcome {
    let (target, key) = (vm.arg(&call, 0), vm.arg(&call, 1));
    let mut target = vm.to_object(&target)?;
    let key = vm.to_key(host, &key)?;
    if let Kind::Proxy(pair, _) = &vm.heap.get(target).kind {
        let (inner, handler) = &**pair;
        let (inner, handler) = (inner.clone(), handler.clone());
        let trap = vm.heap.named("getOwnPropertyDescriptor");
        if let Some(trap) = vm.trap(host, &handler, trap)? {
            let name = vm.key_value(key);
            return vm.call(host, &trap, handler, &[inner, name]);
        }
        target = inner.object().unwrap_or(target);
    }
    let Some((value, flags)) = vm.get_own(target, key) else {
        return Ok(Value::Undefined);
    };
    let out = vm.object();
    let mut put = |name: &str, value: Value| {
        let key = vm.heap.named(name);
        vm.heap.define(out, key, value, PLAIN);
    };
    match value {
        Value::Accessor(pair) => {
            put("get", pair.0.clone());
            put("set", pair.1.clone());
        }
        value => {
            put("value", value);
            put("writable", (flags & WRITABLE != 0).into());
        }
    }
    put("enumerable", (flags & ENUMERABLE != 0).into());
    put("configurable", (flags & CONFIGURABLE != 0).into());
    Ok(out.into())
}

fn own_names<H: Host>(vm: &mut Vm<H>, host: &mut H, call: &Call, symbols: bool) -> Outcome {
    let source = vm.arg(call, 0);
    let source = vm.to_object(&source)?;
    let keys = vm.own_keys(host, source)?;
    let keys = keys.into_iter().filter(|k| matches!(k.0, Key::Symbol(_)) == symbols);
    let keys = keys.map(|k| vm.key_value(k.0)).collect();
    Ok(vm.array(keys).into())
}

fn restrict<H: Host>(vm: &mut Vm<H>, call: &Call, freezes: bool) -> Value {
    let target = vm.arg(call, 0);
    if let Value::Object(target) = target {
        vm.get_own(target, vm.known.prototype);
        let mask = if freezes {
            !(WRITABLE | CONFIGURABLE)
        } else {
            !CONFIGURABLE
        };
        vm.heap.set_flags(target, |flags| flags & mask);
        let object = vm.heap.get_mut(target);
        object.extensible = false;
        object.frozen |= freezes;
    }
    target
}

fn prevent_extensions<H: Host>(vm: &mut Vm<H>, _: &mut H, call: Call) -> Outcome {
    let target = vm.arg(&call, 0);
    if let Value::Object(target) = target {
        vm.heap.get_mut(target).extensible = false;
    }
    Ok(target)
}

fn is_restricted<H: Host>(vm: &mut Vm<H>, host: &mut H, call: &Call, mask: u8) -> Outcome {
    let Value::Object(target) = vm.arg(call, 0) else {
        return Ok(true.into());
    };
    let is_open = vm.heap.get(target).extensible;
    let keys = vm.own_keys(host, target)?;
    Ok((!is_open && keys.iter().all(|k| k.1 & mask == 0 || k.0 == vm.known.length)).into())
}

fn reflect_get<H: Host>(vm: &mut Vm<H>, host: &mut H, call: Call) -> Outcome {
    let (target, key) = (vm.arg(&call, 0), vm.arg(&call, 1));
    let key = vm.to_key(host, &key)?;
    let receiver = if call.count > 2 {
        vm.arg(&call, 2)
    } else {
        target.clone()
    };
    let mut at = target.object();
    while let Some(obj) = at {
        if matches!(vm.heap.get(obj).kind, Kind::Proxy(..)) {
            break;
        }
        if let Some((value, _)) = vm.get_own(obj, key) {
            return match value {
                Value::Accessor(pair) if pair.0.is_undefined() => Ok(Value::Undefined),
                Value::Accessor(pair) => vm.call(host, &pair.0, receiver, &[]),
                value => Ok(value),
            };
        }
        at = vm.heap.get(obj).proto;
    }
    vm.get(host, &target, key)
}

fn bind<H: Host>(vm: &mut Vm<H>, host: &mut H, call: Call) -> Outcome {
    if !vm.is_callable(&call.this) {
        return vm.type_error("Bind must be called on a function");
    }
    let (this, extra) = (vm.arg(&call, 0), vm.args(&call, 1));
    let (name, length) = (vm.known.name, vm.known.length);
    let old_name = vm.get(host, &call.this, name)?;
    let old_name = vm.to_text(host, &old_name)?;
    let old_length = vm.get(host, &call.this, length)?;
    let old_length = vm.to_number(host, &old_length)?;
    let new_length = (old_length - extra.len() as f64).max(0.0);
    let bound = vm
        .heap
        .alloc(vm.protos.function, Kind::Bound(Box::new((call.this, this, extra))));
    vm.heap
        .define(bound, name, format!("bound {old_name}").into(), CONFIGURABLE);
    vm.heap.define(bound, length, new_length.into(), CONFIGURABLE);
    Ok(bound.into())
}

fn source_of<H: Host>(vm: &mut Vm<H>, host: &mut H, call: Call) -> Outcome {
    if let Some(Kind::Function(closure)) = vm.kind_of(&call.this) {
        let proto = &closure.proto;
        let is_own = vm.prelude.as_ref().is_some_and(|p| Rc::ptr_eq(p, &proto.source));
        if !is_own {
            let (from, to) = proto.text;
            return Ok(proto.source.get(from as usize..to as usize).unwrap_or_default().into());
        }
    }
    if !vm.is_callable(&call.this) {
        return vm.type_error("Function.prototype.toString requires that 'this' be a Function");
    }
    let name = vm.known.name;
    let name = vm.get(host, &call.this, name)?;
    let name = vm.to_text(host, &name)?;
    Ok(format!("function {name}() {{ [native code] }}").into())
}

fn make_function<H: Host>(vm: &mut Vm<H>, host: &mut H, call: Call) -> Outcome {
    let mut texts = Vec::new();
    for value in vm.args(&call, 0) {
        texts.push(vm.to_text(host, &value)?.to_string());
    }
    let body = texts.pop().unwrap_or_default();
    vm.evaluate(
        host,
        &format!("(function anonymous({}\n) {{\n{body}\n}})", texts.join(",")),
    )
}

fn make_proxy<H: Host>(vm: &mut Vm<H>, _: &mut H, call: Call) -> Outcome {
    let (target, handler) = (vm.arg(&call, 0), vm.arg(&call, 1));
    if call.new_target.is_none() || target.object().is_none() || handler.object().is_none() {
        let message: Str = "Cannot create proxy with a non-object as target or handler".into();
        return Err(vm.fault(Fault::Type, message));
    }
    let is_callable = vm.is_callable(&target);
    let proto = target.object().and_then(|t| vm.heap.get(t).proto);
    let proxy = vm
        .heap
        .alloc(proto, Kind::Proxy(Box::new((target, handler)), is_callable));
    vm.heap.never_cache(proxy);
    Ok(proxy.into())
}
