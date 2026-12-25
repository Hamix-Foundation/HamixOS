use super::Raw;

pub const MANTISSA_BITS: u32 = 113;
const FRACTION_BITS: u32 = MANTISSA_BITS - 1;
const FRACTION: u128 = (1 << FRACTION_BITS) - 1;
const HEAD: u16 = 0x7fff;

#[repr(transparent)]
#[derive(Clone, Copy)]
pub struct Long(pub f128);

macro_rules! arithmetic {
    ($($trait:ident $method:ident $operator:tt),*) => {$(
        impl core::ops::$trait for Long {
            type Output = Self;

            fn $method(self, other: Self) -> Self {
                Self(self.0 $operator other.0)
            }
        }
    )*};
}

arithmetic!(Add add +, Sub sub -, Mul mul *, Div div /);

impl From<f64> for Long {
    fn from(x: f64) -> Self {
        Self(f128::from(x))
    }
}

impl Long {
    pub fn to_f64(self) -> f64 {
        self.0 as f64
    }

    pub fn sqrt(self) -> Self {
        super::sqrt_by_digits(self)
    }

    pub fn rint(self) -> Self {
        super::super::exact::nearest_even(self)
    }

    pub fn raw(self) -> Raw {
        let bits = self.0.to_bits();
        let head = (bits >> FRACTION_BITS) as u16;
        let integer = u128::from(head & HEAD != 0) << FRACTION_BITS;
        Raw {
            head,
            fraction: bits & FRACTION | integer,
        }
    }

    pub fn from_raw(raw: Raw) -> Self {
        Self(f128::from_bits(
            u128::from(raw.head) << FRACTION_BITS | raw.fraction & FRACTION,
        ))
    }
}
