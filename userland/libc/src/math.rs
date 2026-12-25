use core::ffi::{c_char, c_int, c_long, c_longlong};

use hxmath as m;

#[unsafe(no_mangle)]
pub extern "C" fn acos(x: f64) -> f64 {
    m::acos(x)
}

#[unsafe(no_mangle)]
pub extern "C" fn acosf(x: f32) -> f32 {
    m::acos(f64::from(x)) as f32
}

#[unsafe(no_mangle)]
pub extern "C" fn asin(x: f64) -> f64 {
    m::asin(x)
}

#[unsafe(no_mangle)]
pub extern "C" fn asinf(x: f32) -> f32 {
    m::asin(f64::from(x)) as f32
}

#[unsafe(no_mangle)]
pub extern "C" fn atan(x: f64) -> f64 {
    m::atan(x)
}

#[unsafe(no_mangle)]
pub extern "C" fn atanf(x: f32) -> f32 {
    m::atan(f64::from(x)) as f32
}

#[unsafe(no_mangle)]
pub extern "C" fn cos(x: f64) -> f64 {
    m::cos(x)
}

#[unsafe(no_mangle)]
pub extern "C" fn cosf(x: f32) -> f32 {
    m::cos(f64::from(x)) as f32
}

#[unsafe(no_mangle)]
pub extern "C" fn sin(x: f64) -> f64 {
    m::sin(x)
}

#[unsafe(no_mangle)]
pub extern "C" fn sinf(x: f32) -> f32 {
    m::sin(f64::from(x)) as f32
}

#[unsafe(no_mangle)]
pub extern "C" fn tan(x: f64) -> f64 {
    m::tan(x)
}

#[unsafe(no_mangle)]
pub extern "C" fn tanf(x: f32) -> f32 {
    m::tan(f64::from(x)) as f32
}

#[unsafe(no_mangle)]
pub extern "C" fn sinh(x: f64) -> f64 {
    m::sinh(x)
}

#[unsafe(no_mangle)]
pub extern "C" fn sinhf(x: f32) -> f32 {
    m::sinh(f64::from(x)) as f32
}

#[unsafe(no_mangle)]
pub extern "C" fn cosh(x: f64) -> f64 {
    m::cosh(x)
}

#[unsafe(no_mangle)]
pub extern "C" fn coshf(x: f32) -> f32 {
    m::cosh(f64::from(x)) as f32
}

#[unsafe(no_mangle)]
pub extern "C" fn tanh(x: f64) -> f64 {
    m::tanh(x)
}

#[unsafe(no_mangle)]
pub extern "C" fn tanhf(x: f32) -> f32 {
    m::tanh(f64::from(x)) as f32
}

#[unsafe(no_mangle)]
pub extern "C" fn asinh(x: f64) -> f64 {
    m::asinh(x)
}

#[unsafe(no_mangle)]
pub extern "C" fn asinhf(x: f32) -> f32 {
    m::asinh(f64::from(x)) as f32
}

#[unsafe(no_mangle)]
pub extern "C" fn acosh(x: f64) -> f64 {
    m::acosh(x)
}

#[unsafe(no_mangle)]
pub extern "C" fn acoshf(x: f32) -> f32 {
    m::acosh(f64::from(x)) as f32
}

#[unsafe(no_mangle)]
pub extern "C" fn atanh(x: f64) -> f64 {
    m::atanh(x)
}

#[unsafe(no_mangle)]
pub extern "C" fn atanhf(x: f32) -> f32 {
    m::atanh(f64::from(x)) as f32
}

#[unsafe(no_mangle)]
pub extern "C" fn exp(x: f64) -> f64 {
    m::exp(x)
}

#[unsafe(no_mangle)]
pub extern "C" fn expf(x: f32) -> f32 {
    m::exp(f64::from(x)) as f32
}

#[unsafe(no_mangle)]
pub extern "C" fn exp2(x: f64) -> f64 {
    m::exp2(x)
}

#[unsafe(no_mangle)]
pub extern "C" fn exp2f(x: f32) -> f32 {
    m::exp2(f64::from(x)) as f32
}

#[unsafe(no_mangle)]
pub extern "C" fn expm1(x: f64) -> f64 {
    m::expm1(x)
}

#[unsafe(no_mangle)]
pub extern "C" fn expm1f(x: f32) -> f32 {
    m::expm1(f64::from(x)) as f32
}

#[unsafe(no_mangle)]
pub extern "C" fn log(x: f64) -> f64 {
    m::log(x)
}

#[unsafe(no_mangle)]
pub extern "C" fn logf(x: f32) -> f32 {
    m::log(f64::from(x)) as f32
}

#[unsafe(no_mangle)]
pub extern "C" fn log2(x: f64) -> f64 {
    m::log2(x)
}

#[unsafe(no_mangle)]
pub extern "C" fn log2f(x: f32) -> f32 {
    m::log2(f64::from(x)) as f32
}

#[unsafe(no_mangle)]
pub extern "C" fn log10(x: f64) -> f64 {
    m::log10(x)
}

#[unsafe(no_mangle)]
pub extern "C" fn log10f(x: f32) -> f32 {
    m::log10(f64::from(x)) as f32
}

#[unsafe(no_mangle)]
pub extern "C" fn log1p(x: f64) -> f64 {
    m::log1p(x)
}

#[unsafe(no_mangle)]
pub extern "C" fn log1pf(x: f32) -> f32 {
    m::log1p(f64::from(x)) as f32
}

#[unsafe(no_mangle)]
pub extern "C" fn logb(x: f64) -> f64 {
    m::logb(x)
}

#[unsafe(no_mangle)]
pub extern "C" fn logbf(x: f32) -> f32 {
    m::logb(f64::from(x)) as f32
}

#[unsafe(no_mangle)]
pub extern "C" fn sqrt(x: f64) -> f64 {
    m::sqrt(x)
}

#[unsafe(no_mangle)]
pub extern "C" fn sqrtf(x: f32) -> f32 {
    m::sqrt(f64::from(x)) as f32
}

#[unsafe(no_mangle)]
pub extern "C" fn cbrt(x: f64) -> f64 {
    m::cbrt(x)
}

#[unsafe(no_mangle)]
pub extern "C" fn cbrtf(x: f32) -> f32 {
    m::cbrt(f64::from(x)) as f32
}

#[unsafe(no_mangle)]
pub extern "C" fn fabs(x: f64) -> f64 {
    m::fabs(x)
}

#[unsafe(no_mangle)]
pub extern "C" fn fabsf(x: f32) -> f32 {
    m::fabs(f64::from(x)) as f32
}

#[unsafe(no_mangle)]
pub extern "C" fn ceil(x: f64) -> f64 {
    m::ceil(x)
}

#[unsafe(no_mangle)]
pub extern "C" fn ceilf(x: f32) -> f32 {
    m::ceil(f64::from(x)) as f32
}

#[unsafe(no_mangle)]
pub extern "C" fn floor(x: f64) -> f64 {
    m::floor(x)
}

#[unsafe(no_mangle)]
pub extern "C" fn floorf(x: f32) -> f32 {
    m::floor(f64::from(x)) as f32
}

#[unsafe(no_mangle)]
pub extern "C" fn trunc(x: f64) -> f64 {
    m::trunc(x)
}

#[unsafe(no_mangle)]
pub extern "C" fn truncf(x: f32) -> f32 {
    m::trunc(f64::from(x)) as f32
}

#[unsafe(no_mangle)]
pub extern "C" fn round(x: f64) -> f64 {
    m::round(x)
}

#[unsafe(no_mangle)]
pub extern "C" fn roundf(x: f32) -> f32 {
    m::round(f64::from(x)) as f32
}

#[unsafe(no_mangle)]
pub extern "C" fn rint(x: f64) -> f64 {
    m::rint(x)
}

#[unsafe(no_mangle)]
pub extern "C" fn rintf(x: f32) -> f32 {
    m::rint(f64::from(x)) as f32
}

#[unsafe(no_mangle)]
pub extern "C" fn atan2(x: f64, y: f64) -> f64 {
    m::atan2(x, y)
}

#[unsafe(no_mangle)]
pub extern "C" fn atan2f(x: f32, y: f32) -> f32 {
    m::atan2(f64::from(x), f64::from(y)) as f32
}

#[unsafe(no_mangle)]
pub extern "C" fn pow(x: f64, y: f64) -> f64 {
    m::pow(x, y)
}

#[unsafe(no_mangle)]
pub extern "C" fn powf(x: f32, y: f32) -> f32 {
    m::pow(f64::from(x), f64::from(y)) as f32
}

#[unsafe(no_mangle)]
pub extern "C" fn hypot(x: f64, y: f64) -> f64 {
    m::hypot(x, y)
}

#[unsafe(no_mangle)]
pub extern "C" fn hypotf(x: f32, y: f32) -> f32 {
    m::hypot(f64::from(x), f64::from(y)) as f32
}

#[unsafe(no_mangle)]
pub extern "C" fn fmod(x: f64, y: f64) -> f64 {
    m::fmod(x, y)
}

#[unsafe(no_mangle)]
pub extern "C" fn fmodf(x: f32, y: f32) -> f32 {
    m::fmod(f64::from(x), f64::from(y)) as f32
}

#[unsafe(no_mangle)]
pub extern "C" fn remainder(x: f64, y: f64) -> f64 {
    m::remainder(x, y)
}

#[unsafe(no_mangle)]
pub extern "C" fn remainderf(x: f32, y: f32) -> f32 {
    m::remainder(f64::from(x), f64::from(y)) as f32
}

#[unsafe(no_mangle)]
pub extern "C" fn fmin(x: f64, y: f64) -> f64 {
    m::fmin(x, y)
}

#[unsafe(no_mangle)]
pub extern "C" fn fminf(x: f32, y: f32) -> f32 {
    m::fmin(f64::from(x), f64::from(y)) as f32
}

#[unsafe(no_mangle)]
pub extern "C" fn fmax(x: f64, y: f64) -> f64 {
    m::fmax(x, y)
}

#[unsafe(no_mangle)]
pub extern "C" fn fmaxf(x: f32, y: f32) -> f32 {
    m::fmax(f64::from(x), f64::from(y)) as f32
}

#[unsafe(no_mangle)]
pub extern "C" fn fdim(x: f64, y: f64) -> f64 {
    m::fdim(x, y)
}

#[unsafe(no_mangle)]
pub extern "C" fn fdimf(x: f32, y: f32) -> f32 {
    m::fdim(f64::from(x), f64::from(y)) as f32
}

#[unsafe(no_mangle)]
pub extern "C" fn copysign(x: f64, y: f64) -> f64 {
    m::copysign(x, y)
}

#[unsafe(no_mangle)]
pub extern "C" fn copysignf(x: f32, y: f32) -> f32 {
    m::copysign(f64::from(x), f64::from(y)) as f32
}

#[unsafe(no_mangle)]
pub extern "C" fn nextafter(x: f64, y: f64) -> f64 {
    m::nextafter(x, y)
}

#[unsafe(no_mangle)]
pub extern "C" fn nextafterf(x: f32, y: f32) -> f32 {
    m::nextafter(f64::from(x), f64::from(y)) as f32
}

#[unsafe(no_mangle)]
pub extern "C" fn nearbyint(x: f64) -> f64 {
    m::rint(x)
}

#[unsafe(no_mangle)]
pub extern "C" fn nearbyintf(x: f32) -> f32 {
    m::rint(f64::from(x)) as f32
}

#[unsafe(no_mangle)]
pub extern "C" fn ldexp(x: f64, n: c_int) -> f64 {
    m::ldexp(x, n)
}

#[unsafe(no_mangle)]
pub extern "C" fn ldexpf(x: f32, n: c_int) -> f32 {
    m::ldexp(f64::from(x), n) as f32
}

#[unsafe(no_mangle)]
pub extern "C" fn scalbn(x: f64, n: c_int) -> f64 {
    m::scalbn(x, n)
}

#[unsafe(no_mangle)]
pub extern "C" fn scalbnf(x: f32, n: c_int) -> f32 {
    m::scalbn(f64::from(x), n) as f32
}

#[unsafe(no_mangle)]
pub extern "C" fn scalbln(x: f64, n: c_long) -> f64 {
    m::scalbn(x, n.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32)
}

#[unsafe(no_mangle)]
pub extern "C" fn scalblnf(x: f32, n: c_long) -> f32 {
    m::scalbn(f64::from(x), n.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32) as f32
}

#[unsafe(no_mangle)]
pub extern "C" fn ilogb(x: f64) -> c_int {
    m::ilogb(x)
}

#[unsafe(no_mangle)]
pub extern "C" fn ilogbf(x: f32) -> c_int {
    m::ilogb(f64::from(x))
}

#[unsafe(no_mangle)]
pub extern "C" fn lround(x: f64) -> c_long {
    m::round(x) as c_long
}

#[unsafe(no_mangle)]
pub extern "C" fn lroundf(x: f32) -> c_long {
    m::round(f64::from(x)) as c_long
}

#[unsafe(no_mangle)]
pub extern "C" fn llround(x: f64) -> c_longlong {
    m::round(x) as c_longlong
}

#[unsafe(no_mangle)]
pub extern "C" fn llroundf(x: f32) -> c_longlong {
    m::round(f64::from(x)) as c_longlong
}

#[unsafe(no_mangle)]
pub extern "C" fn lrint(x: f64) -> c_long {
    m::rint(x) as c_long
}

#[unsafe(no_mangle)]
pub extern "C" fn lrintf(x: f32) -> c_long {
    m::rint(f64::from(x)) as c_long
}

#[unsafe(no_mangle)]
pub extern "C" fn llrint(x: f64) -> c_longlong {
    m::rint(x) as c_longlong
}

#[unsafe(no_mangle)]
pub extern "C" fn llrintf(x: f32) -> c_longlong {
    m::rint(f64::from(x)) as c_longlong
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn frexp(x: f64, exponent: *mut c_int) -> f64 {
    let (mantissa, e) = m::frexp(x);
    unsafe { exponent.write(e) };
    mantissa
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn frexpf(x: f32, exponent: *mut c_int) -> f32 {
    let (mantissa, e) = m::frexp(f64::from(x));
    unsafe { exponent.write(e) };
    mantissa as f32
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn modf(x: f64, whole: *mut f64) -> f64 {
    let (fraction, integral) = m::modf(x);
    unsafe { whole.write(integral) };
    fraction
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn modff(x: f32, whole: *mut f32) -> f32 {
    let (fraction, integral) = m::modf(f64::from(x));
    unsafe { whole.write(integral as f32) };
    fraction as f32
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn sincos(x: f64, sine: *mut f64, cosine: *mut f64) {
    let (s, c) = m::sincos(x);
    unsafe {
        sine.write(s);
        cosine.write(c);
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn sincosf(x: f32, sine: *mut f32, cosine: *mut f32) {
    let (s, c) = m::sincos(f64::from(x));
    unsafe {
        sine.write(s as f32);
        cosine.write(c as f32);
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn nan(_: *const c_char) -> f64 {
    f64::NAN
}

#[unsafe(no_mangle)]
pub extern "C" fn nanf(_: *const c_char) -> f32 {
    f32::NAN
}

#[unsafe(no_mangle)]
pub static mut signgam: c_int = 0;

#[unsafe(no_mangle)]
pub extern "C" fn erf(x: f64) -> f64 {
    m::erf(x)
}

#[unsafe(no_mangle)]
pub extern "C" fn erff(x: f32) -> f32 {
    m::erf(f64::from(x)) as f32
}

#[unsafe(no_mangle)]
pub extern "C" fn erfc(x: f64) -> f64 {
    m::erfc(x)
}

#[unsafe(no_mangle)]
pub extern "C" fn erfcf(x: f32) -> f32 {
    m::erfc(f64::from(x)) as f32
}

#[unsafe(no_mangle)]
pub extern "C" fn tgamma(x: f64) -> f64 {
    m::tgamma(x)
}

#[unsafe(no_mangle)]
pub extern "C" fn tgammaf(x: f32) -> f32 {
    m::tgamma(f64::from(x)) as f32
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn lgamma_r(x: f64, sign: *mut c_int) -> f64 {
    let (value, s) = m::lgamma_r(x);
    if !sign.is_null() {
        unsafe { *sign = s };
    }
    value
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn lgammaf_r(x: f32, sign: *mut c_int) -> f32 {
    unsafe { lgamma_r(f64::from(x), sign) as f32 }
}

#[unsafe(no_mangle)]
pub extern "C" fn lgamma(x: f64) -> f64 {
    unsafe { lgamma_r(x, &raw mut signgam) }
}

#[unsafe(no_mangle)]
pub extern "C" fn lgammaf(x: f32) -> f32 {
    lgamma(f64::from(x)) as f32
}

#[unsafe(no_mangle)]
pub extern "C" fn fma(a: f64, b: f64, c: f64) -> f64 {
    m::fma(a, b, c)
}

#[unsafe(no_mangle)]
pub extern "C" fn fmaf(a: f32, b: f32, c: f32) -> f32 {
    m::fmaf(a, b, c)
}

#[unsafe(no_mangle)]
pub extern "C" fn exp10(x: f64) -> f64 {
    pow(10.0, x)
}

#[unsafe(no_mangle)]
pub extern "C" fn exp10f(x: f32) -> f32 {
    pow(10.0, f64::from(x)) as f32
}

#[unsafe(no_mangle)]
pub extern "C" fn pow10(x: f64) -> f64 {
    exp10(x)
}

#[unsafe(no_mangle)]
pub extern "C" fn pow10f(x: f32) -> f32 {
    exp10f(x)
}

#[unsafe(no_mangle)]
pub extern "C" fn gamma(x: f64) -> f64 {
    lgamma(x)
}

#[unsafe(no_mangle)]
pub extern "C" fn drem(x: f64, y: f64) -> f64 {
    remainder(x, y)
}

#[unsafe(no_mangle)]
pub extern "C" fn dremf(x: f32, y: f32) -> f32 {
    remainderf(x, y)
}

#[unsafe(no_mangle)]
pub extern "C" fn finite(x: f64) -> c_int {
    x.is_finite().into()
}

#[unsafe(no_mangle)]
pub extern "C" fn finitef(x: f32) -> c_int {
    x.is_finite().into()
}

#[unsafe(no_mangle)]
pub extern "C" fn significand(x: f64) -> f64 {
    match x == 0.0 || !x.is_finite() {
        true => x,
        false => scalbn(x, -ilogb(x)),
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn j0(x: f64) -> f64 {
    m::j0(x)
}

#[unsafe(no_mangle)]
pub extern "C" fn j0f(x: f32) -> f32 {
    m::j0(f64::from(x)) as f32
}

#[unsafe(no_mangle)]
pub extern "C" fn j1(x: f64) -> f64 {
    m::j1(x)
}

#[unsafe(no_mangle)]
pub extern "C" fn j1f(x: f32) -> f32 {
    m::j1(f64::from(x)) as f32
}

#[unsafe(no_mangle)]
pub extern "C" fn y0(x: f64) -> f64 {
    m::y0(x)
}

#[unsafe(no_mangle)]
pub extern "C" fn y0f(x: f32) -> f32 {
    m::y0(f64::from(x)) as f32
}

#[unsafe(no_mangle)]
pub extern "C" fn y1(x: f64) -> f64 {
    m::y1(x)
}

#[unsafe(no_mangle)]
pub extern "C" fn y1f(x: f32) -> f32 {
    m::y1(f64::from(x)) as f32
}

#[unsafe(no_mangle)]
pub extern "C" fn jn(order: c_int, x: f64) -> f64 {
    m::jn(order, x)
}

#[unsafe(no_mangle)]
pub extern "C" fn jnf(order: c_int, x: f32) -> f32 {
    m::jn(order, f64::from(x)) as f32
}

#[unsafe(no_mangle)]
pub extern "C" fn yn(order: c_int, x: f64) -> f64 {
    m::yn(order, x)
}

#[unsafe(no_mangle)]
pub extern "C" fn ynf(order: c_int, x: f32) -> f32 {
    m::yn(order, f64::from(x)) as f32
}

#[unsafe(no_mangle)]
pub extern "C" fn roundeven(x: f64) -> f64 {
    let whole = m::trunc(x);
    let rest = m::fabs(x - whole);
    let odd = whole / 2.0 != m::trunc(whole / 2.0);
    match rest > 0.5 || (rest == 0.5 && odd) {
        true => whole + m::copysign(1.0, x),
        false => whole,
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn roundevenf(x: f32) -> f32 {
    roundeven(f64::from(x)) as f32
}

#[unsafe(no_mangle)]
pub extern "C" fn nextup(x: f64) -> f64 {
    x.next_up()
}

#[unsafe(no_mangle)]
pub extern "C" fn nextupf(x: f32) -> f32 {
    x.next_up()
}

#[unsafe(no_mangle)]
pub extern "C" fn nextdown(x: f64) -> f64 {
    x.next_down()
}

#[unsafe(no_mangle)]
pub extern "C" fn nextdownf(x: f32) -> f32 {
    x.next_down()
}

#[unsafe(no_mangle)]
pub extern "C" fn llogb(x: f64) -> c_long {
    match ilogb(x) {
        m::ILOGB_ZERO => -c_long::MAX,
        m::ILOGB_NAN => c_long::MAX,
        exponent => exponent.into(),
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn llogbf(x: f32) -> c_long {
    llogb(f64::from(x))
}

#[unsafe(no_mangle)]
pub extern "C" fn scalb(x: f64, by: f64) -> f64 {
    match by == trunc(by) {
        true => scalbn(x, by.clamp(-10_000.0, 10_000.0) as c_int),
        false => f64::NAN,
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn scalbf(x: f32, by: f32) -> f32 {
    scalb(f64::from(x), f64::from(by)) as f32
}

#[unsafe(no_mangle)]
pub extern "C" fn significandf(x: f32) -> f32 {
    significand(f64::from(x)) as f32
}

#[unsafe(no_mangle)]
pub extern "C" fn gammaf(x: f32) -> f32 {
    lgammaf(x)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn gamma_r(x: f64, sign: *mut c_int) -> f64 {
    unsafe { lgamma_r(x, sign) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn gammaf_r(x: f32, sign: *mut c_int) -> f32 {
    unsafe { lgammaf_r(x, sign) }
}

fn quotient_of(x: f64, y: f64, rest: f64) -> c_int {
    const LOW_BITS: f64 = 8.0;
    let near = m::fmod(m::fabs(x), LOW_BITS * m::fabs(y));
    let rest = if x < 0.0 { -rest } else { rest };
    let low = roundeven((near - rest) / m::fabs(y)) as c_int % LOW_BITS as c_int;
    if (x < 0.0) == (y < 0.0) { low } else { -low }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn remquo(x: f64, y: f64, quotient: *mut c_int) -> f64 {
    let rest = m::remainder(x, y);
    if let Some(quotient) = unsafe { quotient.as_mut() } {
        *quotient = if rest.is_nan() { 0 } else { quotient_of(x, y, rest) };
    }
    rest
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn remquof(x: f32, y: f32, quotient: *mut c_int) -> f32 {
    unsafe { remquo(f64::from(x), f64::from(y), quotient) as f32 }
}

macro_rules! extremes {
    ($float:ty, $maximum:ident, $minimum:ident, $maximum_num:ident, $minimum_num:ident) => {
        #[unsafe(no_mangle)]
        pub extern "C" fn $maximum(x: $float, y: $float) -> $float {
            match () {
                () if x.is_nan() => x,
                () if y.is_nan() => y,
                () if x == y => {
                    if x.is_sign_positive() {
                        x
                    } else {
                        y
                    }
                }
                () => {
                    if x > y {
                        x
                    } else {
                        y
                    }
                }
            }
        }

        #[unsafe(no_mangle)]
        pub extern "C" fn $minimum(x: $float, y: $float) -> $float {
            match () {
                () if x.is_nan() => x,
                () if y.is_nan() => y,
                () if x == y => {
                    if x.is_sign_negative() {
                        x
                    } else {
                        y
                    }
                }
                () => {
                    if x < y {
                        x
                    } else {
                        y
                    }
                }
            }
        }

        #[unsafe(no_mangle)]
        pub extern "C" fn $maximum_num(x: $float, y: $float) -> $float {
            match (x.is_nan(), y.is_nan()) {
                (true, false) => y,
                (false, true) => x,
                _ => $maximum(x, y),
            }
        }

        #[unsafe(no_mangle)]
        pub extern "C" fn $minimum_num(x: $float, y: $float) -> $float {
            match (x.is_nan(), y.is_nan()) {
                (true, false) => y,
                (false, true) => x,
                _ => $minimum(x, y),
            }
        }
    };
}

extremes!(f64, fmaximum, fminimum, fmaximum_num, fminimum_num);
extremes!(f32, fmaximumf, fminimumf, fmaximum_numf, fminimum_numf);

fn quarter_turns(x: f64) -> (i32, f64, f64) {
    let turned = m::fmod(x, 2.0);
    let quarters = roundeven(turned * 2.0);
    let (sine, cosine) = m::sincos((turned - quarters * 0.5) * core::f64::consts::PI);
    ((quarters as i32).rem_euclid(4), sine, cosine)
}

#[unsafe(no_mangle)]
pub extern "C" fn sinpi(x: f64) -> f64 {
    if !x.is_finite() {
        return f64::NAN;
    }
    if x == trunc(x) {
        return 0.0f64.copysign(x);
    }
    match quarter_turns(x) {
        (0, sine, _) => sine,
        (1, _, cosine) => cosine,
        (2, sine, _) => -sine,
        (_, _, cosine) => -cosine,
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn cospi(x: f64) -> f64 {
    if !x.is_finite() {
        return f64::NAN;
    }
    let turned = match quarter_turns(m::fabs(x)) {
        (0, _, cosine) => cosine,
        (1, sine, _) => -sine,
        (2, _, cosine) => -cosine,
        (_, sine, _) => sine,
    };
    turned + 0.0
}

#[unsafe(no_mangle)]
pub extern "C" fn tanpi(x: f64) -> f64 {
    let (sine, cosine) = (sinpi(x), cospi(x));
    match sine == 0.0 && cosine < 0.0 {
        true => -sine,
        false => sine / cosine,
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn sinpif(x: f32) -> f32 {
    sinpi(f64::from(x)) as f32
}

#[unsafe(no_mangle)]
pub extern "C" fn cospif(x: f32) -> f32 {
    cospi(f64::from(x)) as f32
}

#[unsafe(no_mangle)]
pub extern "C" fn tanpif(x: f32) -> f32 {
    tanpi(f64::from(x)) as f32
}

macro_rules! ordering {
    ($float:ty, $canonical:ident, $total:ident, $magnitude:ident) => {
        #[unsafe(no_mangle)]
        pub unsafe extern "C" fn $canonical(out: *mut $float, x: *const $float) -> c_int {
            unsafe { out.write(x.read() * 1.0) };
            0
        }

        #[unsafe(no_mangle)]
        pub unsafe extern "C" fn $total(x: *const $float, y: *const $float) -> c_int {
            unsafe { c_int::from(x.read().total_cmp(&y.read()).is_le()) }
        }

        #[unsafe(no_mangle)]
        pub unsafe extern "C" fn $magnitude(x: *const $float, y: *const $float) -> c_int {
            unsafe { c_int::from(x.read().abs().total_cmp(&y.read().abs()).is_le()) }
        }
    };
}

ordering!(f64, canonicalize, totalorder, totalordermag);
ordering!(f32, canonicalizef, totalorderf, totalordermagf);
