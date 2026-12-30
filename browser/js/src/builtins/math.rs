use super::Methods;
use crate::heap::{HIDDEN, Key};
use crate::number;
use crate::value::Value;
use crate::vm::{Call, Host, Outcome, Vm, power};

fn with<H: Host>(vm: &mut Vm<H>, host: &mut H, call: &Call, map: fn(f64) -> f64) -> Outcome {
    Ok(map(vm.number_arg(host, call, 0)?).into())
}

fn fold<H: Host>(vm: &mut Vm<H>, host: &mut H, call: &Call, start: f64, pick: fn(f64, f64) -> f64) -> Outcome {
    let mut best = start;
    for i in 0..call.count {
        let value = vm.number_arg(host, call, i)?;
        best = if value.is_nan() || best.is_nan() {
            f64::NAN
        } else {
            pick(best, value)
        };
    }
    Ok(best.into())
}

fn round(value: f64) -> f64 {
    let floor = value.floor();
    let rounded = if value - floor >= 0.5 { floor + 1.0 } else { floor };
    if rounded == 0.0 && value.is_sign_negative() {
        -0.0
    } else {
        rounded
    }
}

impl<H: Host> Vm<H> {
    pub fn random(&mut self) -> f64 {
        self.seed ^= self.seed << 13;
        self.seed ^= self.seed >> 7;
        self.seed ^= self.seed << 17;
        (self.seed >> 11) as f64 / (1u64 << 53) as f64
    }

    pub fn seed(&mut self, seed: u64) {
        self.seed = seed | 1;
    }
}

pub fn install<H: Host>(vm: &mut Vm<H>) {
    let math = vm.object();
    macro_rules! simple {
        ($($name:literal => $map:expr),* $(,)?) => {
            $(vm.method(math, $name, 1, |vm, host, call| with(vm, host, &call, $map));)*
        };
    }
    simple! {
        "abs" => f64::abs, "floor" => f64::floor, "ceil" => f64::ceil, "trunc" => f64::trunc, "round" => round,
        "sqrt" => f64::sqrt, "cbrt" => f64::cbrt, "sin" => f64::sin, "cos" => f64::cos, "tan" => f64::tan,
        "asin" => f64::asin, "acos" => f64::acos, "atan" => f64::atan, "sinh" => f64::sinh, "cosh" => f64::cosh,
        "tanh" => f64::tanh, "asinh" => f64::asinh, "acosh" => f64::acosh, "atanh" => f64::atanh, "exp" => f64::exp,
        "expm1" => f64::exp_m1, "log" => f64::ln, "log2" => f64::log2, "log10" => f64::log10, "log1p" => f64::ln_1p,
        "sign" => |v| if v == 0.0 || v.is_nan() { v } else { v.signum() },
        "fround" => |v| f64::from(v as f32),
        "clz32" => |v| f64::from((number::to_int32(v) as u32).leading_zeros()),
    }
    let methods: &Methods<H> = &[
        ("max", 2, |vm, host, call| {
            fold(vm, host, &call, f64::NEG_INFINITY, f64::max)
        }),
        ("min", 2, |vm, host, call| {
            fold(vm, host, &call, f64::INFINITY, f64::min)
        }),
        ("random", 0, |vm, _, _| Ok(vm.random().into())),
        ("pow", 2, |vm, host, call| {
            Ok(power(vm.number_arg(host, &call, 0)?, vm.number_arg(host, &call, 1)?).into())
        }),
        ("atan2", 2, |vm, host, call| {
            Ok(vm
                .number_arg(host, &call, 0)?
                .atan2(vm.number_arg(host, &call, 1)?)
                .into())
        }),
        ("imul", 2, |vm, host, call| {
            let (a, b) = (vm.number_arg(host, &call, 0)?, vm.number_arg(host, &call, 1)?);
            Ok(f64::from(number::to_int32(a).wrapping_mul(number::to_int32(b))).into())
        }),
        ("hypot", 2, |vm, host, call| {
            let mut values = Vec::new();
            for i in 0..call.count {
                values.push(vm.number_arg(host, &call, i)?.abs());
            }
            if values.contains(&f64::INFINITY) {
                return Ok(f64::INFINITY.into());
            }
            let largest = values.iter().fold(0.0, |a: f64, b| a.max(*b));
            let scale = if largest > 0.0 { largest } else { 1.0 };
            let sum: f64 = values.iter().map(|v| (v / scale).powi(2)).sum();
            Ok((sum.sqrt() * scale).into())
        }),
    ];
    vm.methods(math, methods);
    use std::f64::consts;
    for (name, value) in [
        ("PI", consts::PI),
        ("E", consts::E),
        ("LN2", consts::LN_2),
        ("LN10", consts::LN_10),
        ("LOG2E", consts::LOG2_E),
        ("LOG10E", consts::LOG10_E),
        ("SQRT2", consts::SQRT_2),
        ("SQRT1_2", consts::FRAC_1_SQRT_2),
    ] {
        let key = vm.heap.named(name);
        vm.heap.define(math, key, value.into(), 0);
    }
    let tag = Key::Symbol(vm.symbols.to_string_tag);
    vm.heap.define(math, tag, Value::from("Math"), HIDDEN);
    vm.set_global("Math", math.into());
}
