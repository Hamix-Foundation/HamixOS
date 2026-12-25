use crate::bits::power_of_two;

const EXPONENT_BIAS: i64 = 1023;
const MANTISSA_BITS: i64 = 52;
const SIGN: u64 = 1 << 63;
const TWO_52: f64 = f64::from_bits(0x4330_0000_0000_0000);

fn exponent(x: f64) -> i64 {
    ((x.to_bits() >> 52) & 0x7ff) as i64 - EXPONENT_BIAS
}

pub fn sqrt(x: f64) -> f64 {
    core::f64::math::sqrt(x)
}

pub fn fabs(x: f64) -> f64 {
    f64::from_bits(x.to_bits() & !SIGN)
}

pub fn copysign(x: f64, y: f64) -> f64 {
    f64::from_bits((x.to_bits() & !SIGN) | (y.to_bits() & SIGN))
}

pub fn trunc(x: f64) -> f64 {
    let e = exponent(x);
    if e >= MANTISSA_BITS {
        return x;
    }
    if e < 0 {
        return f64::from_bits(x.to_bits() & SIGN);
    }
    let fraction = (1u64 << (MANTISSA_BITS - e)) - 1;
    f64::from_bits(x.to_bits() & !fraction)
}

pub fn floor(x: f64) -> f64 {
    let t = trunc(x);
    match x < t {
        true => t - 1.0,
        false => t,
    }
}

pub fn ceil(x: f64) -> f64 {
    let t = trunc(x);
    match x > 0.0 && t != x {
        true => t + 1.0,
        false => t,
    }
}

pub fn round(x: f64) -> f64 {
    let t = trunc(x);
    match fabs(x - t) >= 0.5 {
        true => t + copysign(1.0, x),
        false => t,
    }
}

pub fn rint(x: f64) -> f64 {
    if exponent(x) >= MANTISSA_BITS {
        return x;
    }
    let magnitude = fabs(x);
    let rounded = (magnitude + TWO_52) - TWO_52;
    copysign(rounded, x)
}

pub fn fmin(x: f64, y: f64) -> f64 {
    match (x.is_nan(), y.is_nan()) {
        (true, _) => y,
        (_, true) => x,
        _ if x == y => f64::from_bits(x.to_bits() | y.to_bits()),
        _ if x < y => x,
        _ => y,
    }
}

pub fn fmax(x: f64, y: f64) -> f64 {
    match (x.is_nan(), y.is_nan()) {
        (true, _) => y,
        (_, true) => x,
        _ if x == y => f64::from_bits(x.to_bits() & y.to_bits()),
        _ if x > y => x,
        _ => y,
    }
}

pub fn fdim(x: f64, y: f64) -> f64 {
    match x.is_nan() || y.is_nan() {
        true => x + y,
        false if x > y => x - y,
        false => 0.0,
    }
}

pub fn fmod(x: f64, y: f64) -> f64 {
    let (mut ux, mut uy) = (x.to_bits(), y.to_bits());
    let mut ex = ((ux >> 52) & 0x7ff) as i64;
    let mut ey = ((uy >> 52) & 0x7ff) as i64;
    let sign = ux & SIGN;
    if uy << 1 == 0 || y.is_nan() || ex == 0x7ff {
        return f64::NAN;
    }
    if ux << 1 <= uy << 1 {
        return match ux << 1 == uy << 1 {
            true => 0.0 * x,
            false => x,
        };
    }
    ux = normalized(ux, &mut ex);
    uy = normalized(uy, &mut ey);
    while ex > ey {
        let i = ux.wrapping_sub(uy);
        if i >> 63 == 0 {
            if i == 0 {
                return 0.0 * x;
            }
            ux = i;
        }
        ux <<= 1;
        ex -= 1;
    }
    let i = ux.wrapping_sub(uy);
    if i >> 63 == 0 {
        if i == 0 {
            return 0.0 * x;
        }
        ux = i;
    }
    while ux >> 52 == 0 {
        ux <<= 1;
        ex -= 1;
    }
    if ex > 0 {
        ux -= 1 << 52;
        ux |= (ex as u64) << 52;
    } else {
        ux >>= -ex + 1;
    }
    f64::from_bits(ux | sign)
}

fn normalized(bits: u64, exponent: &mut i64) -> u64 {
    if *exponent == 0 {
        let mut i = bits << 12;
        while i >> 63 == 0 {
            *exponent -= 1;
            i <<= 1;
        }
        return bits << (-*exponent + 1);
    }
    (bits & (u64::MAX >> 12)) | (1 << 52)
}

pub fn remainder(x: f64, y: f64) -> f64 {
    if y == 0.0 || x.is_infinite() || x.is_nan() || y.is_nan() {
        return f64::NAN;
    }
    let p = fabs(y);
    let mut r = fabs(fmod(x, if p <= f64::MAX / 2.0 { p + p } else { f64::INFINITY }));
    if p < 2.0 * f64::MIN_POSITIVE {
        if r + r > p {
            r -= p;
            if r + r >= p {
                r -= p;
            }
        }
    } else {
        let half = 0.5 * p;
        if r > half {
            r -= p;
            if r >= half {
                r -= p;
            }
        }
    }
    match x < 0.0 {
        true => -r,
        false => r,
    }
}

pub fn modf(x: f64) -> (f64, f64) {
    let whole = trunc(x);
    if x.is_infinite() {
        return (copysign(0.0, x), x);
    }
    (copysign(x - whole, x), whole)
}

pub fn scalbn(x: f64, n: i32) -> f64 {
    let mut y = x;
    let mut n = n;
    if n > 1023 {
        y *= power_of_two(1023);
        n -= 1023;
        if n > 1023 {
            y *= power_of_two(1023);
            n = (n - 1023).min(1023);
        }
    } else if n < -1022 {
        let step = power_of_two(-1022) * power_of_two(53);
        y *= step;
        n += 1022 - 53;
        if n < -1022 {
            y *= step;
            n = (n + 1022 - 53).max(-1022);
        }
    }
    y * power_of_two(n)
}

pub fn ldexp(x: f64, n: i32) -> f64 {
    scalbn(x, n)
}

pub fn frexp(x: f64) -> (f64, i32) {
    let bits = x.to_bits();
    let e = ((bits >> 52) & 0x7ff) as i32;
    if e == 0 {
        if x == 0.0 {
            return (x, 0);
        }
        let (m, k) = frexp(x * power_of_two(64));
        return (m, k - 64);
    }
    if e == 0x7ff {
        return (x, 0);
    }
    let mantissa = f64::from_bits((bits & !(0x7ffu64 << 52)) | (0x3feu64 << 52));
    (mantissa, e - 0x3fe)
}

pub fn ilogb(x: f64) -> i32 {
    let bits = x.to_bits();
    let e = ((bits >> 52) & 0x7ff) as i32;
    match e {
        0 if bits << 1 == 0 => crate::ILOGB_ZERO,
        0 => {
            let mut i = bits << 12;
            let mut k = -1023;
            while i >> 63 == 0 {
                k -= 1;
                i <<= 1;
            }
            k
        }
        0x7ff if bits << 12 != 0 => crate::ILOGB_NAN,
        0x7ff => i32::MAX,
        _ => e - 1023,
    }
}

pub fn logb(x: f64) -> f64 {
    if x.is_infinite() {
        return x * x;
    }
    if x == 0.0 {
        return -1.0 / (x * x);
    }
    if x.is_nan() {
        return x;
    }
    f64::from(ilogb(x))
}

pub fn nextafter(x: f64, y: f64) -> f64 {
    if x.is_nan() || y.is_nan() {
        return x + y;
    }
    if x == y {
        return y;
    }
    if x == 0.0 {
        return copysign(f64::from_bits(1), y);
    }
    let bits = x.to_bits();
    let away = (y > x) == (x > 0.0);
    f64::from_bits(if away { bits + 1 } else { bits - 1 })
}
