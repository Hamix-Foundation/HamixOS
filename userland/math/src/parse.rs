pub trait Float: Copy {
    fn infinity() -> Self;
    fn not_a_number() -> Self;
    fn negate(self) -> Self;
    fn is_tiny(self) -> bool;
    fn is_infinite(self) -> bool;
    fn from_decimal(text: &str, mantissa: &[u8], exponent: i32) -> Option<Self>;
    fn from_binary(mantissa: u128, exponent: i32) -> Self;
}

macro_rules! native {
    ($ty:ident, $bits:ident) => {
        impl Float for $ty {
            fn infinity() -> Self {
                $ty::INFINITY
            }

            fn not_a_number() -> Self {
                $ty::NAN
            }

            fn negate(self) -> Self {
                -self
            }

            fn is_tiny(self) -> bool {
                self.abs() < $ty::MIN_POSITIVE
            }

            fn is_infinite(self) -> bool {
                $ty::is_infinite(self)
            }

            fn from_decimal(text: &str, _: &[u8], _: i32) -> Option<Self> {
                text.parse().ok()
            }

            fn from_binary(mantissa: u128, exponent: i32) -> Self {
                const FORMAT: Format = Format {
                    fraction_bits: $ty::MANTISSA_DIGITS as i32 - 1,
                    largest_exponent: $ty::MAX_EXP - 1,
                };
                $ty::from_bits(FORMAT.compose(mantissa, exponent) as $bits)
            }
        }
    };
}

native!(f64, u64);
native!(f32, u32);

struct Format {
    fraction_bits: i32,
    largest_exponent: i32,
}

impl Format {
    fn compose(&self, mantissa: u128, exponent: i32) -> u64 {
        if mantissa == 0 {
            return 0;
        }
        let infinity = ((2 * self.largest_exponent + 1) as u64) << self.fraction_bits;
        let leading = mantissa.leading_zeros() as i32;
        let normalized = mantissa << leading;
        let top = exponent.saturating_add(127 - leading);
        if top > self.largest_exponent {
            return infinity;
        }
        let kept = self.fraction_bits + 1 - (1 - self.largest_exponent).saturating_sub(top).max(0);
        if kept < 0 {
            return 0;
        }
        let shift = (128 - kept) as u32;
        let quotient = normalized.checked_shr(shift).unwrap_or(0) as u64;
        let remainder = normalized & (u128::MAX >> (128 - shift));
        let half = 1u128 << (shift - 1);
        let rounded = quotient + u64::from(remainder > half || (remainder == half && quotient & 1 == 1));
        match kept <= self.fraction_bits {
            true => rounded,
            false => (((top + self.largest_exponent - 1) as u64) << self.fraction_bits) + rounded,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Parsed<F> {
    pub value: F,
    pub length: usize,
    pub out_of_range: bool,
}

const EXPONENT_LIMIT: i32 = 1 << 27;

struct Cursor<'a> {
    text: &'a [u8],
    at: usize,
}

impl Cursor<'_> {
    fn peek(&self) -> u8 {
        self.text.get(self.at).copied().unwrap_or(0)
    }

    fn peek_at(&self, offset: usize) -> u8 {
        self.text.get(self.at + offset).copied().unwrap_or(0)
    }

    fn eat(&mut self, byte: u8) -> bool {
        let found = self.peek().eq_ignore_ascii_case(&byte);
        if found {
            self.at += 1;
        }
        found
    }

    fn eat_word(&mut self, word: &[u8]) -> bool {
        let found = self
            .text
            .get(self.at..self.at + word.len())
            .is_some_and(|w| w.eq_ignore_ascii_case(word));
        if found {
            self.at += word.len();
        }
        found
    }

    fn digits(&mut self, radix: u32) -> usize {
        let start = self.at;
        while (self.peek() as char).is_digit(radix) {
            self.at += 1;
        }
        self.at - start
    }

    fn exponent(&mut self, marker: u8) -> Option<i32> {
        let start = self.at;
        if !self.eat(marker) {
            return None;
        }
        let negative = self.peek() == b'-';
        if matches!(self.peek(), b'-' | b'+') {
            self.at += 1;
        }
        let digits = self.at;
        if self.digits(10) == 0 {
            self.at = start;
            return None;
        }
        let magnitude = self.text[digits..self.at]
            .iter()
            .fold(0i32, |n, &d| (n * 10 + i32::from(d - b'0')).min(EXPONENT_LIMIT));
        Some(if negative { -magnitude } else { magnitude })
    }
}

pub fn parse<F: Float>(text: &[u8]) -> Option<Parsed<F>> {
    let mut cursor = Cursor { text, at: 0 };
    while matches!(cursor.peek(), b' ' | b'\t' | b'\n' | b'\r' | 0x0b | 0x0c) {
        cursor.at += 1;
    }
    let negative = cursor.peek() == b'-';
    if matches!(cursor.peek(), b'-' | b'+') {
        cursor.at += 1;
    }
    let (value, out_of_range) = special::<F>(&mut cursor)
        .map(|v| (v, false))
        .or_else(|| hexadecimal(&mut cursor))
        .or_else(|| decimal(&mut cursor))?;
    Some(Parsed {
        value: if negative { value.negate() } else { value },
        length: cursor.at,
        out_of_range,
    })
}

fn special<F: Float>(cursor: &mut Cursor) -> Option<F> {
    if cursor.eat_word(b"infinity") || cursor.eat_word(b"inf") {
        return Some(F::infinity());
    }
    if !cursor.eat_word(b"nan") {
        return None;
    }
    if cursor.peek() == b'(' {
        let mut end = cursor.at + 1;
        while cursor
            .text
            .get(end)
            .is_some_and(|b| b.is_ascii_alphanumeric() || *b == b'_')
        {
            end += 1;
        }
        if cursor.text.get(end) == Some(&b')') {
            cursor.at = end + 1;
        }
    }
    Some(F::not_a_number())
}

fn decimal<F: Float>(cursor: &mut Cursor) -> Option<(F, bool)> {
    let start = cursor.at;
    let whole = cursor.digits(10);
    let fraction = match cursor.peek() == b'.' {
        true => {
            cursor.at += 1;
            cursor.digits(10)
        }
        false => 0,
    };
    if whole + fraction == 0 {
        cursor.at = start;
        return None;
    }
    let mantissa = &cursor.text[start..cursor.at];
    let exponent = cursor.exponent(b'e').unwrap_or(0);
    let written = core::str::from_utf8(&cursor.text[start..cursor.at]).ok()?;
    let value = F::from_decimal(written, mantissa, exponent)?;
    let nonzero = mantissa.iter().any(|d| (b'1'..=b'9').contains(d));
    let out_of_range = value.is_infinite() || (nonzero && value.is_tiny());
    Some((value, out_of_range))
}

fn hexadecimal<F: Float>(cursor: &mut Cursor) -> Option<(F, bool)> {
    let prefixed = cursor.peek() == b'0' && cursor.peek_at(1).eq_ignore_ascii_case(&b'x');
    let digit_follows = (cursor.peek_at(2) as char).is_ascii_hexdigit()
        || (cursor.peek_at(2) == b'.' && (cursor.peek_at(3) as char).is_ascii_hexdigit());
    if !prefixed || !digit_follows {
        return None;
    }
    cursor.at += 2;
    let mut mantissa = 0u128;
    let mut exponent = 0i32;
    let mut sticky = false;
    let mut point = false;
    loop {
        let byte = cursor.peek();
        if byte == b'.' && !point {
            point = true;
        } else if let Some(d) = (byte as char).to_digit(16) {
            if mantissa >> 124 == 0 {
                mantissa = mantissa << 4 | u128::from(d);
                exponent -= if point { 4 } else { 0 };
            } else {
                sticky |= d != 0;
                exponent += if point { 0 } else { 4 };
            }
        } else {
            break;
        }
        cursor.at += 1;
    }
    let scale = cursor.exponent(b'p').unwrap_or(0);
    let value = F::from_binary(mantissa | u128::from(sticky), exponent.saturating_add(scale));
    let out_of_range = value.is_infinite() || (mantissa != 0 && value.is_tiny());
    Some((value, out_of_range))
}
