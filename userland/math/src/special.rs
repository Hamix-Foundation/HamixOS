use crate::bits::{two_product, two_sum};
use crate::pow::{exp_extended, log_extended};
use crate::{exp, floor, log, log1p};

const FRAC_2_SQRT_PI: f64 = core::f64::consts::FRAC_2_SQRT_PI;
const FRAC_2_SQRT_PI_LOW: f64 = 1.533545961316588e-17;
const SQRT_PI: f64 = 1.772_453_850_905_516;
const SERIES_LIMIT: f64 = 0.75;
const ERF_SATURATION: f64 = 6.0;
const ERFC_UNDERFLOW: f64 = 27.3;
const MAX_TERMS: usize = 100;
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

fn erfc_near_zero(x: f64) -> f64 {
    let square = x * x;
    let mut power = x;
    let mut tail = 0.0;
    for n in 1..MAX_TERMS {
        let n = n as f64;
        power *= -square / n;
        let term = power / (2.0 * n + 1.0);
        tail += term;
        if term.abs() <= x.abs() * f64::EPSILON * 0.125 {
            break;
        }
    }
    let (leading, error) = multiply((FRAC_2_SQRT_PI, FRAC_2_SQRT_PI_LOW), (x, 0.0));
    let (rest, lost) = two_sum(1.0, -leading);
    rest + (lost - error - FRAC_2_SQRT_PI * tail)
}

const FRACTION_LEVELS: f64 = 24.0;
const FRACTION_LEVELS_BY_SQUARE: f64 = 400.0;

fn erfc_continued_fraction(x: f64) -> f64 {
    let levels = (FRACTION_LEVELS + FRACTION_LEVELS_BY_SQUARE / (x * x)) as u32;
    let f = (1..=levels).rev().fold(x, |tail, k| x + f64::from(k) * 0.5 / tail);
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
        _ if x <= -SERIES_LIMIT => 1.0 - erf(x),
        _ if x < SERIES_LIMIT => erfc_near_zero(x),
        _ if x >= ERFC_UNDERFLOW => 0.0,
        _ => erfc_continued_fraction(x),
    }
}

const HALF_LN_2PI: (f64, f64) = (0.918_938_533_204_672_8, -3.878_294_158_067_241_4e-17);
const LN_2: (f64, f64) = (6.931_471_803_691_238e-1, 1.908_214_929_270_587_7e-10);
const ONE_MINUS_EULER: f64 = 0.422_784_335_098_467_13;
const GAMMA_OVERFLOW: f64 = 171.624_376_956_302_7;
const GAMMA_UNDERFLOW: f64 = -190.0;
const TINY_ARGUMENT: f64 = 1e-17;
const EXACT_FACTORIALS: usize = 23;
const STIRLING_FROM: f64 = 12.0;
const STIRLING_ONLY_FIRST_TERM: f64 = 1e17;
const NEAR_ROOT: f64 = 0.25;
const RESCALE_ABOVE: f64 = 1e150;
const RESCALE_BINADES: i32 = 512;

const STIRLING: [f64; 8] = [
    1.0 / 12.0,
    -1.0 / 360.0,
    1.0 / 1260.0,
    -1.0 / 1680.0,
    1.0 / 1188.0,
    -691.0 / 360_360.0,
    1.0 / 156.0,
    -3617.0 / 122_400.0,
];

const ZETA_MINUS_ONE: [f64; 27] = [
    0.644_934_066_848_226_4,
    0.202_056_903_159_594_3,
    0.082_323_233_711_138_19,
    0.036_927_755_143_369_93,
    0.017_343_061_984_449_14,
    0.008_349_277_381_922_827,
    0.004_077_356_197_944_34,
    0.002_008_392_826_082_214_3,
    0.000_994_575_127_818_085_3,
    0.000_494_188_604_119_464_5,
    0.000_246_086_553_308_048_3,
    0.000_122_713_347_578_489_15,
    6.124_813_505_870_483e-5,
    3.058_823_630_702_049e-5,
    1.528_225_940_865_187e-5,
    7.637_197_637_899_763e-6,
    3.817_293_264_999_84e-6,
    1.908_212_716_553_939e-6,
    9.539_620_338_727_962e-7,
    4.769_329_867_878_064e-7,
    2.384_505_027_277_33e-7,
    1.192_199_259_653_110_6e-7,
    5.960_818_905_125_948e-8,
    2.980_350_351_465_228e-8,
    1.490_155_482_836_504_3e-8,
    7.450_711_789_835_43e-9,
    3.725_334_024_788_457e-9,
];

fn is_integer(x: f64) -> bool {
    floor(x) == x
}

fn factorial(n: usize) -> f64 {
    (1..n).fold(1.0, |acc, k| acc * k as f64)
}

fn multiply((a, a_low): (f64, f64), (b, b_low): (f64, f64)) -> (f64, f64) {
    let (product, error) = two_product(a, b);
    two_sum(product, error + a * b_low + a_low * b)
}

fn add((a, a_low): (f64, f64), (b, b_low): (f64, f64)) -> (f64, f64) {
    let (sum, error) = two_sum(a, b);
    two_sum(sum, error + a_low + b_low)
}

fn ln_of_pair((high, low): (f64, f64)) -> (f64, f64) {
    let (ln, ln_low) = log_extended(high);
    (ln, ln_low + low / high)
}

fn stirling((y, y_low): (f64, f64)) -> (f64, f64) {
    let (ln, ln_low) = ln_of_pair((y, y_low));
    let (product, product_low) = two_product(y - 0.5, ln);
    let power = add((product, product_low + (y - 0.5) * ln_low + y_low * ln), (-y, -y_low));
    let inverse = 1.0 / y;
    let square = inverse * inverse;
    let series = STIRLING.iter().rev().fold(0.0, |sum, &c| sum * square + c) * inverse;
    add(add(power, HALF_LN_2PI), (series, 0.0))
}

fn ln_gamma_extended(x: f64) -> ((f64, f64), i32) {
    let mut at = (x, 0.0);
    let mut product = (1.0, 0.0);
    let mut binades = 0;
    let mut step = 0.0;
    while at.0 < STIRLING_FROM {
        product = multiply(product, at);
        if product.0.abs() > RESCALE_ABOVE {
            let down = crate::scalbn(1.0, -RESCALE_BINADES);
            product = (product.0 * down, product.1 * down);
            binades += RESCALE_BINADES;
        }
        step += 1.0;
        at = two_sum(x, step);
    }
    let sign = if product.0 < 0.0 { -1 } else { 1 };
    let (ln, ln_low) = ln_of_pair((product.0 * f64::from(sign), product.1 * f64::from(sign)));
    let scale = f64::from(binades);
    let shifted = add((ln, ln_low), (scale * LN_2.0, scale * LN_2.1));
    (add(stirling(at), (-shifted.0, -shifted.1)), sign)
}

fn ln_gamma_above_two(z: f64) -> f64 {
    let tail = ZETA_MINUS_ONE.iter().enumerate().rev().fold(0.0, |sum, (i, &zeta)| {
        let k = (i + 2) as f64;
        let sign = if i % 2 == 0 { 1.0 } else { -1.0 };
        sum * z + sign * zeta / k
    });
    z * (ONE_MINUS_EULER + z * tail)
}

pub fn tgamma(x: f64) -> f64 {
    if x.is_nan() || x == f64::INFINITY {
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
        let is_negative = floor(x) % 2.0 != 0.0;
        return if is_negative { -0.0 } else { 0.0 };
    }
    if x.abs() < TINY_ARGUMENT {
        return 1.0 / x;
    }
    let ((high, low), sign) = ln_gamma_extended(x);
    f64::from(sign) * exp_extended(high, low)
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
    if x.abs() < TINY_ARGUMENT {
        return (-log(x.abs()), if x < 0.0 { -1 } else { 1 });
    }
    if (x - 2.0).abs() < NEAR_ROOT {
        return (ln_gamma_above_two(x - 2.0), 1);
    }
    if (x - 1.0).abs() < NEAR_ROOT {
        return (ln_gamma_above_two(x - 1.0) - log1p(x - 1.0), 1);
    }
    if x >= STIRLING_ONLY_FIRST_TERM {
        return (x * (log(x) - 1.0), 1);
    }
    if x <= -STIRLING_ONLY_FIRST_TERM {
        return (f64::INFINITY, 1);
    }
    let ((high, _), sign) = match x < GAMMA_UNDERFLOW {
        true => {
            let ((high, low), _) = ln_gamma_extended(-x);
            let phase = (x - 2.0 * floor(x * 0.5)) * core::f64::consts::PI;
            let sine = crate::sin(phase);
            let sign = if sine < 0.0 { -1 } else { 1 };
            let reflected = log(core::f64::consts::PI / (sine.abs() * -x));
            ((reflected - high - low, 0.0), sign)
        }
        false => ln_gamma_extended(x),
    };
    (high, sign)
}

pub fn lgamma(x: f64) -> f64 {
    lgamma_r(x).0
}
