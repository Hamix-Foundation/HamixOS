mod complex;
mod exact;
mod smooth;
pub mod text;
mod two_over_pi;
mod value;

use core::ffi::{c_char, c_int, c_long};

pub use value::Long;

#[cfg(target_arch = "x86_64")]
fn stacked<const COUNT: usize>(arguments: *const Long) -> [Long; COUNT] {
    unsafe { arguments.cast::<[Long; COUNT]>().read() }
}

#[cfg(target_arch = "x86_64")]
fn registers<const COUNT: usize>(first: usize, second: usize) -> [usize; COUNT] {
    core::array::from_fn(|i| if i == 0 { first } else { second })
}

#[cfg(target_arch = "x86_64")]
macro_rules! exported {
    ($($name:ident($($x:ident),*; $($r:ident: $ty:ty),*) -> $out:tt $body:block)*) => {$(
        #[unsafe(no_mangle)]
        #[unsafe(naked)]
        pub unsafe extern "C" fn $name() {
            extern "C" fn inner(arguments: *const Long, first: usize, second: usize, out: *mut Long) -> c_long {
                let [$($x),*] = stacked(arguments);
                let [$($r),*] = registers(first, second);
                $(let $r = unsafe { core::mem::transmute_copy::<usize, $ty>(&$r) };)*
                exported!(@finish $out $body out)
            }
            exported!(@shim $out)
        }
    )*};
    (@finish Long $body:block $out:ident) => {{
        let answer: Long = $body;
        unsafe { $out.write(answer) };
        0
    }};
    (@finish $ty:tt $body:block $out:ident) => {{
        let _ = $out;
        let answer: $ty = $body;
        c_long::from(answer)
    }};
    (@shim Long) => {
        exported!(@frame "fld tbyte ptr [rsp]")
    };
    (@shim $ty:tt) => {
        exported!(@frame "")
    };
    (@frame $result:literal) => {
        core::arch::naked_asm!(
            "mov rdx, rsi",
            "mov rsi, rdi",
            "lea rdi, [rsp + 8]",
            "sub rsp, 24",
            "mov rcx, rsp",
            "call {inner}",
            $result,
            "add rsp, 24",
            "ret",
            inner = sym inner,
        )
    };
}

#[cfg(not(target_arch = "x86_64"))]
macro_rules! exported {
    ($($name:ident($($x:ident),*; $($r:ident: $ty:ty),*) -> $out:tt $body:block)*) => {$(
        #[unsafe(no_mangle)]
        pub extern "C" fn $name($($x: f128,)* $($r: $ty),*) -> exported!(@result $out) {
            $(let $x = Long($x);)*
            let answer: $out = $body;
            exported!(@finish $out answer)
        }
    )*};
    (@result Long) => { f128 };
    (@result $ty:tt) => { $ty };
    (@finish Long $answer:ident) => { $answer.0 };
    (@finish $ty:tt $answer:ident) => { $answer };
}

fn store<T>(at: *mut T, value: T) {
    if !at.is_null() {
        unsafe { at.write(value) };
    }
}

fn through_double(x: Long, function: impl Fn(f64) -> f64) -> Long {
    Long::from(function(x.to_f64()))
}

fn absolute_logarithm_of_gamma(x: Long, sign: *mut c_int) -> Long {
    let (value, found) = hxmath::lgamma_r(x.to_f64());
    store(sign, found);
    Long::from(value)
}

fn scaled_by(x: Long, by: c_long) -> Long {
    x.scaled(by.clamp(-100_000, 100_000) as i32)
}

exported! {
    acosl(x;) -> Long { smooth::arc_cosine(x) }
    asinl(x;) -> Long { smooth::arc_sine(x) }
    atanl(x;) -> Long { smooth::arc_tangent(x) }
    atan2l(y, x;) -> Long { smooth::arc_tangent_of(y, x) }
    cosl(x;) -> Long { smooth::sine_and_cosine(x).1 }
    sinl(x;) -> Long { smooth::sine_and_cosine(x).0 }
    tanl(x;) -> Long { smooth::tangent(x) }
    coshl(x;) -> Long { smooth::hyperbolic_cosine(x) }
    sinhl(x;) -> Long { smooth::hyperbolic_sine(x) }
    tanhl(x;) -> Long { smooth::hyperbolic_tangent(x) }
    acoshl(x;) -> Long { smooth::area_cosine(x) }
    asinhl(x;) -> Long { smooth::area_sine(x) }
    atanhl(x;) -> Long { smooth::area_tangent(x) }
    expl(x;) -> Long { smooth::exponential(x) }
    exp2l(x;) -> Long { smooth::binary_exponential(x) }
    exp10l(x;) -> Long { smooth::decimal_exponential(x) }
    expm1l(x;) -> Long { smooth::exponential_less_one(x) }
    logl(x;) -> Long { smooth::logarithm(x) }
    log2l(x;) -> Long { smooth::binary_logarithm(x) }
    log10l(x;) -> Long { smooth::decimal_logarithm(x) }
    log1pl(x;) -> Long { smooth::logarithm_of_one_and(x) }
    powl(x, y;) -> Long { smooth::power(x, y) }
    sqrtl(x;) -> Long { x.sqrt() }
    cbrtl(x;) -> Long { smooth::cube_root(x) }
    hypotl(x, y;) -> Long { smooth::hypotenuse(x, y) }
    fmal(a, b, c;) -> Long { smooth::fused(a, b, c) }
    erfl(x;) -> Long { through_double(x, hxmath::erf) }
    erfcl(x;) -> Long { through_double(x, hxmath::erfc) }
    tgammal(x;) -> Long { through_double(x, hxmath::tgamma) }
    lgammal(x;) -> Long { absolute_logarithm_of_gamma(x, &raw mut crate::math::signgam) }
    lgammal_r(x; sign: *mut c_int) -> Long { absolute_logarithm_of_gamma(x, sign) }
    fabsl(x;) -> Long { x.abs() }
    copysignl(x, y;) -> Long { x.with_sign(y.is_negative()) }
    ceill(x;) -> Long { exact::ceil(x) }
    floorl(x;) -> Long { exact::floor(x) }
    truncl(x;) -> Long { exact::trunc(x) }
    roundl(x;) -> Long { exact::round(x) }
    roundevenl(x;) -> Long { exact::nearest_even(x) }
    rintl(x;) -> Long { x.rint() }
    nearbyintl(x;) -> Long { x.rint() }
    lroundl(x;) -> c_long { exact::to_integer(exact::round(x)) }
    llroundl(x;) -> c_long { exact::to_integer(exact::round(x)) }
    lrintl(x;) -> c_long { exact::to_integer(x.rint()) }
    llrintl(x;) -> c_long { exact::to_integer(x.rint()) }
    fmodl(x, y;) -> Long { exact::divide(x, y, false).rest }
    remainderl(x, y;) -> Long { exact::divide(x, y, true).rest }
    fminl(x, y;) -> Long { exact::least(x, y) }
    fmaxl(x, y;) -> Long { exact::greatest(x, y) }
    fdiml(x, y;) -> Long {
        match x <= y {
            true => Long::whole(0),
            false => x - y,
        }
    }
    nextafterl(x, y;) -> Long { exact::next_after(x, y) }
    nexttowardl(x, y;) -> Long { exact::next_after(x, y) }
    ldexpl(x; by: c_int) -> Long { x.scaled(by) }
    scalbnl(x; by: c_int) -> Long { x.scaled(by) }
    scalblnl(x; by: c_long) -> Long { scaled_by(x, by) }
    logbl(x;) -> Long { exact::exponent_of(x) }
    ilogbl(x;) -> c_int { exact::integer_exponent_of(x) }
    frexpl(x; exponent: *mut c_int) -> Long {
        let (fraction, power) = exact::split(x);
        store(exponent, power);
        fraction
    }
    modfl(x; whole: *mut Long) -> Long {
        let integral = exact::trunc(x);
        store(whole, integral);
        match x.is_infinite() {
            true => Long::ZERO.with_sign(x.is_negative()),
            false => (x - integral).with_sign(x.is_negative()),
        }
    }
    remquol(x, y; quotient: *mut c_int) -> Long {
        let found = exact::divide(x, y, true);
        let low = (found.quotient & QUOTIENT_MASK) as c_int;
        store(quotient, if x.is_negative() == y.is_negative() { low } else { -low });
        found.rest
    }
    sincosl(x; sine: *mut Long, cosine: *mut Long) -> c_int {
        let (s, c) = smooth::sine_and_cosine(x);
        store(sine, s);
        store(cosine, c);
        0
    }
    nextupl(x;) -> Long { exact::next_after(x, Long::INFINITY.value()) }
    nextdownl(x;) -> Long { exact::next_after(x, Long::INFINITY.with_sign(true)) }
    llogbl(x;) -> c_long {
        match exact::integer_exponent_of(x) {
            hxmath::ILOGB_ZERO => -c_long::MAX,
            hxmath::ILOGB_NAN => c_long::MAX,
            exponent => exponent.into(),
        }
    }
    fmaximuml(x, y;) -> Long { exact::strict_extreme(x, y, true) }
    fminimuml(x, y;) -> Long { exact::strict_extreme(x, y, false) }
    fmaximum_numl(x, y;) -> Long { exact::numeric_extreme(x, y, true) }
    fminimum_numl(x, y;) -> Long { exact::numeric_extreme(x, y, false) }
    nanl(; _tag: *const c_char) -> Long { Long::nan() }
}

const QUOTIENT_MASK: u64 = 0x7fff_ffff;

fn toward(x: f64, y: Long) -> f64 {
    let wide = Long::from(x);
    match () {
        () if x.is_nan() || y.is_nan() => f64::NAN,
        () if wide == y => y.to_f64(),
        () if y > wide => x.next_up(),
        () => x.next_down(),
    }
}

fn toward_single(x: f32, y: Long) -> f32 {
    let wide = Long::from(f64::from(x));
    match () {
        () if x.is_nan() || y.is_nan() => f32::NAN,
        () if wide == y => y.to_f64() as f32,
        () if y > wide => x.next_up(),
        () => x.next_down(),
    }
}

#[cfg(target_arch = "x86_64")]
macro_rules! stepping {
    ($($name:ident($ty:ty) => $step:ident)*) => {$(
        #[unsafe(no_mangle)]
        #[unsafe(naked)]
        pub unsafe extern "C" fn $name(x: $ty) -> $ty {
            extern "C" fn inner(target: *const Long, x: $ty) -> $ty {
                $step(x, unsafe { target.read() })
            }
            core::arch::naked_asm!("lea rdi, [rsp + 8]", "jmp {inner}", inner = sym inner)
        }
    )*};
}

#[cfg(not(target_arch = "x86_64"))]
macro_rules! stepping {
    ($($name:ident($ty:ty) => $step:ident)*) => {$(
        #[unsafe(no_mangle)]
        pub extern "C" fn $name(x: $ty, y: f128) -> $ty {
            $step(x, Long(y))
        }
    )*};
}

stepping! {
    nexttoward(f64) => toward
    nexttowardf(f32) => toward_single
}
