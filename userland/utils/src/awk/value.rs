use std::cmp::Ordering;
use std::rc::Rc;

use super::format::number_text;

pub type Text = Rc<[u8]>;

#[derive(Clone, Default)]
pub enum Value {
    #[default]
    Unset,
    Number(f64),
    Text(Text),
    Input(Text),
}

pub fn text(value: impl AsRef<[u8]>) -> Value {
    Value::Text(Rc::from(value.as_ref()))
}

pub fn input(value: &[u8]) -> Value {
    Value::Input(Rc::from(value))
}

pub fn truth(yes: bool) -> Value {
    Value::Number(f64::from(u8::from(yes)))
}

fn numeric_prefix(text: &[u8]) -> (f64, usize) {
    let start = text.iter().take_while(|b| b.is_ascii_whitespace()).count();
    let digits = |from: usize| text[from..].iter().take_while(|b| b.is_ascii_digit()).count();
    let mut end = start + usize::from(matches!(text.get(start), Some(b'+' | b'-')));
    let whole = digits(end);
    end += whole;
    let mut fraction = 0;
    if text.get(end) == Some(&b'.') {
        fraction = digits(end + 1);
        end += usize::from(whole + fraction > 0) + fraction;
    }
    if whole + fraction == 0 {
        return (0.0, 0);
    }
    if matches!(text.get(end), Some(b'e' | b'E')) {
        let signed = end + 1 + usize::from(matches!(text.get(end + 1), Some(b'+' | b'-')));
        if signed <= text.len() && digits(signed) > 0 {
            end = signed + digits(signed);
        }
    }
    let value = std::str::from_utf8(&text[start..end]).ok().and_then(|t| t.parse().ok());
    (value.unwrap_or(0.0), end)
}

pub fn looks_numeric(text: &[u8]) -> Option<f64> {
    let (value, used) = numeric_prefix(text);
    (used > 0 && text[used..].iter().all(u8::is_ascii_whitespace)).then_some(value)
}

impl Value {
    pub fn number(&self) -> f64 {
        match self {
            Self::Unset => 0.0,
            Self::Number(n) => *n,
            Self::Text(t) | Self::Input(t) => numeric_prefix(t).0,
        }
    }

    pub fn text(&self, format: &[u8]) -> Text {
        match self {
            Self::Unset => Rc::from(&b""[..]),
            Self::Number(n) => Rc::from(number_text(*n, format)),
            Self::Text(t) | Self::Input(t) => t.clone(),
        }
    }

    pub fn is_true(&self) -> bool {
        match self {
            Self::Unset => false,
            Self::Number(n) => *n != 0.0,
            Self::Text(t) => !t.is_empty(),
            Self::Input(t) => looks_numeric(t).map_or(!t.is_empty(), |n| n != 0.0),
        }
    }

    fn as_numeric(&self) -> Option<f64> {
        match self {
            Self::Unset => Some(0.0),
            Self::Number(n) => Some(*n),
            Self::Input(t) => looks_numeric(t),
            Self::Text(_) => None,
        }
    }

    pub fn compare(&self, other: &Self, format: &[u8]) -> Option<Ordering> {
        match (self.as_numeric(), other.as_numeric()) {
            (Some(a), Some(b)) => a.partial_cmp(&b),
            _ => Some(self.text(format).cmp(&other.text(format))),
        }
    }
}

pub fn character_length(text: &[u8]) -> usize {
    let width = match text.first() {
        Some(0xc2..=0xdf) => 2,
        Some(0xe0..=0xef) => 3,
        Some(0xf0..=0xf4) => 4,
        _ => 1,
    };
    match text.get(..width) {
        Some(bytes) if std::str::from_utf8(bytes).is_ok() => width,
        _ => 1.min(text.len()),
    }
}

pub fn characters(text: &[u8]) -> impl Iterator<Item = &[u8]> {
    let mut rest = text;
    std::iter::from_fn(move || {
        let (one, after) = rest.split_at(character_length(rest));
        rest = after;
        (!one.is_empty()).then_some(one)
    })
}

pub fn character_count(text: &[u8]) -> usize {
    match text.is_ascii() {
        true => text.len(),
        false => characters(text).count(),
    }
}

pub fn byte_offset(text: &[u8], character: usize) -> usize {
    match text.is_ascii() {
        true => character.min(text.len()),
        false => characters(text).take(character).map(<[u8]>::len).sum(),
    }
}
