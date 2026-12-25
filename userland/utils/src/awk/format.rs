use super::value::{Value, byte_offset, character_count, character_length};

const EXACT_INTEGERS: f64 = 1e16;
pub const DEFAULT_CONVERSION: &[u8] = b"%.6g";
const DEFAULT_PRECISION: usize = 6;
const WIDTH_AT_MOST: usize = 1 << 20;
const PRECISION_AT_MOST: usize = 1 << 10;

pub fn number_text(n: f64, format: &[u8]) -> Vec<u8> {
    if n.fract() == 0.0 {
        return integer_text(n).into_bytes();
    }
    let format = match format.contains(&b's') {
        true => DEFAULT_CONVERSION,
        false => format,
    };
    format_values(format, &mut std::iter::once(Value::Number(n)), format)
}

fn integer_text(n: f64) -> String {
    match n.abs() < EXACT_INTEGERS {
        true => (n as i64).to_string(),
        false => format!("{n:.0}"),
    }
}

#[derive(Clone, Copy, Default)]
struct Spec {
    left: bool,
    plus: bool,
    space: bool,
    alternate: bool,
    zero: bool,
    width: usize,
    precision: Option<usize>,
}

fn special(n: f64) -> Option<&'static str> {
    match (n.is_nan(), n.is_infinite()) {
        (true, _) => Some("nan"),
        (_, true) => Some("inf"),
        _ => None,
    }
}

fn exponential(n: f64, precision: usize, alternate: bool) -> String {
    let plain = format!("{n:.precision$e}");
    let (mantissa, exponent) = plain.split_once('e').unwrap_or((&plain, "0"));
    let exponent: i32 = exponent.parse().unwrap_or(0);
    let point = if alternate && precision == 0 { "." } else { "" };
    let sign = if exponent < 0 { '-' } else { '+' };
    format!("{mantissa}{point}e{sign}{:02}", exponent.unsigned_abs())
}

fn fixed(n: f64, precision: usize, alternate: bool) -> String {
    let point = if alternate && precision == 0 { "." } else { "" };
    format!("{n:.precision$}{point}")
}

fn without_trailing_zeros(text: &str) -> String {
    let (mantissa, exponent) = text.find('e').map_or((text, ""), |at| text.split_at(at));
    let trimmed = match mantissa.contains('.') {
        true => mantissa.trim_end_matches('0').trim_end_matches('.'),
        false => mantissa,
    };
    format!("{trimmed}{exponent}")
}

fn general(n: f64, precision: usize, alternate: bool) -> String {
    let precision = precision.max(1);
    let scientific = exponential(n, precision - 1, alternate);
    let exponent: i32 = scientific
        .split_once('e')
        .and_then(|(_, e)| e.parse().ok())
        .unwrap_or(0);
    let shown = match exponent < -4 || exponent >= precision as i32 {
        true => scientific,
        false => fixed(n, (precision as i32 - 1 - exponent) as usize, alternate),
    };
    match alternate {
        true => shown,
        false => without_trailing_zeros(&shown),
    }
}

impl Spec {
    fn sign(&self, negative: bool) -> &'static str {
        match (negative, self.plus, self.space) {
            (true, ..) => "-",
            (_, true, _) => "+",
            (_, _, true) => " ",
            _ => "",
        }
    }

    fn pad(&self, out: &mut Vec<u8>, prefix: &str, body: &[u8], zero: bool) {
        let fill = self.width.saturating_sub(prefix.len() + character_count(body));
        let spaces = |out: &mut Vec<u8>| out.resize(out.len() + fill, b' ');
        if !self.left && !zero {
            spaces(out);
        }
        out.extend_from_slice(prefix.as_bytes());
        if zero && !self.left {
            out.resize(out.len() + fill, b'0');
        }
        out.extend_from_slice(body);
        if self.left {
            spaces(out);
        }
    }

    fn integer(&self, out: &mut Vec<u8>, prefix: &str, digits: String) {
        let least = self.precision.unwrap_or(1);
        let body = match (least, digits.as_str()) {
            (0, "0") => String::new(),
            _ => format!("{digits:0>least$}"),
        };
        self.pad(out, prefix, body.as_bytes(), self.zero && self.precision.is_none());
    }

    fn signed(&self, out: &mut Vec<u8>, n: f64) {
        let sign = self.sign(n.trunc() < 0.0);
        self.integer(out, sign, integer_text(n.trunc().abs()));
    }

    fn unsigned(&self, out: &mut Vec<u8>, n: f64, kind: u8) {
        let whole = if n < 0.0 { n as i64 as u64 } else { n as u64 };
        let (prefix, digits) = match kind {
            b'o' if self.alternate => ("0", format!("{whole:o}")),
            b'o' => ("", format!("{whole:o}")),
            b'x' if self.alternate && whole != 0 => ("0x", format!("{whole:x}")),
            b'x' => ("", format!("{whole:x}")),
            b'X' if self.alternate && whole != 0 => ("0X", format!("{whole:X}")),
            b'X' => ("", format!("{whole:X}")),
            _ => ("", whole.to_string()),
        };
        self.integer(out, prefix, digits);
    }

    fn real(&self, out: &mut Vec<u8>, n: f64, kind: u8) {
        let precision = self.precision.unwrap_or(DEFAULT_PRECISION);
        let sign = self.sign(n.is_sign_negative() && !n.is_nan());
        let size = n.abs();
        let body = match (special(n), kind.to_ascii_lowercase()) {
            (Some(name), _) => name.to_string(),
            (None, b'e') => exponential(size, precision, self.alternate),
            (None, b'f') => fixed(size, precision, self.alternate),
            (None, _) => general(size, precision, self.alternate),
        };
        let body = match kind.is_ascii_uppercase() {
            true => body.to_uppercase(),
            false => body,
        };
        self.pad(out, sign, body.as_bytes(), self.zero && special(n).is_none());
    }

    fn character(&self, out: &mut Vec<u8>, value: &Value) {
        match value {
            Value::Number(n) => {
                let shown = char::from_u32(*n as u32).unwrap_or(char::REPLACEMENT_CHARACTER);
                self.pad(out, "", shown.encode_utf8(&mut [0; 4]).as_bytes(), false);
            }
            other => {
                let text = other.text(b"");
                self.pad(out, "", &text[..character_length(&text)], false);
            }
        }
    }

    fn string(&self, out: &mut Vec<u8>, text: &[u8]) {
        let end = self.precision.map_or(text.len(), |p| byte_offset(text, p));
        self.pad(out, "", &text[..end], false);
    }
}

fn count(format: &[u8], at: &mut usize, values: &mut dyn Iterator<Item = Value>) -> i64 {
    if format.get(*at) == Some(&b'*') {
        *at += 1;
        return values.next().map_or(0, |v| v.number() as i64);
    }
    let mut value = 0i64;
    while let Some(digit) = format.get(*at).filter(|b| b.is_ascii_digit()) {
        value = value.saturating_mul(10).saturating_add(i64::from(digit - b'0'));
        *at += 1;
    }
    value
}

fn specification(format: &[u8], at: &mut usize, values: &mut dyn Iterator<Item = Value>) -> Spec {
    let mut spec = Spec::default();
    while let Some(flag) = format.get(*at) {
        match flag {
            b'-' => spec.left = true,
            b'+' => spec.plus = true,
            b' ' => spec.space = true,
            b'#' => spec.alternate = true,
            b'0' => spec.zero = true,
            _ => break,
        }
        *at += 1;
    }
    let width = count(format, at, values);
    spec.left |= width < 0;
    spec.width = (width.unsigned_abs() as usize).min(WIDTH_AT_MOST);
    if format.get(*at) == Some(&b'.') {
        *at += 1;
        let precision = usize::try_from(count(format, at, values)).ok();
        spec.precision = precision.map(|p| p.min(PRECISION_AT_MOST));
    }
    while matches!(format.get(*at), Some(b'l' | b'h' | b'L' | b'q')) {
        *at += 1;
    }
    spec
}

pub fn format_values(format: &[u8], values: &mut dyn Iterator<Item = Value>, conversion: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(format.len());
    let mut at = 0;
    while let Some(&byte) = format.get(at) {
        at += 1;
        if byte != b'%' {
            out.push(byte);
            continue;
        }
        let start = at - 1;
        let spec = specification(format, &mut at, values);
        let Some(&kind) = format.get(at) else {
            out.extend_from_slice(&format[start..]);
            break;
        };
        at += 1;
        let mut number = || values.next().unwrap_or_default().number();
        match kind {
            b'%' => out.push(b'%'),
            b'd' | b'i' => match number() {
                n if n.is_finite() => spec.signed(&mut out, n),
                n => spec.real(&mut out, n, b'f'),
            },
            b'o' | b'x' | b'X' | b'u' => spec.unsigned(&mut out, number(), kind),
            b'e' | b'E' | b'f' | b'F' | b'g' | b'G' => spec.real(&mut out, number(), kind),
            b'c' => spec.character(&mut out, &values.next().unwrap_or_default()),
            b's' => spec.string(&mut out, &values.next().unwrap_or_default().text(conversion)),
            _ => out.extend_from_slice(&format[start..at]),
        }
    }
    out
}
