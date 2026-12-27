use crate::heap::{HIDDEN, Key, Kind};
use crate::value::{Obj, Str, Value};
use crate::vm::{Call, Host, Native, Outcome, Vm};

mod array;
mod collections;
mod date;
mod json;
mod math;
mod object;
mod regex;
mod text;
pub mod typed;

const PRELUDE: &str = include_str!("prelude.js");

pub type Methods<H> = [(&'static str, u32, Native<H>)];

fn nothing<H: Host>(_: &mut Vm<H>, _: &mut H, _: Call) -> Outcome {
    Ok(Value::Undefined)
}

pub fn relative(at: f64, length: usize) -> usize {
    let length = length as f64;
    (if at < 0.0 {
        (length + at).max(0.0)
    } else {
        at.min(length)
    }) as usize
}

impl<H: Host> Vm<H> {
    pub fn new(host: &mut H) -> Self {
        let mut vm = Self::bare();
        vm.native("", 0, nothing);
        object::install(&mut vm);
        text::install(&mut vm);
        array::install(&mut vm);
        collections::install(&mut vm);
        math::install(&mut vm);
        regex::install(&mut vm);
        date::install(&mut vm);
        json::install(&mut vm);
        typed::install(&mut vm);
        let global = Value::Object(vm.global);
        vm.set_global("globalThis", global);
        vm.set_global("NaN", f64::NAN.into());
        vm.set_global("Infinity", f64::INFINITY.into());
        vm.set_global("undefined", Value::Undefined);
        vm.extend(host, PRELUDE);
        vm
    }

    pub fn extend(&mut self, host: &mut H, source: &str) {
        let result = self.evaluate(host, source);
        debug_assert!(
            result.is_ok(),
            "{}",
            result.err().map(|e| self.describe(host, &e)).unwrap_or_default()
        );
    }

    pub fn methods(&mut self, on: Obj, methods: &Methods<H>) {
        for (name, length, native) in methods {
            self.method(on, name, *length, *native);
        }
    }

    pub fn class(&mut self, name: &str, length: u32, native: Native<H>, proto: Obj) -> Obj {
        let class = self.native(name, length, native);
        let (prototype, constructor) = (self.known.prototype, self.known.constructor);
        self.heap.define(class, prototype, proto.into(), 0);
        self.heap.define(proto, constructor, class.into(), HIDDEN);
        self.set_global(name, class.into());
        class
    }

    pub fn symbol_method(&mut self, on: Obj, symbol: u32, name: &str, native: Native<H>) {
        let function = self.native(name, 0, native);
        self.heap.define(on, Key::Symbol(symbol), function.into(), HIDDEN);
    }

    pub fn plain_proto(&mut self) -> Obj {
        self.object()
    }

    pub fn text_arg(&mut self, host: &mut H, call: &Call, index: usize) -> Outcome<Str> {
        let value = self.arg(call, index);
        self.to_text(host, &value)
    }

    pub fn number_arg(&mut self, host: &mut H, call: &Call, index: usize) -> Outcome<f64> {
        let value = self.arg(call, index);
        self.to_number(host, &value)
    }

    pub fn integer_arg(&mut self, host: &mut H, call: &Call, index: usize) -> Outcome<f64> {
        let value = self.arg(call, index);
        self.to_integer(host, &value)
    }

    pub fn end_arg(&mut self, host: &mut H, call: &Call, index: usize, length: usize) -> Outcome<usize> {
        match self.arg(call, index) {
            Value::Undefined => Ok(length),
            value => Ok(relative(self.to_integer(host, &value)?, length)),
        }
    }

    pub fn kind_of(&self, value: &Value) -> Option<&Kind> {
        value.object().map(|o| &self.heap.get(o).kind)
    }
}
