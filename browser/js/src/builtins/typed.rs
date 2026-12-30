use std::cell::RefCell;
use std::rc::Rc;

use super::relative;
use crate::heap::{Bytes, Element, HIDDEN, Key, Kind, Typed, Walk};
use crate::number;
use crate::value::{Obj, Value};
use crate::vm::{Call, Host, Native, Outcome, Vm};

const MAX_BYTES: f64 = (1u64 << 28) as f64;
const LIVE_SHARE: usize = 64;

pub fn load(typed: &Typed, index: usize) -> Option<Value> {
    if index >= typed.length {
        return None;
    }
    let size = typed.element.size();
    let from = typed.offset + index * size;
    let bytes = typed.bytes.borrow();
    let raw = bytes.get(from..from + size)?;
    let take = |i: usize| raw.get(i).copied().unwrap_or(0);
    let short = [take(0), take(1)];
    let long = [take(0), take(1), take(2), take(3)];
    Some(Value::Number(match typed.element {
        Element::I8 => f64::from(raw[0] as i8),
        Element::U8 | Element::U8Clamped => f64::from(raw[0]),
        Element::I16 => f64::from(i16::from_le_bytes(short)),
        Element::U16 => f64::from(u16::from_le_bytes(short)),
        Element::I32 => f64::from(i32::from_le_bytes(long)),
        Element::U32 => f64::from(u32::from_le_bytes(long)),
        Element::F32 => f64::from(f32::from_le_bytes(long)),
        Element::F64 => f64::from_le_bytes(raw.try_into().unwrap_or_default()),
    }))
}

pub fn find(typed: &Typed, wanted: &Value, from: usize, same: fn(&Value, &Value) -> bool) -> Option<usize> {
    let Value::Number(number) = wanted else {
        return None;
    };
    if matches!(typed.element, Element::U8 | Element::U8Clamped) {
        let byte = (0.0..=255.0).contains(number).then_some(*number as u8)?;
        if f64::from(byte) != *number {
            return None;
        }
        let bytes = typed.bytes.borrow();
        let taken = bytes.get(typed.offset + from..typed.offset + typed.length)?;
        return taken.iter().position(|b| *b == byte).map(|i| i + from);
    }
    (from..typed.length).find(|i| load(typed, *i).is_some_and(|v| same(&v, wanted)))
}

pub fn flood(typed: &Typed, from: usize, to: usize, value: f64) {
    let size = typed.element.size();
    let (start, end) = (typed.offset + from * size, typed.offset + to * size);
    if from >= to || to > typed.length {
        return;
    }
    store(typed, from, value);
    let mut bytes = typed.bytes.borrow_mut();
    let mut done = start + size;
    while done < end {
        let next = (done - start).min(end - done);
        bytes.copy_within(start..start + next, done);
        done += next;
    }
}

pub fn store(typed: &Typed, index: usize, value: f64) {
    if index >= typed.length {
        return;
    }
    let size = typed.element.size();
    let from = typed.offset + index * size;
    let int = number::to_int32(value);
    let bytes: [u8; 8] = match typed.element {
        Element::I8 | Element::U8 | Element::I16 | Element::U16 | Element::I32 | Element::U32 => {
            i64::from(int).to_le_bytes()
        }
        Element::U8Clamped => [value.clamp(0.0, 255.0).round_ties_even() as u8; 8],
        Element::F32 => u64::from((value as f32).to_bits()).to_le_bytes(),
        Element::F64 => value.to_le_bytes(),
    };
    if let Some(target) = typed.bytes.borrow_mut().get_mut(from..from + size) {
        target.copy_from_slice(&bytes[..size]);
    }
}

impl<H: Host> Vm<H> {
    pub fn buffer(&mut self, bytes: Vec<u8>) -> Obj {
        self.heap.live += bytes.len() / LIVE_SHARE;
        self.heap
            .alloc(self.protos.buffer, Kind::Buffer(Rc::new(RefCell::new(bytes))))
    }

    pub fn typed_bytes(&mut self, bytes: Vec<u8>) -> Obj {
        let length = bytes.len();
        let buffer = self.buffer(bytes);
        let proto = self.protos.typed.get(Element::U8 as usize).copied();
        view(self, proto, Element::U8, buffer, 0, length)
    }

    pub fn bytes_of(&self, value: &Value) -> Option<Vec<u8>> {
        match self.kind_of(value)? {
            Kind::Buffer(bytes) => Some(bytes.borrow().clone()),
            Kind::Typed(typed) => {
                let end = typed.offset + typed.length * typed.element.size();
                typed.bytes.borrow().get(typed.offset..end).map(<[u8]>::to_vec)
            }
            _ => None,
        }
    }
}

fn view<H: Host>(
    vm: &mut Vm<H>,
    proto: Option<Obj>,
    element: Element,
    buffer: Obj,
    offset: usize,
    length: usize,
) -> Obj {
    let bytes: Bytes = match &vm.heap.get(buffer).kind {
        Kind::Buffer(bytes) => bytes.clone(),
        _ => Bytes::default(),
    };
    let typed = Typed {
        element,
        bytes,
        offset,
        length,
        buffer,
    };
    vm.heap.alloc(proto, Kind::Typed(Box::new(typed)))
}

fn make<H: Host>(vm: &mut Vm<H>, host: &mut H, call: &Call, element: Element) -> Outcome {
    if call.new_target.is_none() {
        return vm.type_error("Typed array constructors require 'new'");
    }
    let default = vm.protos.typed.get(element as usize).copied();
    let proto = vm.proto_from(host, call, default)?;
    let source = vm.arg(call, 0);
    let size = element.size();
    if let Some(Kind::Buffer(bytes)) = vm.kind_of(&source) {
        let total = bytes.borrow().len();
        let offset = vm.integer_arg(host, call, 1)?;
        let length = match vm.arg(call, 2) {
            Value::Undefined => None,
            value => Some(vm.to_integer(host, &value)?),
        };
        if offset < 0.0 || length.is_some_and(|length| length < 0.0) {
            return vm.range_error("Invalid typed array length");
        }
        let offset = offset as usize;
        let length = length.map_or(total.saturating_sub(offset) / size, |length| length as usize);
        if !offset.is_multiple_of(size) || length.saturating_mul(size).saturating_add(offset) > total {
            return vm.range_error("Invalid typed array length");
        }
        let buffer = source.object().unwrap_or(call.callee);
        return Ok(view(vm, proto, element, buffer, offset, length).into());
    }
    if let Some(Kind::Typed(copied)) = vm.kind_of(&source) {
        let copied = copied.clone();
        let buffer = vm.buffer(vec![0; copied.length * size]);
        let made = view(vm, proto, element, buffer, 0, copied.length);
        if let Kind::Typed(target) = &vm.heap.get(made).kind
            && !copy_alike(target, vm.kind_of(&source), 0)
        {
            for i in 0..copied.length {
                if let Some(Value::Number(value)) = load(&copied, i) {
                    store(target, i, value);
                }
            }
        }
        return Ok(made.into());
    }
    let list = match &source {
        Value::Object(_) => {
            let mut list = Vec::new();
            let iterator = Key::Symbol(vm.symbols.iterator);
            if vm.get(host, &source, iterator)?.is_nullish() {
                list = vm.list(host, &source)?;
            } else {
                vm.iterate(host, &source, |_, _, value| {
                    list.push(value);
                    Ok(())
                })?;
            }
            Some(list)
        }
        _ => None,
    };
    let length = match &list {
        Some(list) => list.len() as f64,
        None => vm.to_integer(host, &source)?,
    };
    if !(0.0..=MAX_BYTES / size as f64).contains(&length) {
        return vm.range_error("Invalid typed array length");
    }
    let buffer = vm.buffer(vec![0; length as usize * size]);
    let made = view(vm, proto, element, buffer, 0, length as usize);
    if let Some(list) = list {
        fill(vm, host, made, 0, &list)?;
    }
    Ok(made.into())
}

fn fill<H: Host>(vm: &mut Vm<H>, host: &mut H, target: Obj, from: usize, list: &[Value]) -> Outcome<()> {
    let Kind::Typed(typed) = &vm.heap.get(target).kind else {
        return Ok(());
    };
    let typed = typed.clone();
    for (i, value) in list.iter().enumerate() {
        let number = vm.to_number(host, value)?;
        store(&typed, from + i, number);
    }
    Ok(())
}

fn this<H: Host>(vm: &mut Vm<H>, call: &Call) -> Outcome<Box<Typed>> {
    match vm.kind_of(&call.this) {
        Some(Kind::Typed(typed)) => Ok(typed.clone()),
        _ => vm.type_error("this is not a typed array"),
    }
}

fn part<H: Host>(vm: &mut Vm<H>, host: &mut H, call: &Call, copies: bool) -> Outcome {
    let typed = this(vm, call)?;
    let from = relative(vm.integer_arg(host, call, 0)?, typed.length);
    let to = vm.end_arg(host, call, 1, typed.length)?.max(from);
    let proto = call.this.object().and_then(|o| vm.heap.get(o).proto);
    let size = typed.element.size();
    let offset = typed.offset + from * size;
    if !copies {
        return Ok(view(vm, proto, typed.element, typed.buffer, offset, to - from).into());
    }
    let bytes = typed.bytes.borrow()[offset..offset + (to - from) * size].to_vec();
    let buffer = vm.buffer(bytes);
    Ok(view(vm, proto, typed.element, buffer, 0, to - from).into())
}

fn copy_alike(target: &Typed, source: Option<&Kind>, from: usize) -> bool {
    let Some(Kind::Typed(source)) = source else {
        return false;
    };
    let is_same = matches!(target.element, Element::U8Clamped | Element::U8 | Element::I8)
        && matches!(source.element, Element::U8Clamped | Element::U8)
        || std::mem::discriminant(&target.element) == std::mem::discriminant(&source.element);
    if !is_same || from.saturating_add(source.length) > target.length {
        return false;
    }
    let size = target.element.size();
    let taken = source.offset..source.offset + source.length * size;
    let at = target.offset + from * size;
    if Rc::ptr_eq(&target.bytes, &source.bytes) {
        target.bytes.borrow_mut().copy_within(taken, at);
    } else {
        target.bytes.borrow_mut()[at..at + taken.len()].copy_from_slice(&source.bytes.borrow()[taken]);
    }
    true
}

pub fn install<H: Host>(vm: &mut Vm<H>) {
    let proto = vm.plain_proto();
    vm.protos.buffer = Some(proto);
    vm.getter(
        proto,
        "byteLength",
        |vm, _, call| match vm.kind_of(&call.this) {
            Some(Kind::Buffer(bytes)) => Ok(bytes.borrow().len().into()),
            _ => vm.type_error("this is not an ArrayBuffer"),
        },
        None,
    );
    vm.method(proto, "slice", 2, |vm, host, call| {
        let Some(Kind::Buffer(bytes)) = vm.kind_of(&call.this) else {
            return vm.type_error("this is not an ArrayBuffer");
        };
        let bytes = bytes.clone();
        let length = bytes.borrow().len();
        let from = relative(vm.integer_arg(host, &call, 0)?, length);
        let to = vm.end_arg(host, &call, 1, length)?.max(from);
        let taken = bytes.borrow()[from..to].to_vec();
        Ok(vm.buffer(taken).into())
    });
    let class = vm.class(
        "ArrayBuffer",
        1,
        |vm, host, call| {
            if call.new_target.is_none() {
                return vm.type_error("Constructor ArrayBuffer requires 'new'");
            }
            let length = vm.integer_arg(host, &call, 0)?;
            if !(0.0..=MAX_BYTES).contains(&length) {
                return vm.range_error("Array buffer allocation failed");
            }
            Ok(vm.buffer(vec![0; length as usize]).into())
        },
        proto,
    );
    let tag = Key::Symbol(vm.symbols.to_string_tag);
    vm.heap.define(proto, tag, Value::from("ArrayBuffer"), HIDDEN);
    vm.method(class, "isView", 1, |vm, _, call| {
        let value = vm.arg(&call, 0);
        Ok(matches!(vm.kind_of(&value), Some(Kind::Typed(_))).into())
    });
    let base = vm.plain_proto();
    vm.set_global("\0typed", base.into());
    vm.getter(base, "length", |vm, _, call| Ok(this(vm, &call)?.length.into()), None);
    vm.getter(
        base,
        "byteOffset",
        |vm, _, call| Ok(this(vm, &call)?.offset.into()),
        None,
    );
    vm.getter(base, "buffer", |vm, _, call| Ok(this(vm, &call)?.buffer.into()), None);
    vm.getter(
        base,
        "byteLength",
        |vm, _, call| {
            let typed = this(vm, &call)?;
            Ok((typed.length * typed.element.size()).into())
        },
        None,
    );
    vm.method(base, "set", 1, |vm, host, call| {
        let source = vm.arg(&call, 0);
        let from = vm.integer_arg(host, &call, 1)?;
        if from >= 0.0 && copy_alike(&*this(vm, &call)?, vm.kind_of(&source), from as usize) {
            return Ok(Value::Undefined);
        }
        let list = vm.list(host, &source)?;
        if from < 0.0 || from + list.len() as f64 > this(vm, &call)?.length as f64 {
            return vm.range_error("offset is out of bounds");
        }
        if let Value::Object(target) = call.this {
            fill(vm, host, target, from as usize, &list)?;
        }
        Ok(Value::Undefined)
    });
    vm.method(base, "subarray", 2, |vm, host, call| part(vm, host, &call, false));
    vm.method(base, "slice", 2, |vm, host, call| part(vm, host, &call, true));
    vm.method(base, "values", 0, |vm, _, call| {
        Ok(vm
            .heap
            .alloc(vm.protos.walker, Kind::ArrayWalk(call.this, 0, Walk::Values))
            .into())
    });
    let values = vm.heap.named("values");
    if let Some((values, _)) = vm.get_own(base, values) {
        vm.heap.define(base, Key::Symbol(vm.symbols.iterator), values, HIDDEN);
    }
    let kinds: [(&str, Element, Native<H>); 9] = [
        ("Int8Array", Element::I8, |vm, host, call| {
            make(vm, host, &call, Element::I8)
        }),
        ("Uint8Array", Element::U8, |vm, host, call| {
            make(vm, host, &call, Element::U8)
        }),
        ("Uint8ClampedArray", Element::U8Clamped, |vm, host, call| {
            make(vm, host, &call, Element::U8Clamped)
        }),
        ("Int16Array", Element::I16, |vm, host, call| {
            make(vm, host, &call, Element::I16)
        }),
        ("Uint16Array", Element::U16, |vm, host, call| {
            make(vm, host, &call, Element::U16)
        }),
        ("Int32Array", Element::I32, |vm, host, call| {
            make(vm, host, &call, Element::I32)
        }),
        ("Uint32Array", Element::U32, |vm, host, call| {
            make(vm, host, &call, Element::U32)
        }),
        ("Float32Array", Element::F32, |vm, host, call| {
            make(vm, host, &call, Element::F32)
        }),
        ("Float64Array", Element::F64, |vm, host, call| {
            make(vm, host, &call, Element::F64)
        }),
    ];
    let shared = vm.native("TypedArray", 0, |vm, _, _| {
        vm.type_error("Abstract class TypedArray not directly constructable")
    });
    vm.heap.define(shared, vm.known.prototype, base.into(), 0);
    vm.heap.define(base, vm.known.constructor, shared.into(), HIDDEN);
    for (name, element, native) in kinds {
        let proto = vm.heap.alloc(Some(base), Kind::Plain);
        let class = vm.class(name, 3, native, proto);
        vm.heap.set_proto(class, Some(shared));
        let key = vm.heap.named("BYTES_PER_ELEMENT");
        vm.heap.define(class, key, element.size().into(), 0);
        vm.heap.define(proto, key, element.size().into(), 0);
        let tag = Key::Symbol(vm.symbols.to_string_tag);
        vm.heap.define(proto, tag, name.into(), HIDDEN);
        vm.protos.typed.push(proto);
    }
}
