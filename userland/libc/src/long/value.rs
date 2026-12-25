#[cfg(target_arch = "x86_64")]
#[path = "value_x86_64.rs"]
mod format;
#[cfg(not(target_arch = "x86_64"))]
#[path = "value_quad.rs"]
mod format;

pub use format::{Long, MANTISSA_BITS};

const SIGN: u16 = 0x8000;
const TOP: i32 = 0x7fff;
const BIAS: i32 = 16383;
pub const LAST: i32 = MANTISSA_BITS as i32 - 1;
pub const INTEGER: u128 = 1 << LAST;

pub const LARGEST_EXPONENT: i32 = BIAS;
pub const SMALLEST_EXPONENT: i32 = 1 - BIAS;

#[derive(Clone, Copy)]
pub struct Raw {
    pub head: u16,
    pub fraction: u128,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Class {
    Nan,
    Infinite,
    Zero,
    Finite,
}

#[derive(Clone, Copy)]
pub struct Parts {
    pub negative: bool,
    pub exponent: i32,
    pub mantissa: u128,
}

impl Parts {
    pub fn value(self) -> Long {
        if self.mantissa == 0 {
            return Long::ZERO.with_sign(self.negative);
        }
        let length = 128 - self.mantissa.leading_zeros() as i32;
        let top = self.exponent + length - 1;
        let lowest = (top - LAST).max(SMALLEST_EXPONENT - LAST);
        let mantissa = shifted(self.mantissa, lowest - self.exponent);
        let (mantissa, lowest) = match mantissa >> (LAST + 1) {
            0 => (mantissa, lowest),
            _ => (mantissa >> 1, lowest + 1),
        };
        let normal = mantissa & INTEGER != 0;
        let biased = if normal { lowest + LAST + BIAS } else { 0 };
        if biased >= TOP {
            return Long::INFINITY.with_sign(self.negative);
        }
        Long::from_raw(Raw {
            head: biased as u16,
            fraction: mantissa,
        })
        .with_sign(self.negative)
    }
}

fn shifted(mantissa: u128, right: i32) -> u128 {
    match right {
        ..=0 => mantissa << -right,
        1..=127 => {
            let kept = mantissa >> right;
            let rest = mantissa & ((1 << right) - 1);
            let half = 1 << (right - 1);
            kept + u128::from(rest > half || (rest == half && kept & 1 == 1))
        }
        128 => u128::from(mantissa > 1 << 127),
        _ => 0,
    }
}

impl Long {
    pub const NAN_FRACTION: u128 = INTEGER | INTEGER >> 1;
    pub const ZERO: Zero = Zero;
    pub const INFINITY: Infinity = Infinity;

    pub fn nan() -> Self {
        Self::from_raw(Raw {
            head: TOP as u16,
            fraction: Self::NAN_FRACTION,
        })
    }

    pub fn class(self) -> Class {
        let raw = self.raw();
        match (i32::from(raw.head & !SIGN), raw.fraction & !INTEGER, raw.fraction) {
            (TOP, 0, _) => Class::Infinite,
            (TOP, ..) => Class::Nan,
            (_, _, 0) => Class::Zero,
            _ => Class::Finite,
        }
    }

    pub fn is_nan(self) -> bool {
        self.class() == Class::Nan
    }

    pub fn is_infinite(self) -> bool {
        self.class() == Class::Infinite
    }

    pub fn is_zero(self) -> bool {
        self.class() == Class::Zero
    }

    pub fn is_ordinary(self) -> bool {
        self.class() == Class::Finite
    }

    pub fn is_negative(self) -> bool {
        self.raw().head & SIGN != 0
    }

    pub fn with_sign(self, negative: bool) -> Self {
        let raw = self.raw();
        let sign = if negative { SIGN } else { 0 };
        Self::from_raw(Raw {
            head: raw.head & !SIGN | sign,
            ..raw
        })
    }

    pub fn abs(self) -> Self {
        self.with_sign(false)
    }

    pub fn parts(self) -> Parts {
        let raw = self.raw();
        let biased = i32::from(raw.head & !SIGN).max(1);
        let spare = raw.fraction.leading_zeros() as i32 - (127 - LAST);
        let spare = if raw.fraction == 0 { 0 } else { spare };
        Parts {
            negative: raw.head & SIGN != 0,
            exponent: biased - BIAS - LAST - spare,
            mantissa: raw.fraction << spare,
        }
    }

    pub fn exponent(self) -> i32 {
        self.parts().exponent + LAST
    }

    pub fn scaled(self, by: i32) -> Self {
        match self.class() {
            Class::Finite => {
                let parts = self.parts();
                Parts {
                    exponent: parts.exponent.saturating_add(by.clamp(-70_000, 70_000)),
                    ..parts
                }
                .value()
            }
            _ => self,
        }
    }

    pub fn whole(value: i64) -> Self {
        Parts {
            negative: value < 0,
            exponent: 0,
            mantissa: u128::from(value.unsigned_abs()),
        }
        .value()
    }

    pub fn fixed(exponent: i32, top_bits: u128) -> Self {
        Parts {
            negative: false,
            exponent: exponent - 127,
            mantissa: top_bits,
        }
        .value()
    }

    fn key(self) -> i128 {
        let raw = self.raw();
        let magnitude = i128::from(raw.head & !SIGN) << 112 | (raw.fraction & !INTEGER) as i128;
        match raw.head & SIGN {
            0 => magnitude,
            _ => -magnitude,
        }
    }

    pub fn next(self, up: bool) -> Self {
        let raw = self.raw();
        if self.is_zero() {
            return Self::from_raw(Raw { head: 0, fraction: 1 }).with_sign(!up);
        }
        let away = up != self.is_negative();
        let (fraction, head) = (raw.fraction, raw.head);
        let exponent = i32::from(head & !SIGN);
        let last = INTEGER | (INTEGER - 1);
        let (fraction, step) = match away {
            true if fraction == last => (INTEGER, 1),
            true if exponent == 0 && fraction == INTEGER - 1 => (INTEGER, 1),
            true => (fraction + 1, 0),
            false if exponent > 1 && fraction == INTEGER => (last, -1),
            false if exponent == 1 && fraction == INTEGER => (INTEGER - 1, -1),
            false => (fraction - 1, 0),
        };
        Self::from_raw(Raw {
            head: (exponent + step) as u16 | head & SIGN,
            fraction,
        })
    }
}

pub struct Zero;
pub struct Infinity;

impl Zero {
    pub fn with_sign(&self, negative: bool) -> Long {
        Long::from_raw(Raw {
            head: if negative { SIGN } else { 0 },
            fraction: 0,
        })
    }

    pub fn value(&self) -> Long {
        self.with_sign(false)
    }
}

impl Infinity {
    pub fn with_sign(&self, negative: bool) -> Long {
        Long::from_raw(Raw {
            head: TOP as u16 | if negative { SIGN } else { 0 },
            fraction: INTEGER,
        })
    }

    pub fn value(&self) -> Long {
        self.with_sign(false)
    }
}

impl PartialEq for Long {
    fn eq(&self, other: &Self) -> bool {
        !self.is_nan() && !other.is_nan() && self.key() == other.key()
    }
}

impl PartialOrd for Long {
    fn partial_cmp(&self, other: &Self) -> Option<core::cmp::Ordering> {
        match self.is_nan() || other.is_nan() {
            true => None,
            false => Some(self.key().cmp(&other.key())),
        }
    }
}

impl core::ops::Neg for Long {
    type Output = Self;

    fn neg(self) -> Self {
        self.with_sign(!self.is_negative())
    }
}

#[cfg(not(target_arch = "x86_64"))]
pub fn sqrt_by_digits(x: Long) -> Long {
    match x.class() {
        Class::Nan | Class::Zero => return x,
        _ if x.is_negative() => return Long::nan(),
        Class::Infinite => return x,
        Class::Finite => {}
    }
    let parts = x.parts();
    let odd = parts.exponent.rem_euclid(2);
    let (mut rest, mut root) = (0u128, 0u128);
    let digits = parts.mantissa << (14 + odd);
    for i in 0..MANTISSA_BITS + 2 {
        let pair = match i {
            0..64 => digits >> (126 - 2 * i) & 3,
            _ => 0,
        };
        rest = rest << 2 | pair;
        let trial = root << 2 | 1;
        root <<= 1;
        if rest >= trial {
            rest -= trial;
            root |= 1;
        }
    }
    let exponent = (parts.exponent - 14 - odd) / 2 + 64 - (MANTISSA_BITS as i32 + 2);
    Parts {
        negative: false,
        exponent: exponent - 1,
        mantissa: root << 1 | u128::from(rest != 0),
    }
    .value()
}
