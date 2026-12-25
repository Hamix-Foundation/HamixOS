use crate::{exp, floor, log, pow, sin};

const FRAC_2_SQRT_PI: f64 = core::f64::consts::FRAC_2_SQRT_PI;
const SQRT_PI: f64 = 1.772_453_850_905_516;
const PI: f64 = core::f64::consts::PI;
const SERIES_LIMIT: f64 = 1.0;
const ERF_SATURATION: f64 = 6.0;
const ERFC_UNDERFLOW: f64 = 27.3;
const MAX_TERMS: usize = 10_000;
const SPLIT: f64 = 134_217_729.0;

const UNDERFLOW_SHIFT: f64 = 700.0;

fn exp_minus_square_shifted(x: f64, shift: f64) -> f64 {
    let scaled = x * SPLIT;
    let high = scaled - (scaled - x);
    let low = x - high;
    exp(shift - high * high) * exp(-low * (x + high))
}

fn exp_minus_square(x: f64) -> f64 {
    exp_minus_square_shifted(x, 0.0)
}

fn erf_series(x: f64) -> f64 {
    let double_square = 2.0 * x * x;
    let mut term = x;
    let mut sum = x;
    let mut n = 0.0;
    for _ in 0..MAX_TERMS {
        n += 1.0;
        term *= double_square / (2.0 * n + 1.0);
        sum += term;
        if term.abs() <= sum.abs() * f64::EPSILON * 0.25 {
            break;
        }
    }
    FRAC_2_SQRT_PI * exp_minus_square(x) * sum
}

fn erfc_continued_fraction(x: f64) -> f64 {
    const TINY: f64 = 1e-300;
    let mut f = x;
    let mut c = x;
    let mut d = 0.0;
    for k in 1..MAX_TERMS {
        let a = k as f64 * 0.5;
        d = x + a * d;
        if d == 0.0 {
            d = TINY;
        }
        c = x + a / c;
        if c == 0.0 {
            c = TINY;
        }
        d = 1.0 / d;
        let delta = c * d;
        f *= delta;
        if (delta - 1.0).abs() <= f64::EPSILON * 0.5 {
            break;
        }
    }
    match x * x > UNDERFLOW_SHIFT {
        true => exp_minus_square_shifted(x, UNDERFLOW_SHIFT) / (SQRT_PI * f) * exp(-UNDERFLOW_SHIFT),
        false => exp_minus_square(x) / (SQRT_PI * f),
    }
}

pub fn erf(x: f64) -> f64 {
    match x {
        _ if x.is_nan() => x,
        _ if x.abs() < SERIES_LIMIT => erf_series(x),
        _ if x.abs() >= ERF_SATURATION => 1.0f64.copysign(x),
        _ => (1.0 - erfc_continued_fraction(x.abs())).copysign(x),
    }
}

pub fn erfc(x: f64) -> f64 {
    match x {
        _ if x.is_nan() => x,
        _ if x < -ERF_SATURATION => 2.0,
        _ if x < SERIES_LIMIT => 1.0 - erf(x),
        _ if x >= ERFC_UNDERFLOW => 0.0,
        _ => erfc_continued_fraction(x),
    }
}

const LANCZOS_G: f64 = 7.0;
const LANCZOS: [f64; 9] = [
    0.999_999_999_999_809_9,
    676.520_368_121_885_1,
    -1_259.139_216_722_402_8,
    771.323_428_777_653_1,
    -176.615_029_162_140_6,
    12.507_343_278_686_905,
    -0.138_571_095_265_720_12,
    9.984_369_578_019_572e-6,
    1.505_632_735_149_311_6e-7,
];
const LN_SQRT_2PI: f64 = 0.918_938_533_204_672_8;
const SQRT_2PI: f64 = 2.506_628_274_631_000_7;
const GAMMA_OVERFLOW: f64 = 171.624_376_956_302_7;
const GAMMA_UNDERFLOW: f64 = -190.0;
const TINY_ARGUMENT: f64 = 1e-17;
const EXACT_FACTORIALS: usize = 23;

fn lanczos_sum(z: f64) -> f64 {
    LANCZOS[1..]
        .iter()
        .enumerate()
        .fold(LANCZOS[0], |acc, (i, &c)| acc + c / (z + i as f64 + 1.0))
}

fn is_integer(x: f64) -> bool {
    floor(x) == x
}

fn sin_pi(x: f64) -> f64 {
    if x < 0.0 {
        return -sin_pi(-x);
    }
    let reduced = x - 2.0 * floor(x * 0.5);
    let (r, sign) = match reduced {
        r if r > 1.0 => (r - 1.0, -1.0),
        r => (r, 1.0),
    };
    let r = if r > 0.5 { 1.0 - r } else { r };
    sign * sin(PI * r)
}

fn factorial(n: usize) -> f64 {
    (1..n).fold(1.0, |acc, k| acc * k as f64)
}

pub fn tgamma(x: f64) -> f64 {
    if x.is_nan() {
        return x;
    }
    if x == f64::INFINITY {
        return x;
    }
    if x == 0.0 {
        return f64::INFINITY.copysign(x);
    }
    if x < 0.0 && is_integer(x) || x == f64::NEG_INFINITY {
        return f64::NAN;
    }
    if x > 0.0 && is_integer(x) && x < EXACT_FACTORIALS as f64 {
        return factorial(x as usize);
    }
    if x >= GAMMA_OVERFLOW {
        return f64::INFINITY;
    }
    if x < GAMMA_UNDERFLOW {
        return 0.0f64.copysign(sin_pi(x));
    }
    if x < 0.5 {
        let (front, half_power) = lanczos_parts(1.0 - x);
        return PI / (sin_pi(x) * front) / half_power;
    }
    let (front, half_power) = lanczos_parts(x);
    front * half_power
}

fn lanczos_parts(x: f64) -> (f64, f64) {
    let z = x - 1.0;
    let t = z + LANCZOS_G + 0.5;
    let half_power = pow(t, (z + 0.5) * 0.5);
    (SQRT_2PI * lanczos_sum(z) * (half_power * exp(-t)), half_power)
}

pub fn lgamma_r(x: f64) -> (f64, i32) {
    if x.is_nan() {
        return (x, 1);
    }
    if x.is_infinite() {
        return (f64::INFINITY, 1);
    }
    if x <= 0.0 && is_integer(x) {
        return (f64::INFINITY, if x.is_sign_negative() { -1 } else { 1 });
    }
    if x == 1.0 || x == 2.0 {
        return (0.0, 1);
    }
    if x.abs() < TINY_ARGUMENT {
        return (-log(x.abs()), if x < 0.0 { -1 } else { 1 });
    }
    if x < 0.5 {
        let s = sin_pi(x);
        let (rest, _) = lgamma_r(1.0 - x);
        let sign = if s < 0.0 { -1 } else { 1 };
        return (log(PI / s.abs()) - rest, sign);
    }
    if x > 0.0 && x < GAMMA_OVERFLOW * 0.5 {
        let g = tgamma(x);
        if g.is_finite() && g > 0.0 && !(0.75..=2.5).contains(&x) {
            return (log(g), 1);
        }
    }
    let z = x - 1.0;
    let t = z + LANCZOS_G + 0.5;
    (LN_SQRT_2PI + log(lanczos_sum(z)) + (z + 0.5) * log(t) - t, 1)
}

pub fn lgamma(x: f64) -> f64 {
    lgamma_r(x).0
}
