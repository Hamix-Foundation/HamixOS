use core::arch::asm;

use super::Raw;

pub const MANTISSA_BITS: u32 = 64;

#[repr(C, align(16))]
#[derive(Clone, Copy)]
pub struct Long {
    mantissa: u64,
    head: u16,
}

macro_rules! arithmetic {
    ($($trait:ident $method:ident $instruction:literal),*) => {$(
        impl core::ops::$trait for Long {
            type Output = Self;

            fn $method(self, other: Self) -> Self {
                let mut out = self;
                unsafe {
                    asm!(
                        "fld tbyte ptr [{a}]",
                        "fld tbyte ptr [{b}]",
                        $instruction,
                        "fstp tbyte ptr [{o}]",
                        a = in(reg) &raw const self,
                        b = in(reg) &raw const other,
                        o = in(reg) &raw mut out,
                        out("st(0)") _, out("st(1)") _, out("st(2)") _, out("st(3)") _,
                        out("st(4)") _, out("st(5)") _, out("st(6)") _, out("st(7)") _,
                        options(nostack),
                    );
                }
                out
            }
        }
    )*};
}

arithmetic!(Add add "faddp st(1), st", Sub sub "fsubp st(1), st", Mul mul "fmulp st(1), st", Div div "fdivp st(1), st");

fn unary(x: Long, square_root: bool) -> Long {
    let mut out = x;
    macro_rules! run {
        ($instruction:literal) => {
            unsafe {
                asm!(
                    "fld tbyte ptr [{a}]",
                    $instruction,
                    "fstp tbyte ptr [{o}]",
                    a = in(reg) &raw const x,
                    o = in(reg) &raw mut out,
                    out("st(0)") _, out("st(1)") _, out("st(2)") _, out("st(3)") _,
                    out("st(4)") _, out("st(5)") _, out("st(6)") _, out("st(7)") _,
                    options(nostack),
                )
            }
        };
    }
    match square_root {
        true => run!("fsqrt"),
        false => run!("frndint"),
    }
    out
}

impl From<f64> for Long {
    fn from(x: f64) -> Self {
        let mut out = Self { mantissa: 0, head: 0 };
        unsafe {
            asm!(
                "fld qword ptr [{a}]",
                "fstp tbyte ptr [{o}]",
                a = in(reg) &raw const x,
                o = in(reg) &raw mut out,
                out("st(0)") _, out("st(1)") _, out("st(2)") _, out("st(3)") _,
                out("st(4)") _, out("st(5)") _, out("st(6)") _, out("st(7)") _,
                options(nostack),
            );
        }
        out
    }
}

impl Long {
    pub fn to_f64(self) -> f64 {
        let mut out = 0.0f64;
        unsafe {
            asm!(
                "fld tbyte ptr [{a}]",
                "fstp qword ptr [{o}]",
                a = in(reg) &raw const self,
                o = in(reg) &raw mut out,
                out("st(0)") _, out("st(1)") _, out("st(2)") _, out("st(3)") _,
                out("st(4)") _, out("st(5)") _, out("st(6)") _, out("st(7)") _,
                options(nostack),
            );
        }
        out
    }

    pub fn sqrt(self) -> Self {
        unary(self, true)
    }

    pub fn rint(self) -> Self {
        unary(self, false)
    }

    pub fn raw(self) -> Raw {
        Raw {
            head: self.head,
            fraction: u128::from(self.mantissa),
        }
    }

    pub fn from_raw(raw: Raw) -> Self {
        Self {
            mantissa: raw.fraction as u64,
            head: raw.head,
        }
    }
}
