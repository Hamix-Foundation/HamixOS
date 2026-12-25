use core::ops::{Add, Div, Mul, Neg, Sub};

use hxmath as m;

pub trait Real:
    Copy + PartialOrd + Add<Output = Self> + Sub<Output = Self> + Mul<Output = Self> + Div<Output = Self>
{
    fn of(value: f64) -> Self;
    fn infinity() -> Self;
    fn is_nan(self) -> bool;
    fn is_infinite(self) -> bool;
    fn is_negative(self) -> bool;
    fn signed(self, negative: bool) -> Self;
    fn halving_helps(self) -> bool;
    fn sqrt(self) -> Self;
    fn exp(self) -> Self;
    fn log(self) -> Self;
    fn log1p(self) -> Self;
    fn sincos(self) -> (Self, Self);
    fn sinh(self) -> Self;
    fn cosh(self) -> Self;
    fn hypot(self, other: Self) -> Self;
    fn atan2(self, x: Self) -> Self;

    fn zero() -> Self {
        Self::of(0.0)
    }

    fn abs(self) -> Self {
        self.signed(false)
    }

    fn negated(self) -> Self {
        self.signed(!self.is_negative())
    }

    fn like(self, other: Self) -> Self {
        self.signed(other.is_negative())
    }
}

impl Real for f64 {
    fn of(value: f64) -> Self {
        value
    }

    fn infinity() -> Self {
        f64::INFINITY
    }

    fn is_nan(self) -> bool {
        self.is_nan()
    }

    fn is_infinite(self) -> bool {
        self.is_infinite()
    }

    fn is_negative(self) -> bool {
        self.is_sign_negative()
    }

    fn signed(self, negative: bool) -> Self {
        self.copysign(if negative { -1.0 } else { 1.0 })
    }

    fn halving_helps(self) -> bool {
        self > f64::MAX / 4.0
    }

    fn sqrt(self) -> Self {
        m::sqrt(self)
    }

    fn exp(self) -> Self {
        m::exp(self)
    }

    fn log(self) -> Self {
        m::log(self)
    }

    fn log1p(self) -> Self {
        m::log1p(self)
    }

    fn sincos(self) -> (Self, Self) {
        m::sincos(self)
    }

    fn sinh(self) -> Self {
        m::sinh(self)
    }

    fn cosh(self) -> Self {
        m::cosh(self)
    }

    fn hypot(self, other: Self) -> Self {
        m::hypot(self, other)
    }

    fn atan2(self, x: Self) -> Self {
        m::atan2(self, x)
    }
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Complex<T> {
    pub re: T,
    pub im: T,
}

type Double = Complex<f64>;
type Single = Complex<f32>;

fn new<T>(re: T, im: T) -> Complex<T> {
    Complex { re, im }
}

fn one<T: Real>() -> Complex<T> {
    new(T::of(1.0), T::zero())
}

fn half<T: Real>() -> T {
    T::of(0.5)
}

impl Single {
    fn widen(self) -> Double {
        new(f64::from(self.re), f64::from(self.im))
    }
}

impl Double {
    fn narrow(self) -> Single {
        new(self.re as f32, self.im as f32)
    }
}

impl<T: Real> Complex<T> {
    fn scale(self, by: T) -> Self {
        new(self.re * by, self.im * by)
    }

    fn by_i(self) -> Self {
        new(self.im.negated(), self.re)
    }

    fn by_minus_i(self) -> Self {
        new(self.im, self.re.negated())
    }

    pub fn modulus(self) -> T {
        self.re.hypot(self.im)
    }

    pub fn argument(self) -> T {
        self.im.atan2(self.re)
    }

    pub fn conjugate(self) -> Self {
        new(self.re, self.im.negated())
    }
}

impl<T: Real> Add for Complex<T> {
    type Output = Self;
    fn add(self, other: Self) -> Self {
        new(self.re + other.re, self.im + other.im)
    }
}

impl<T: Real> Sub for Complex<T> {
    type Output = Self;
    fn sub(self, other: Self) -> Self {
        new(self.re - other.re, self.im - other.im)
    }
}

impl<T: Real> Neg for Complex<T> {
    type Output = Self;
    fn neg(self) -> Self {
        new(self.re.negated(), self.im.negated())
    }
}

impl<T: Real> Mul for Complex<T> {
    type Output = Self;
    fn mul(self, other: Self) -> Self {
        new(
            self.re * other.re - self.im * other.im,
            self.re * other.im + self.im * other.re,
        )
    }
}

fn squashed<T: Real>(x: T) -> T {
    let kept = if x.is_infinite() { T::of(1.0) } else { T::zero() };
    kept.like(x)
}

fn without_nan<T: Real>(z: Complex<T>) -> Complex<T> {
    let kept = |x: T| if x.is_nan() { T::zero().like(x) } else { x };
    new(kept(z.re), kept(z.im))
}

fn is_infinite<T: Real>(z: Complex<T>) -> bool {
    z.re.is_infinite() || z.im.is_infinite()
}

fn is_nan<T: Real>(z: Complex<T>) -> bool {
    z.re.is_nan() && z.im.is_nan()
}

pub fn product<T: Real>(a: Complex<T>, b: Complex<T>) -> Complex<T> {
    let plain = a * b;
    let parts = [a.re * b.re, a.im * b.im, a.re * b.im, a.im * b.re];
    let overflowed = parts.into_iter().any(T::is_infinite);
    if !is_nan(plain) || !(is_infinite(a) || is_infinite(b) || overflowed) {
        return plain;
    }
    let settle = |z: Complex<T>| match is_infinite(z) {
        true => new(squashed(z.re), squashed(z.im)),
        false => without_nan(z),
    };
    (settle(a) * settle(b)).scale(T::infinity())
}

pub fn quotient<T: Real>(a: Complex<T>, b: Complex<T>) -> Complex<T> {
    let zero = T::zero();
    let larger = match b.re.abs() >= b.im.abs() {
        true => b.re.abs(),
        false => b.im.abs(),
    };
    if larger == zero && !is_nan(a) {
        return a.scale(T::infinity().like(b.re));
    }
    if is_infinite(a) && !is_infinite(b) && !b.re.is_nan() && !b.im.is_nan() {
        let a = new(squashed(a.re), squashed(a.im));
        return (a * b.conjugate()).scale(T::infinity());
    }
    if is_infinite(b) && !is_infinite(a) && !a.re.is_nan() && !a.im.is_nan() {
        let b = new(squashed(b.re), squashed(b.im));
        return (a * b.conjugate()).scale(zero);
    }
    if b.re.abs() >= b.im.abs() {
        let ratio = b.im / b.re;
        let scale = b.re + b.im * ratio;
        return new((a.re + a.im * ratio) / scale, (a.im - a.re * ratio) / scale);
    }
    let ratio = b.re / b.im;
    let scale = b.re * ratio + b.im;
    new((a.re * ratio + a.im) / scale, (a.im * ratio - a.re) / scale)
}

pub fn exp<T: Real>(z: Complex<T>) -> Complex<T> {
    let zero = T::zero();
    let grown = z.re.exp();
    if z.im == zero {
        return new(grown, z.im);
    }
    if z.re.is_infinite() && (z.im.is_infinite() || z.im.is_nan()) {
        return match z.re < zero {
            true => new(zero, zero),
            false => new(z.re, T::of(f64::NAN)),
        };
    }
    let (sine, cosine) = z.im.sincos();
    new(grown * cosine, grown * sine)
}

pub fn log<T: Real>(z: Complex<T>) -> Complex<T> {
    let (large, small) = match z.re.abs() >= z.im.abs() {
        true => (z.re.abs(), z.im.abs()),
        false => (z.im.abs(), z.re.abs()),
    };
    let unit = T::of(1.0);
    let magnitude = match large > half() && large < T::of(2.0) {
        true => half::<T>() * ((large - unit) * (large + unit) + small * small).log1p(),
        false => z.modulus().log(),
    };
    new(magnitude, z.argument())
}

pub fn sqrt<T: Real>(z: Complex<T>) -> Complex<T> {
    let zero = T::zero();
    if z.re == zero && z.im == zero {
        return new(zero, z.im);
    }
    if z.im.is_infinite() {
        return new(T::infinity(), z.im);
    }
    if z.re.is_infinite() {
        let rest = if z.im.is_nan() { z.im } else { zero };
        return match z.re < zero {
            true => new(rest, T::infinity().like(z.im)),
            false => new(T::infinity(), rest.like(z.im)),
        };
    }
    let huge = z.re.abs().halving_helps() || z.im.abs().halving_helps();
    let (scaled, back) = match huge {
        true => (z.scale(T::of(0.0625)), T::of(4.0)),
        false => (z, T::of(1.0)),
    };
    let root = ((scaled.re.abs() + scaled.modulus()) * half()).sqrt();
    let other = scaled.im.abs() / (T::of(2.0) * root);
    match z.re >= zero {
        true => new(root * back, other.like(z.im) * back),
        false => new(other * back, root.like(z.im) * back),
    }
}

pub fn pow<T: Real>(base: Complex<T>, exponent: Complex<T>) -> Complex<T> {
    let zero = T::zero();
    if exponent.re == zero && exponent.im == zero {
        return one();
    }
    if base.re == zero && base.im == zero {
        let undefined = T::of(f64::NAN);
        return match exponent.re > zero {
            true => new(zero, zero),
            false => new(undefined, undefined),
        };
    }
    exp(exponent * log(base))
}

pub fn sinh<T: Real>(z: Complex<T>) -> Complex<T> {
    if z.im == T::zero() {
        return new(z.re.sinh(), z.im);
    }
    let (sine, cosine) = z.im.sincos();
    new(z.re.sinh() * cosine, z.re.cosh() * sine)
}

pub fn cosh<T: Real>(z: Complex<T>) -> Complex<T> {
    if z.im == T::zero() {
        return new(z.re.cosh(), z.re * z.im);
    }
    let (sine, cosine) = z.im.sincos();
    new(z.re.cosh() * cosine, z.re.sinh() * sine)
}

const TANH_LIMIT: f64 = 42.0;

pub fn tanh<T: Real>(z: Complex<T>) -> Complex<T> {
    let (sine, cosine) = z.im.sincos();
    if z.re.abs() > T::of(TANH_LIMIT) && !z.im.is_infinite() && !z.im.is_nan() {
        let decay = z.re.abs().negated().exp();
        return new(T::of(1.0).like(z.re), T::of(4.0) * sine * cosine * decay * decay);
    }
    let grown = z.re.sinh();
    let scale = cosine * cosine + grown * grown;
    new(grown * z.re.cosh() / scale, sine * cosine / scale)
}

pub fn asinh<T: Real>(z: Complex<T>) -> Complex<T> {
    if z.re.is_negative() {
        return -asinh(-z);
    }
    let i = one().by_i();
    log(z + sqrt(z + i) * sqrt(z - i))
}

pub fn acosh<T: Real>(z: Complex<T>) -> Complex<T> {
    log(z + sqrt(z + one()) * sqrt(z - one()))
}

pub fn atanh<T: Real>(z: Complex<T>) -> Complex<T> {
    let unit = T::of(1.0);
    let sum = z.re * z.re + z.im * z.im;
    let away = (unit - z.re) * (unit - z.re) + z.im * z.im;
    let real = T::of(0.25) * (T::of(4.0) * z.re / away).log1p();
    new(real, half::<T>() * (T::of(2.0) * z.im).atan2(unit - sum))
}

pub fn asin<T: Real>(z: Complex<T>) -> Complex<T> {
    asinh(z.by_i()).by_minus_i()
}

pub fn acos<T: Real>(z: Complex<T>) -> Complex<T> {
    let inner = asin(z);
    let quarter_turn = T::of(1.0).atan2(T::zero());
    new(quarter_turn - inner.re, inner.im.negated())
}

pub fn atan<T: Real>(z: Complex<T>) -> Complex<T> {
    atanh(z.by_i()).by_minus_i()
}

pub fn sin<T: Real>(z: Complex<T>) -> Complex<T> {
    sinh(z.by_i()).by_minus_i()
}

pub fn cos<T: Real>(z: Complex<T>) -> Complex<T> {
    cosh(z.by_i())
}

pub fn tan<T: Real>(z: Complex<T>) -> Complex<T> {
    tanh(z.by_i()).by_minus_i()
}

pub fn proj<T: Real>(z: Complex<T>) -> Complex<T> {
    match z.re.is_infinite() || z.im.is_infinite() {
        true => new(T::infinity(), T::zero().like(z.im)),
        false => z,
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn conj(z: Double) -> Double {
    z.conjugate()
}

#[unsafe(no_mangle)]
pub extern "C" fn conjf(z: Single) -> Single {
    conj(z.widen()).narrow()
}

macro_rules! transforms {
    ($($double:ident, $single:ident = $compute:ident;)*) => {$(
        #[unsafe(no_mangle)]
        pub extern "C" fn $double(z: Double) -> Double {
            $compute(z)
        }

        #[unsafe(no_mangle)]
        pub extern "C" fn $single(z: Single) -> Single {
            $compute(z.widen()).narrow()
        }
    )*};
}

transforms! {
    cexp, cexpf = exp;
    clog, clogf = log;
    csqrt, csqrtf = sqrt;
    csin, csinf = sin;
    ccos, ccosf = cos;
    ctan, ctanf = tan;
    csinh, csinhf = sinh;
    ccosh, ccoshf = cosh;
    ctanh, ctanhf = tanh;
    casin, casinf = asin;
    cacos, cacosf = acos;
    catan, catanf = atan;
    casinh, casinhf = asinh;
    cacosh, cacoshf = acosh;
    catanh, catanhf = atanh;
    cproj, cprojf = proj;
}

macro_rules! measures {
    ($($double:ident, $single:ident = $compute:expr;)*) => {$(
        #[unsafe(no_mangle)]
        pub extern "C" fn $double(z: Double) -> f64 {
            let compute: fn(Double) -> f64 = $compute;
            compute(z)
        }

        #[unsafe(no_mangle)]
        pub extern "C" fn $single(z: Single) -> f32 {
            let compute: fn(Double) -> f64 = $compute;
            compute(z.widen()) as f32
        }
    )*};
}

measures! {
    cabs, cabsf = Double::modulus;
    carg, cargf = Double::argument;
    creal, crealf = |z| z.re;
    cimag, cimagf = |z| z.im;
}

#[unsafe(no_mangle)]
pub extern "C" fn cpow(base: Double, exponent: Double) -> Double {
    pow(base, exponent)
}

#[unsafe(no_mangle)]
pub extern "C" fn cpowf(base: Single, exponent: Single) -> Single {
    pow(base.widen(), exponent.widen()).narrow()
}
