use std::cmp::Ordering;

pub const MAX_BITS: usize = 1 << 18;
const WORD: usize = 32;

#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct Big {
    negative: bool,
    words: Vec<u32>,
}

#[derive(Clone, Copy)]
pub enum Bitwise {
    And,
    Or,
    Xor,
}

fn compare(a: &[u32], b: &[u32]) -> Ordering {
    a.len().cmp(&b.len()).then_with(|| a.iter().rev().cmp(b.iter().rev()))
}

fn sum(a: &[u32], b: &[u32]) -> Vec<u32> {
    let mut out = Vec::with_capacity(a.len().max(b.len()) + 1);
    let mut carry = 0u64;
    for i in 0..a.len().max(b.len()) {
        let word = |x: &[u32]| u64::from(x.get(i).copied().unwrap_or(0));
        carry += word(a) + word(b);
        out.push(carry as u32);
        carry >>= WORD;
    }
    out.push(carry as u32);
    out
}

fn difference(large: &[u32], small: &[u32]) -> Vec<u32> {
    let mut borrow = false;
    let words = large.iter().enumerate().map(|(i, word)| {
        let (first, under) = word.overflowing_sub(small.get(i).copied().unwrap_or(0));
        let (second, again) = first.overflowing_sub(u32::from(borrow));
        borrow = under || again;
        second
    });
    words.collect()
}

fn divide_word(words: &mut [u32], by: u32) -> u32 {
    let mut rest = 0u64;
    for word in words.iter_mut().rev() {
        rest = rest << WORD | u64::from(*word);
        *word = (rest / u64::from(by)) as u32;
        rest %= u64::from(by);
    }
    rest as u32
}

fn divide(a: &[u32], b: &[u32]) -> (Vec<u32>, Vec<u32>) {
    if compare(a, b) == Ordering::Less {
        return (Vec::new(), a.to_vec());
    }
    if let [by] = b {
        let mut quotient = a.to_vec();
        let rest = divide_word(&mut quotient, *by);
        return (quotient, vec![rest]);
    }
    let shift = b[b.len() - 1].leading_zeros() as usize;
    let (mut rest, by) = (shifted_left(a, shift), shifted_left(b, shift));
    let by = trimmed(by);
    let size = by.len();
    rest.resize(a.len() + 1, 0);
    let mut quotient = vec![0; a.len() + 1 - size];
    let (top, second) = (u64::from(by[size - 1]), u64::from(by[size - 2]));
    for at in (0..quotient.len()).rev() {
        let head = u64::from(rest[at + size]) << WORD | u64::from(rest[at + size - 1]);
        let (mut guess, mut left) = (head / top, head % top);
        while guess >> WORD != 0 || guess * second > (left << WORD | u64::from(rest[at + size - 2])) {
            guess -= 1;
            left += top;
            if left >> WORD != 0 {
                break;
            }
        }
        let (mut borrow, mut carry) = (0i64, 0u64);
        for i in 0..=size {
            carry += guess * u64::from(by.get(i).copied().unwrap_or(0));
            let word = i64::from(rest[at + i]) - i64::from(carry as u32) + borrow;
            rest[at + i] = word as u32;
            borrow = word >> WORD;
            carry >>= WORD;
        }
        if borrow < 0 {
            guess -= 1;
            let mut carry = 0u64;
            for i in 0..=size {
                carry += u64::from(rest[at + i]) + u64::from(by.get(i).copied().unwrap_or(0));
                rest[at + i] = carry as u32;
                carry >>= WORD;
            }
        }
        quotient[at] = guess as u32;
    }
    (quotient, shifted_right(&rest, shift))
}

fn shifted_left(words: &[u32], by: usize) -> Vec<u32> {
    let (skip, bits) = (by / WORD, by % WORD);
    let mut out = vec![0; skip];
    let mut carry = 0u64;
    for word in words {
        carry |= u64::from(*word) << bits;
        out.push(carry as u32);
        carry >>= WORD;
    }
    out.push(carry as u32);
    out
}

fn shifted_right(words: &[u32], by: usize) -> Vec<u32> {
    let (skip, bits) = (by / WORD, by % WORD);
    let word = |i: usize| u64::from(words.get(i).copied().unwrap_or(0));
    let count = words.len().saturating_sub(skip);
    (skip..skip + count)
        .map(|i| ((word(i) | word(i + 1) << WORD) >> bits) as u32)
        .collect()
}

fn trimmed(mut words: Vec<u32>) -> Vec<u32> {
    while words.last() == Some(&0) {
        words.pop();
    }
    words
}

impl Big {
    fn new(negative: bool, words: Vec<u32>) -> Self {
        let words = trimmed(words);
        Self {
            negative: negative && !words.is_empty(),
            words,
        }
    }

    fn small(value: u32) -> Self {
        Self::new(false, vec![value])
    }

    pub fn from_bits(bits: u64, is_signed: bool) -> Self {
        let negative = is_signed && bits >> 63 == 1;
        let size = if negative { bits.wrapping_neg() } else { bits };
        Self::new(negative, vec![size as u32, (size >> WORD) as u32])
    }

    pub fn low_bits(&self) -> u64 {
        let word = |i: usize| u64::from(self.words.get(i).copied().unwrap_or(0));
        let size = word(0) | word(1) << WORD;
        if self.negative { size.wrapping_neg() } else { size }
    }

    pub fn from_number(value: f64) -> Option<Self> {
        if value.fract() != 0.0 || !value.is_finite() {
            return None;
        }
        let bits = value.abs().to_bits();
        let power = (bits >> 52) as i32 - 1075;
        let digits = bits & ((1 << 52) - 1) | 1 << 52;
        if value == 0.0 {
            return Some(Self::default());
        }
        let words = [digits as u32, (digits >> WORD) as u32];
        let words = match usize::try_from(power) {
            Ok(power) => shifted_left(&words, power),
            Err(_) => shifted_right(&words, power.unsigned_abs() as usize),
        };
        Some(Self::new(value < 0.0, words))
    }

    pub fn to_number(&self) -> f64 {
        let length = self.bits();
        let extra = length.saturating_sub(64);
        let top = Self::new(false, shifted_right(&self.words, extra)).low_bits();
        let is_exact =
            extra == 0 || shifted_left(&shifted_right(&self.words, extra), extra)[..self.words.len()] == self.words;
        let size = (top | u64::from(!is_exact)) as f64 * 2f64.powi(extra.min(2000) as i32);
        if self.negative { -size } else { size }
    }

    fn bits(&self) -> usize {
        let top = self.words.last().map_or(0, |w| WORD - w.leading_zeros() as usize);
        self.words.len().saturating_sub(1) * WORD + top
    }

    pub fn parse(text: &str) -> Option<Self> {
        let text = text.trim();
        let (negative, digits, radix) = match text.get(..2).map(str::to_ascii_lowercase).as_deref() {
            Some("0x") => (false, &text[2..], 16),
            Some("0o") => (false, &text[2..], 8),
            Some("0b") => (false, &text[2..], 2),
            _ => match text.strip_prefix('-') {
                Some(rest) => (true, rest, 10),
                None => (false, text.strip_prefix('+').unwrap_or(text), 10),
            },
        };
        if digits.is_empty() {
            return text.is_empty().then(Self::default);
        }
        if digits.len() > MAX_BITS / 4 {
            return None;
        }
        let mut words: Vec<u32> = Vec::new();
        for c in digits.chars() {
            let mut carry = u64::from(c.to_digit(radix)?);
            for word in &mut words {
                carry += u64::from(*word) * u64::from(radix);
                *word = carry as u32;
                carry >>= WORD;
            }
            if carry > 0 {
                words.push(carry as u32);
            }
        }
        Some(Self::new(negative, words))
    }

    pub fn to_text(&self, radix: u32) -> String {
        if self.is_zero() {
            return "0".into();
        }
        let mut words = self.words.clone();
        let mut digits = Vec::new();
        let step = radix.pow(5);
        while !words.is_empty() {
            let mut part = divide_word(&mut words, step);
            words = trimmed(words);
            for _ in 0..5 {
                digits.push(char::from_digit(part % radix, radix).unwrap_or('0'));
                part /= radix;
            }
        }
        while digits.last() == Some(&'0') {
            digits.pop();
        }
        digits.extend(self.negative.then_some('-'));
        digits.into_iter().rev().collect()
    }

    pub fn is_zero(&self) -> bool {
        self.words.is_empty()
    }

    pub fn negate(&self) -> Self {
        Self::new(!self.negative, self.words.clone())
    }

    pub fn invert(&self) -> Self {
        self.negate().subtract(&Self::small(1))
    }

    pub fn add(&self, other: &Self) -> Self {
        if self.negative == other.negative {
            return Self::new(self.negative, sum(&self.words, &other.words));
        }
        match compare(&self.words, &other.words) {
            Ordering::Less => Self::new(other.negative, difference(&other.words, &self.words)),
            _ => Self::new(self.negative, difference(&self.words, &other.words)),
        }
    }

    pub fn subtract(&self, other: &Self) -> Self {
        self.add(&other.negate())
    }

    pub fn multiply(&self, other: &Self) -> Option<Self> {
        if self.bits() + other.bits() > MAX_BITS {
            return None;
        }
        let mut out = vec![0u32; self.words.len() + other.words.len()];
        for (i, a) in self.words.iter().enumerate() {
            let mut carry = 0u64;
            for (j, b) in other.words.iter().enumerate() {
                carry += u64::from(out[i + j]) + u64::from(*a) * u64::from(*b);
                out[i + j] = carry as u32;
                carry >>= WORD;
            }
            out[i + other.words.len()] = carry as u32;
        }
        Some(Self::new(self.negative != other.negative, out))
    }

    pub fn divide(&self, other: &Self) -> Option<(Self, Self)> {
        if other.is_zero() {
            return None;
        }
        let (quotient, rest) = divide(&self.words, &other.words);
        Some((
            Self::new(self.negative != other.negative, quotient),
            Self::new(self.negative, rest),
        ))
    }

    pub fn power(&self, by: &Self) -> Option<Self> {
        let mut left = u32::try_from(by.low_bits())
            .ok()
            .filter(|_| !by.negative && by.words.len() < 2);
        if self.bits() < 2 {
            let is_odd = by.words.first().is_some_and(|w| w & 1 == 1);
            left = (!by.negative).then_some(if by.is_zero() { 0 } else { 2 - u32::from(is_odd) });
        }
        let mut left = left?;
        let (mut out, mut base) = (Self::small(1), self.clone());
        while left > 0 {
            if left & 1 == 1 {
                out = out.multiply(&base)?;
            }
            left >>= 1;
            if left > 0 {
                base = base.multiply(&base)?;
            }
        }
        Some(out)
    }

    pub fn shift(&self, by: &Self, is_left: bool) -> Option<Self> {
        let count = usize::try_from(by.negate_if(by.negative).low_bits())
            .ok()
            .filter(|_| by.words.len() < 3);
        if is_left != by.negative {
            let count = count.filter(|c| self.is_zero() || self.bits().saturating_add(*c) <= MAX_BITS)?;
            return Some(match self.is_zero() {
                true => Self::default(),
                false => Self::new(self.negative, shifted_left(&self.words, count)),
            });
        }
        let count = count.unwrap_or(usize::MAX).min(self.bits() + 1);
        let floor = |big: &Self| Self::new(false, shifted_right(&big.words, count));
        Some(match self.negative {
            true => floor(&self.invert()).invert(),
            false => floor(self),
        })
    }

    fn negate_if(&self, condition: bool) -> Self {
        if condition { self.negate() } else { self.clone() }
    }

    fn complement(&self, size: usize) -> Vec<u32> {
        let mut words = if self.negative {
            self.invert().words
        } else {
            self.words.clone()
        };
        words.resize(size, 0);
        if self.negative {
            words.iter_mut().for_each(|w| *w = !*w);
        }
        words
    }

    pub fn bitwise(&self, kind: Bitwise, other: &Self) -> Self {
        let size = self.words.len().max(other.words.len()) + 1;
        let pairs = self.complement(size).into_iter().zip(other.complement(size));
        let words = pairs.map(|(a, b)| match kind {
            Bitwise::And => a & b,
            Bitwise::Or => a | b,
            Bitwise::Xor => a ^ b,
        });
        Self::from_complement(words.collect())
    }

    fn from_complement(mut words: Vec<u32>) -> Self {
        if words.last().is_none_or(|w| w >> 31 == 0) {
            return Self::new(false, words);
        }
        words.iter_mut().for_each(|w| *w = !*w);
        Self::new(false, words).invert()
    }

    pub fn wrap(&self, bits: usize, is_signed: bool) -> Option<Self> {
        if bits > self.bits() && (is_signed || !self.negative) {
            return Some(self.clone());
        }
        if bits > MAX_BITS {
            return None;
        }
        let mut words = self.complement(bits.div_ceil(WORD));
        let used = bits % WORD;
        let is_set = is_signed && bits > 0 && words[(bits - 1) / WORD] >> ((bits - 1) % WORD) & 1 == 1;
        if let Some(last) = words.last_mut().filter(|_| used > 0) {
            *last = if is_set {
                *last | !0 << used
            } else {
                *last & ((1 << used) - 1)
            };
        }
        Some(match is_set {
            true => Self::from_complement(words),
            false => Self::new(false, words),
        })
    }

    pub fn compare_number(&self, other: f64) -> Option<Ordering> {
        if other.is_nan() {
            return None;
        }
        if other.is_infinite() {
            return Some(if other > 0.0 { Ordering::Less } else { Ordering::Greater });
        }
        let whole = self.cmp(&Self::from_number(other.trunc())?);
        Some(whole.then_with(|| 0f64.partial_cmp(&other.fract()).unwrap_or(Ordering::Equal)))
    }
}

impl PartialOrd for Big {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Big {
    fn cmp(&self, other: &Self) -> Ordering {
        match (self.negative, other.negative) {
            (false, true) => Ordering::Greater,
            (true, false) => Ordering::Less,
            (false, false) => compare(&self.words, &other.words),
            (true, true) => compare(&other.words, &self.words),
        }
    }
}
