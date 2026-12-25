use alloc::vec::Vec;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Named {
    Alnum,
    Alpha,
    Blank,
    Cntrl,
    Digit,
    Graph,
    Lower,
    Print,
    Punct,
    Space,
    Upper,
    Xdigit,
}

impl Named {
    pub fn parse(name: &[u8]) -> Option<Self> {
        Some(match name {
            b"alnum" => Self::Alnum,
            b"alpha" => Self::Alpha,
            b"blank" => Self::Blank,
            b"cntrl" => Self::Cntrl,
            b"digit" => Self::Digit,
            b"graph" => Self::Graph,
            b"lower" => Self::Lower,
            b"print" => Self::Print,
            b"punct" => Self::Punct,
            b"space" => Self::Space,
            b"upper" => Self::Upper,
            b"xdigit" => Self::Xdigit,
            _ => return None,
        })
    }

    pub fn contains(self, c: u32) -> bool {
        let Some(ch) = char::from_u32(c) else {
            return false;
        };
        match self {
            Self::Alnum => ch.is_alphanumeric(),
            Self::Alpha => ch.is_alphabetic(),
            Self::Blank => ch == ' ' || ch == '\t',
            Self::Cntrl => ch.is_control(),
            Self::Digit => ch.is_ascii_digit(),
            Self::Graph => !ch.is_control() && !ch.is_whitespace(),
            Self::Lower => ch.is_lowercase(),
            Self::Print => !ch.is_control(),
            Self::Punct => ch.is_ascii_punctuation(),
            Self::Space => ch.is_whitespace(),
            Self::Upper => ch.is_uppercase(),
            Self::Xdigit => ch.is_ascii_hexdigit(),
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct Set {
    pub ranges: Vec<(u32, u32)>,
    pub named: Vec<Named>,
    pub negated: bool,
}

pub fn fold(c: u32) -> [u32; 2] {
    match char::from_u32(c) {
        Some(ch) => {
            let lower = ch.to_lowercase().next().unwrap_or(ch) as u32;
            let upper = ch.to_uppercase().next().unwrap_or(ch) as u32;
            [lower, upper]
        }
        None => [c, c],
    }
}

impl Set {
    fn hit(&self, c: u32) -> bool {
        self.ranges.iter().any(|&(lo, hi)| (lo..=hi).contains(&c)) || self.named.iter().any(|n| n.contains(c))
    }

    pub fn contains(&self, c: u32, ignore_case: bool) -> bool {
        let found = self.hit(c) || (ignore_case && fold(c).iter().any(|&f| self.hit(f)));
        found != self.negated
    }
}

const INVALID_BASE: u32 = 0x11_0000;

pub fn decode(text: &[u8], at: usize) -> Option<(u32, usize)> {
    let first = *text.get(at)?;
    let (len, initial) = match first {
        0x00..=0x7f => return Some((u32::from(first), 1)),
        0xc2..=0xdf => (2, u32::from(first & 0x1f)),
        0xe0..=0xef => (3, u32::from(first & 0x0f)),
        0xf0..=0xf4 => (4, u32::from(first & 0x07)),
        _ => return Some((INVALID_BASE + u32::from(first), 1)),
    };
    let tail = text.get(at + 1..at + len);
    let valid = tail.is_some_and(|t| t.iter().all(|&b| b & 0xc0 == 0x80));
    let value = tail
        .filter(|_| valid)
        .map(|t| t.iter().fold(initial, |acc, &b| acc << 6 | u32::from(b & 0x3f)));
    match value.filter(|&v| char::from_u32(v).is_some_and(|c| c.len_utf8() == len)) {
        Some(v) => Some((v, len)),
        None => Some((INVALID_BASE + u32::from(first), 1)),
    }
}
