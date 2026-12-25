use super::smooth;
use super::value::{LARGEST_EXPONENT, Long};
use crate::complex::{self, Complex, Real};

type Wide = Complex<Long>;

impl Real for Long {
    fn of(value: f64) -> Self {
        Self::from(value)
    }

    fn infinity() -> Self {
        Self::INFINITY.value()
    }

    fn is_nan(self) -> bool {
        self.is_nan()
    }

    fn is_infinite(self) -> bool {
        self.is_infinite()
    }

    fn is_negative(self) -> bool {
        self.is_negative()
    }

    fn signed(self, negative: bool) -> Self {
        self.with_sign(negative)
    }

    fn halving_helps(self) -> bool {
        self.is_ordinary() && self.exponent() >= LARGEST_EXPONENT - 2
    }

    fn sqrt(self) -> Self {
        self.sqrt()
    }

    fn exp(self) -> Self {
        smooth::exponential(self)
    }

    fn log(self) -> Self {
        smooth::logarithm(self)
    }

    fn log1p(self) -> Self {
        smooth::logarithm_of_one_and(self)
    }

    fn sincos(self) -> (Self, Self) {
        smooth::sine_and_cosine(self)
    }

    fn sinh(self) -> Self {
        smooth::hyperbolic_sine(self)
    }

    fn cosh(self) -> Self {
        smooth::hyperbolic_cosine(self)
    }

    fn hypot(self, other: Self) -> Self {
        smooth::hypotenuse(self, other)
    }

    fn atan2(self, x: Self) -> Self {
        smooth::arc_tangent_of(self, x)
    }
}

#[cfg(target_arch = "x86_64")]
unsafe fn stacked<const COUNT: usize>(arguments: *const Wide) -> [Wide; COUNT] {
    unsafe { arguments.cast::<[Wide; COUNT]>().read() }
}

#[cfg(target_arch = "x86_64")]
macro_rules! framed {
    ($inner:ident, $($result:literal),*) => {
        core::arch::naked_asm!(
            "lea rdi, [rsp + 8]",
            "sub rsp, 40",
            "mov rsi, rsp",
            "call {inner}",
            $($result,)*
            "add rsp, 40",
            "ret",
            inner = sym $inner,
        )
    };
}

#[cfg(target_arch = "x86_64")]
macro_rules! transforms {
    ($($name:ident($($z:ident),+) = $compute:expr;)*) => {$(
        #[unsafe(no_mangle)]
        #[unsafe(naked)]
        pub unsafe extern "C" fn $name() {
            extern "C" fn inner(arguments: *const Wide, out: *mut Wide) {
                let [$($z),+] = unsafe { stacked(arguments) };
                let answer: Wide = $compute($($z),+);
                unsafe { out.write(answer) };
            }
            framed!(inner, "fld tbyte ptr [rsp + 16]", "fld tbyte ptr [rsp]")
        }
    )*};
}

#[cfg(target_arch = "x86_64")]
macro_rules! measures {
    ($($name:ident = $compute:expr;)*) => {$(
        #[unsafe(no_mangle)]
        #[unsafe(naked)]
        pub unsafe extern "C" fn $name() {
            extern "C" fn inner(arguments: *const Wide, out: *mut Long) {
                let compute: fn(Wide) -> Long = $compute;
                unsafe { out.write(compute(arguments.read())) };
            }
            framed!(inner, "fld tbyte ptr [rsp]")
        }
    )*};
}

#[cfg(not(target_arch = "x86_64"))]
macro_rules! transforms {
    ($($name:ident($($z:ident),+) = $compute:expr;)*) => {$(
        #[unsafe(no_mangle)]
        pub extern "C" fn $name($($z: Complex<f128>),+) -> Complex<f128> {
            let answer: Wide = $compute($(Complex { re: Long($z.re), im: Long($z.im) }),+);
            Complex { re: answer.re.0, im: answer.im.0 }
        }
    )*};
}

#[cfg(not(target_arch = "x86_64"))]
macro_rules! measures {
    ($($name:ident = $compute:expr;)*) => {$(
        #[unsafe(no_mangle)]
        pub extern "C" fn $name(z: Complex<f128>) -> f128 {
            let compute: fn(Wide) -> Long = $compute;
            compute(Complex { re: Long(z.re), im: Long(z.im) }).0
        }
    )*};
}

#[cfg(target_arch = "x86_64")]
transforms! {
    __mulxc3(a, b) = complex::product;
    __divxc3(a, b) = complex::quotient;
}

#[cfg(not(target_arch = "x86_64"))]
macro_rules! arithmetic {
    ($($name:ident = $compute:expr;)*) => {$(
        #[unsafe(no_mangle)]
        pub extern "C" fn $name(a: f128, b: f128, c: f128, d: f128) -> Complex<f128> {
            let left = Complex { re: Long(a), im: Long(b) };
            let right = Complex { re: Long(c), im: Long(d) };
            let answer: Wide = $compute(left, right);
            Complex { re: answer.re.0, im: answer.im.0 }
        }
    )*};
}

#[cfg(not(target_arch = "x86_64"))]
arithmetic! {
    __multc3 = complex::product;
    __divtc3 = complex::quotient;
}

transforms! {
    cexpl(z) = complex::exp;
    clogl(z) = complex::log;
    csqrtl(z) = complex::sqrt;
    csinl(z) = complex::sin;
    ccosl(z) = complex::cos;
    ctanl(z) = complex::tan;
    csinhl(z) = complex::sinh;
    ccoshl(z) = complex::cosh;
    ctanhl(z) = complex::tanh;
    casinl(z) = complex::asin;
    cacosl(z) = complex::acos;
    catanl(z) = complex::atan;
    casinhl(z) = complex::asinh;
    cacoshl(z) = complex::acosh;
    catanhl(z) = complex::atanh;
    cprojl(z) = complex::proj;
    conjl(z) = Wide::conjugate;
    cpowl(base, exponent) = complex::pow;
}

measures! {
    cabsl = Wide::modulus;
    cargl = Wide::argument;
    creall = |z| z.re;
    cimagl = |z| z.im;
}
