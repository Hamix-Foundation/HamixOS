use crate::bits::{magnitude_high, negative, power_of_two};
use crate::exp::{exp, expm1};
use crate::log::{log, log1p};
use crate::round::{fabs, sqrt};

const LN2: f64 = core::f64::consts::LN_2;
const EXPONENT_SCALE: i32 = 2043;
const SCALED_LN2: f64 = f64::from_bits(0x4096_2066_151a_dd8b);
const BELOW_ONE: u32 = 0x3ff0_0000 - (26 << 20);
const LOG_MAX: u32 = 0x4086_2e42;

fn exp_scaled(x: f64, sign: f64) -> f64 {
    let scale = power_of_two(EXPONENT_SCALE / 2);
    exp(x - SCALED_LN2) * (sign * scale) * scale
}

pub fn sinh(x: f64) -> f64 {
    let h = if negative(x) { -0.5 } else { 0.5 };
    let a = fabs(x);
    let w = magnitude_high(x);
    if w < LOG_MAX {
        let t = expm1(a);
        if w < 0x3ff0_0000 {
            if w < BELOW_ONE {
                return x;
            }
            return h * (2.0 * t - t * t / (t + 1.0));
        }
        return h * (t + t / (t + 1.0));
    }
    if x.is_nan() {
        return x;
    }
    exp_scaled(a, 2.0 * h)
}

pub fn cosh(x: f64) -> f64 {
    let a = fabs(x);
    let w = magnitude_high(x);
    if w < 0x3fe6_2e42 {
        if w < BELOW_ONE {
            return 1.0;
        }
        let t = expm1(a);
        return 1.0 + t * t / (2.0 * (1.0 + t));
    }
    if w < LOG_MAX {
        let t = exp(a);
        return 0.5 * (t + 1.0 / t);
    }
    if x.is_nan() {
        return x * x;
    }
    exp_scaled(a, 1.0)
}

pub fn tanh(x: f64) -> f64 {
    let a = fabs(x);
    let w = magnitude_high(x);
    let t = if w > 0x3fe1_93ea {
        if x.is_nan() {
            return x;
        }
        match w > 0x4034_0000 {
            true => 1.0,
            false => 1.0 - 2.0 / (expm1(2.0 * a) + 2.0),
        }
    } else if w > 0x3fd0_58ae {
        let t = expm1(2.0 * a);
        t / (t + 2.0)
    } else if w >= 0x0010_0000 {
        let t = expm1(-2.0 * a);
        -t / (t + 2.0)
    } else {
        a
    };
    if negative(x) { -t } else { t }
}

fn biased_exponent(x: f64) -> u32 {
    ((x.to_bits() >> 52) & 0x7ff) as u32
}

pub fn asinh(x: f64) -> f64 {
    let e = biased_exponent(x);
    let a = fabs(x);
    let y = if e >= 0x3ff + 26 {
        log(a) + LN2
    } else if e > 0x3ff {
        log(2.0 * a + 1.0 / (sqrt(a * a + 1.0) + a))
    } else if e >= 0x3ff - 26 {
        log1p(a + a * a / (sqrt(a * a + 1.0) + 1.0))
    } else {
        a
    };
    if negative(x) { -y } else { y }
}

pub fn acosh(x: f64) -> f64 {
    if negative(x) && !x.is_nan() {
        return f64::NAN;
    }
    let e = biased_exponent(x);
    if e < 0x3ff + 1 {
        let t = x - 1.0;
        return log1p(t + sqrt(t * t + 2.0 * t));
    }
    if e < 0x3ff + 26 {
        return log(2.0 * x - 1.0 / (x + sqrt(x * x - 1.0)));
    }
    log(x) + LN2
}

pub fn atanh(x: f64) -> f64 {
    let e = biased_exponent(x);
    let a = fabs(x);
    let y = if e < 0x3ff - 1 {
        match e < 0x3ff - 32 {
            true => a,
            false => 0.5 * log1p(2.0 * a + 2.0 * a * a / (1.0 - a)),
        }
    } else {
        0.5 * log1p(2.0 * (a / (1.0 - a)))
    };
    if negative(x) { -y } else { y }
}
