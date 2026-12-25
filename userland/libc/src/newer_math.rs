use core::cmp::Ordering;
use core::ffi::c_longlong;

use hxmath as m;

const PI: f64 = core::f64::consts::PI;
const LN_2: f64 = core::f64::consts::LN_2;
const LN_10: f64 = core::f64::consts::LN_10;

fn less_one(x: f64, scale: f64, whole: impl FnOnce(f64) -> f64) -> f64 {
    match m::fabs(x) < 1.0 {
        true => m::expm1(x * scale),
        false => whole(x) - 1.0,
    }
}

fn of_one_more(x: f64, scale: f64, whole: impl FnOnce(f64) -> f64) -> f64 {
    match x >= 1.0 {
        true => whole(x + 1.0),
        false => m::log1p(x) / scale,
    }
}

fn is_odd(n: c_longlong) -> bool {
    n & 1 != 0
}

fn whole_power(x: f64, n: c_longlong) -> f64 {
    let size = m::pow(m::fabs(x), n as f64);
    match x.is_sign_negative() && is_odd(n) {
        true => -size,
        false => size,
    }
}

fn compound(x: f64, n: c_longlong) -> f64 {
    let base = 1.0 + x;
    match n {
        0 => 1.0,
        _ if x < -1.0 || x.is_nan() => f64::NAN,
        _ if base - 1.0 == x => m::pow(base, n as f64),
        _ => m::exp(n as f64 * m::log1p(x)),
    }
}

fn positive_power(x: f64, y: f64) -> f64 {
    let undefined = x < 0.0
        || x.is_nan()
        || y.is_nan()
        || (y == 0.0 && (x == 0.0 || x.is_infinite()))
        || (x == 1.0 && y.is_infinite());
    match undefined {
        true => f64::NAN,
        false => m::pow(m::fabs(x), y),
    }
}

fn root(x: f64, n: c_longlong) -> f64 {
    if n == 0 || (x < 0.0 && !is_odd(n)) {
        return f64::NAN;
    }
    let size = m::fabs(x);
    let degree = n as f64;
    let rough = m::pow(size, 1.0 / degree);
    let slope = degree * m::pow(rough, degree - 1.0);
    let step = (m::pow(rough, degree) - size) / slope;
    let refined = if step.is_finite() { rough - step } else { rough };
    match x.is_sign_negative() && is_odd(n) {
        true => -refined,
        false => refined,
    }
}

fn by_magnitude(x: f64, y: f64, wanted: Ordering, tie: impl FnOnce(f64, f64) -> f64) -> f64 {
    match m::fabs(x).partial_cmp(&m::fabs(y)) {
        Some(order) if order == wanted => x,
        Some(Ordering::Equal) | None => tie(x, y),
        Some(_) => y,
    }
}

macro_rules! unary {
    ($($name:ident $single:ident = $body:expr;)*) => { $(
        #[unsafe(no_mangle)]
        pub extern "C" fn $name(x: f64) -> f64 {
            $body(x)
        }

        #[unsafe(no_mangle)]
        pub extern "C" fn $single(x: f32) -> f32 {
            $name(f64::from(x)) as f32
        }
    )* };
}

macro_rules! binary {
    ($($name:ident $single:ident = $body:expr;)*) => { $(
        #[unsafe(no_mangle)]
        pub extern "C" fn $name(x: f64, y: f64) -> f64 {
            $body(x, y)
        }

        #[unsafe(no_mangle)]
        pub extern "C" fn $single(x: f32, y: f32) -> f32 {
            $name(f64::from(x), f64::from(y)) as f32
        }
    )* };
}

macro_rules! whole {
    ($($name:ident $single:ident = $body:expr;)*) => { $(
        #[unsafe(no_mangle)]
        pub extern "C" fn $name(x: f64, n: c_longlong) -> f64 {
            $body(x, n)
        }

        #[unsafe(no_mangle)]
        pub extern "C" fn $single(x: f32, n: c_longlong) -> f32 {
            $name(f64::from(x), n) as f32
        }
    )* };
}

unary! {
    acospi acospif = |x| m::acos(x) / PI;
    asinpi asinpif = |x| m::asin(x) / PI;
    atanpi atanpif = |x| m::atan(x) / PI;
    exp2m1 exp2m1f = |x| less_one(x, LN_2, m::exp2);
    exp10m1 exp10m1f = |x| less_one(x, LN_10, |x| crate::math::exp10(x));
    log2p1 log2p1f = |x| of_one_more(x, LN_2, m::log2);
    log10p1 log10p1f = |x| of_one_more(x, LN_10, m::log10);
    logp1 logp1f = m::log1p;
    rsqrt rsqrtf = |x| 1.0 / m::sqrt(x);
}

binary! {
    atan2pi atan2pif = |y, x| m::atan2(y, x) / PI;
    powr powrf = positive_power;
    fmaximum_mag fmaximum_magf = |x, y| by_magnitude(x, y, Ordering::Greater, |x, y| crate::math::fmaximum(x, y));
    fminimum_mag fminimum_magf = |x, y| by_magnitude(x, y, Ordering::Less, |x, y| crate::math::fminimum(x, y));
    fmaximum_mag_num fmaximum_mag_numf = |x, y| by_magnitude(x, y, Ordering::Greater, |x, y| crate::math::fmaximum_num(x, y));
    fminimum_mag_num fminimum_mag_numf = |x, y| by_magnitude(x, y, Ordering::Less, |x, y| crate::math::fminimum_num(x, y));
}

whole! {
    compoundn compoundnf = compound;
    pown pownf = whole_power;
    rootn rootnf = root;
}
