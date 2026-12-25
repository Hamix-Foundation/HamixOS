use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use core::cmp::Ordering;
use core::iter::repeat_n;

use super::value::{INTEGER, LARGEST_EXPONENT, LAST, Long, Parts, SMALLEST_EXPONENT};

const DECIMAL_LIMB: u64 = 1_000_000_000;
const LIMB_DIGITS: usize = 9;
const BINARY_LIMB: u64 = 1 << 32;
const POWER_STEP: i32 = 13;
const POWER_OF_FIVE: u32 = 1_220_703_125;
const DOUBLINGS_STEP: i32 = 29;
const MOST_DIGITS: usize = 12_000;
const FARTHEST_DECIMAL_EXPONENT: i64 = 5_000;
const FARTHEST_BINARY_EXPONENT: i32 = 100_000;
const QUOTIENT_BITS: i32 = 128;

fn multiply(limbs: &mut Vec<u32>, by: u32, add: u32, radix: u64) {
    let mut carry = u64::from(add);
    for limb in limbs.iter_mut() {
        let next = u64::from(*limb) * u64::from(by) + carry;
        *limb = (next % radix) as u32;
        carry = next / radix;
    }
    while carry != 0 {
        limbs.push((carry % radix) as u32);
        carry /= radix;
    }
}

fn multiply_by_power_of_five(limbs: &mut Vec<u32>, power: i32, radix: u64) {
    for _ in 0..power / POWER_STEP {
        multiply(limbs, POWER_OF_FIVE, 0, radix);
    }
    multiply(limbs, 5u32.pow((power % POWER_STEP) as u32), 0, radix);
}

struct Decimal {
    digits: Vec<u8>,
    point: i64,
}

impl Decimal {
    fn zero() -> Self {
        Self {
            digits: Vec::new(),
            point: 1,
        }
    }

    fn of(x: Long) -> Self {
        let parts = x.parts();
        if parts.mantissa == 0 {
            return Self::zero();
        }
        let spare = parts.mantissa.trailing_zeros();
        let mut mantissa = parts.mantissa >> spare;
        let exponent = parts.exponent + spare as i32;
        let mut limbs = Vec::new();
        while mantissa != 0 {
            limbs.push((mantissa % u128::from(DECIMAL_LIMB)) as u32);
            mantissa /= u128::from(DECIMAL_LIMB);
        }
        match exponent {
            0.. => {
                for _ in 0..exponent / DOUBLINGS_STEP {
                    multiply(&mut limbs, 1 << DOUBLINGS_STEP, 0, DECIMAL_LIMB);
                }
                multiply(&mut limbs, 1 << (exponent % DOUBLINGS_STEP), 0, DECIMAL_LIMB);
            }
            _ => multiply_by_power_of_five(&mut limbs, -exponent, DECIMAL_LIMB),
        }
        let padded: Vec<u8> = limbs.iter().rev().flat_map(|&limb| limb_digits(limb)).collect();
        let leading = padded.iter().take_while(|&&digit| digit == b'0').count();
        let digits = padded[leading..].to_vec();
        Self {
            point: digits.len() as i64 + i64::from(exponent.min(0)),
            digits,
        }
    }

    fn rounded(&self, keep: i64) -> Self {
        let Ok(keep) = usize::try_from(keep) else {
            return Self::zero();
        };
        let (head, tail) = self.digits.split_at(keep.min(self.digits.len()));
        let up = match tail.split_first() {
            None => false,
            Some((first, rest)) => match first.cmp(&b'5') {
                Ordering::Less => false,
                Ordering::Greater => true,
                Ordering::Equal => {
                    rest.iter().any(|&digit| digit != b'0') || head.last().is_some_and(|digit| digit & 1 == 1)
                }
            },
        };
        let mut digits = head.to_vec();
        let mut point = self.point;
        if up {
            let nines = digits.iter().rev().take_while(|&&digit| digit == b'9').count();
            let kept = digits.len() - nines;
            digits[kept..].fill(b'0');
            match kept.checked_sub(1) {
                Some(last) => digits[last] += 1,
                None => {
                    digits.insert(0, b'1');
                    point += 1;
                }
            }
        }
        Self { digits, point }
    }

    fn at(&self, place: i64) -> char {
        let digit = usize::try_from(place).ok().and_then(|place| self.digits.get(place));
        digit.map_or('0', |&digit| char::from(digit))
    }

    fn text(&self, from: i64, whole: i64, precision: usize) -> String {
        let mut text: String = (from..whole).map(|place| self.at(place)).collect();
        if precision != 0 {
            text.push('.');
            text.extend((whole..whole.saturating_add(precision as i64)).map(|place| self.at(place)));
        }
        text
    }
}

fn limb_digits(limb: u32) -> [u8; LIMB_DIGITS] {
    let mut digits = [b'0'; LIMB_DIGITS];
    let mut left = limb;
    for digit in digits.iter_mut().rev() {
        *digit += (left % 10) as u8;
        left /= 10;
    }
    digits
}

pub fn fixed(x: Long, precision: usize) -> String {
    let exact = Decimal::of(x);
    let rounded = exact.rounded(exact.point.saturating_add(precision as i64));
    rounded.text(rounded.point.min(1) - 1, rounded.point, precision)
}

pub fn scientific(x: Long, precision: usize) -> String {
    let rounded = Decimal::of(x).rounded((precision as i64).saturating_add(1));
    format!("{}e{}", rounded.text(0, 1, precision), rounded.point - 1)
}

fn bits(limbs: &[u32]) -> i64 {
    let used = limbs.iter().rposition(|&limb| limb != 0).map_or(0, |at| at + 1);
    match used {
        0 => 0,
        _ => used as i64 * 32 - i64::from(limbs[used - 1].leading_zeros()),
    }
}

fn shifted_left(limbs: &[u32], by: i64) -> Vec<u32> {
    let mut out: Vec<u32> = repeat_n(0, by as usize / 32).chain(limbs.iter().copied()).collect();
    multiply(&mut out, 1 << (by % 32), 0, BINARY_LIMB);
    out
}

fn is_less(a: &[u32], b: &[u32]) -> bool {
    a.iter().rev().lt(b.iter().rev())
}

fn subtract(from: &mut [u32], what: &[u32]) {
    let mut borrowed = false;
    for (from, &what) in from.iter_mut().zip(what) {
        let (less, first) = from.overflowing_sub(what);
        let (less, second) = less.overflowing_sub(u32::from(borrowed));
        *from = less;
        borrowed = first || second;
    }
}

fn double(limbs: &mut [u32]) {
    let mut carry = 0;
    for limb in limbs {
        let next = *limb >> 31;
        *limb = *limb << 1 | carry;
        carry = next;
    }
}

fn quotient(mut above: Vec<u32>, mut below: Vec<u32>) -> Parts {
    let mut distance = bits(&above) - bits(&below);
    match distance {
        0.. => below = shifted_left(&below, distance),
        _ => above = shifted_left(&above, -distance),
    }
    let length = above.len().max(below.len()) + 1;
    above.resize(length, 0);
    below.resize(length, 0);
    if is_less(&above, &below) {
        double(&mut above);
        distance -= 1;
    }
    let mut mantissa = 0u128;
    for _ in 0..QUOTIENT_BITS {
        mantissa <<= 1;
        if !is_less(&above, &below) {
            subtract(&mut above, &below);
            mantissa |= 1;
        }
        double(&mut above);
    }
    Parts {
        negative: false,
        exponent: distance as i32 - (QUOTIENT_BITS - 1),
        mantissa: mantissa | u128::from(bits(&above) != 0),
    }
}

fn from_digits(written: &[u8], exponent: i32) -> Long {
    let fraction = written.iter().rev().position(|&byte| byte == b'.').unwrap_or(0);
    let mut digits: Vec<u8> = written
        .iter()
        .filter(|&&byte| byte != b'.')
        .skip_while(|&&digit| digit == b'0')
        .map(|digit| digit - b'0')
        .collect();
    let trailing = digits.iter().rev().take_while(|&&digit| digit == 0).count();
    digits.truncate(digits.len() - trailing);
    let mut power = i64::from(exponent) - fraction as i64 + trailing as i64;
    let size = digits.len() as i64 + power;
    if digits.is_empty() || size < -FARTHEST_DECIMAL_EXPONENT {
        return Long::ZERO.value();
    }
    if size > FARTHEST_DECIMAL_EXPONENT {
        return Long::INFINITY.value();
    }
    if digits.len() > MOST_DIGITS {
        power += (digits.len() - MOST_DIGITS) as i64;
        digits.truncate(MOST_DIGITS);
        digits[MOST_DIGITS - 1] |= 1;
    }
    let mut above = Vec::new();
    for &digit in &digits {
        multiply(&mut above, 10, u32::from(digit), BINARY_LIMB);
    }
    let mut below = Vec::from([1]);
    let scaled = if power < 0 { &mut below } else { &mut above };
    multiply_by_power_of_five(scaled, power.unsigned_abs() as i32, BINARY_LIMB);
    let parts = quotient(above, below);
    Parts {
        exponent: parts.exponent + power as i32,
        ..parts
    }
    .value()
}

impl hxmath::Float for Long {
    fn infinity() -> Self {
        Self::INFINITY.value()
    }

    fn not_a_number() -> Self {
        Self::nan()
    }

    fn negate(self) -> Self {
        self.with_sign(!self.is_negative())
    }

    fn is_infinite(self) -> bool {
        Long::is_infinite(self)
    }

    fn is_tiny(self) -> bool {
        self.is_zero() || self.exponent() < SMALLEST_EXPONENT
    }

    fn from_decimal(_: &str, mantissa: &[u8], exponent: i32) -> Option<Self> {
        Some(from_digits(mantissa, exponent))
    }

    fn from_binary(mantissa: u128, exponent: i32) -> Self {
        Parts {
            negative: false,
            exponent: exponent.clamp(-FARTHEST_BINARY_EXPONENT, FARTHEST_BINARY_EXPONENT),
            mantissa,
        }
        .value()
    }
}

const _: () = assert!(LARGEST_EXPONENT < FARTHEST_BINARY_EXPONENT);
const FRACTION_DIGITS: u32 = (LAST as u32).div_ceil(4);

pub struct Binary {
    pub exponent: i32,
    pub fraction: u128,
    pub digits: usize,
    pub is_zero: bool,
}

pub fn binary(x: Long) -> Binary {
    let parts = x.parts();
    let is_zero = parts.mantissa == 0;
    Binary {
        exponent: if is_zero { 0 } else { parts.exponent + LAST },
        fraction: (parts.mantissa & !INTEGER) << (4 * FRACTION_DIGITS - LAST as u32),
        digits: FRACTION_DIGITS as usize,
        is_zero,
    }
}
