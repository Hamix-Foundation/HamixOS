use crate::value::Str;

const MAX_PLAIN: f64 = 1e21;
const LEAST_PLAIN: f64 = 1e-6;

fn digits_of(value: f64) -> (String, i32) {
    let text = format!("{value:e}");
    let (mantissa, exponent) = text.split_once('e').unwrap_or((&text, "0"));
    (mantissa.replace('.', ""), exponent.parse().unwrap_or(0))
}

pub fn to_text(value: f64) -> String {
    if value.is_nan() {
        return "NaN".into();
    }
    if value == 0.0 {
        return "0".into();
    }
    if value.is_infinite() {
        return if value > 0.0 { "Infinity" } else { "-Infinity" }.into();
    }
    if value.abs() < 1e15 && value.trunc() == value {
        return (value as i64).to_string();
    }
    if (LEAST_PLAIN..MAX_PLAIN).contains(&value.abs()) {
        return value.to_string();
    }
    let (digits, exponent) = digits_of(value.abs());
    let sign = if value < 0.0 { "-" } else { "" };
    let point = if digits.len() > 1 { "." } else { "" };
    let mark = if exponent < 0 { "-" } else { "+" };
    format!("{sign}{}{point}{}e{mark}{}", &digits[..1], &digits[1..], exponent.abs())
}

pub fn to_radix(value: f64, radix: u32) -> String {
    if radix == 10 || !value.is_finite() {
        return to_text(value);
    }
    let digit = |d: f64| char::from_digit(d as u32, radix).unwrap_or('0');
    let base = f64::from(radix);
    let mut whole = value.abs().trunc();
    let mut part = value.abs().fract();
    let mut out = Vec::new();
    while whole >= 1.0 {
        out.push(digit(whole % base));
        whole = (whole / base).trunc();
    }
    if out.is_empty() {
        out.push('0');
    }
    if value < 0.0 {
        out.push('-');
    }
    out.reverse();
    if part > 0.0 {
        out.push('.');
        let mut left = 52;
        while part > 0.0 && left > 0 {
            part *= base;
            out.push(digit(part.trunc()));
            part = part.fract();
            left -= 1;
        }
    }
    out.into_iter().collect()
}

pub fn parse(text: &Str) -> f64 {
    parse_text(&text.to_string())
}

pub fn is_space(c: char) -> bool {
    c.is_whitespace() || c == '\u{feff}'
}

pub fn parse_text(text: &str) -> f64 {
    let text = text.trim_matches(is_space);
    if text.is_empty() {
        return 0.0;
    }
    let radix = match text.get(..2) {
        Some("0x" | "0X") => 16,
        Some("0o" | "0O") => 8,
        Some("0b" | "0B") => 2,
        _ => 10,
    };
    if radix != 10 {
        let digits = text[2..].chars().map(|c| c.to_digit(radix).map(f64::from));
        let value = digits.collect::<Option<Vec<_>>>().filter(|d| !d.is_empty());
        return value.map_or(f64::NAN, |d| d.iter().fold(0.0, |v, d| v * f64::from(radix) + d));
    }
    match text {
        "Infinity" | "+Infinity" => f64::INFINITY,
        "-Infinity" => f64::NEG_INFINITY,
        _ if text
            .bytes()
            .all(|b| b.is_ascii_digit() || matches!(b, b'.' | b'e' | b'E' | b'+' | b'-')) =>
        {
            text.parse().unwrap_or(f64::NAN)
        }
        _ => f64::NAN,
    }
}

pub fn parse_float(text: &str) -> f64 {
    let text = text.trim_start_matches(is_space);
    let unsigned = text.trim_start_matches(['+', '-']);
    if unsigned.starts_with("Infinity") {
        return if text.starts_with('-') {
            f64::NEG_INFINITY
        } else {
            f64::INFINITY
        };
    }
    let bytes = text.as_bytes();
    let digit = |i: usize| bytes.get(i).is_some_and(u8::is_ascii_digit);
    let mut end = usize::from(matches!(bytes.first(), Some(b'+' | b'-')));
    while digit(end) {
        end += 1;
    }
    if bytes.get(end) == Some(&b'.') {
        end += 1;
        while digit(end) {
            end += 1;
        }
    }
    if matches!(bytes.get(end), Some(b'e' | b'E')) {
        let sign = usize::from(matches!(bytes.get(end + 1), Some(b'+' | b'-')));
        if digit(end + 1 + sign) {
            end += 1 + sign;
            while digit(end) {
                end += 1;
            }
        }
    }
    text[..end].parse().unwrap_or(f64::NAN)
}

pub fn parse_int(text: &str, radix: i32) -> f64 {
    let text = text.trim_start_matches(is_space);
    let (sign, text) = match text.as_bytes().first() {
        Some(b'-') => (-1.0, &text[1..]),
        Some(b'+') => (1.0, &text[1..]),
        _ => (1.0, text),
    };
    let has_prefix = matches!(text.get(..2), Some("0x" | "0X"));
    let (radix, text) = match (radix, has_prefix) {
        (0 | 16, true) => (16, &text[2..]),
        (0, false) => (10, text),
        (2..=36, _) => (radix as u32, text),
        _ => return f64::NAN,
    };
    let mut value = 0.0;
    let mut count = 0;
    for digit in text.chars().map_while(|c| c.to_digit(radix)) {
        value = value * f64::from(radix) + f64::from(digit);
        count += 1;
    }
    if count == 0 { f64::NAN } else { sign * value }
}

pub fn to_int32(value: f64) -> i32 {
    if value.abs() < 2_147_483_648.0 {
        return value as i32;
    }
    if !value.is_finite() {
        return 0;
    }
    value.trunc().rem_euclid(4_294_967_296.0) as u32 as i32
}

pub fn to_fixed(value: f64, digits: usize) -> String {
    if value.abs() >= MAX_PLAIN || !value.is_finite() {
        return to_text(value);
    }
    let exact = format!("{:.*}", digits + 30, value.abs());
    let (whole, part) = exact.split_once('.').unwrap_or((&exact, ""));
    let rounds_up = part.as_bytes().get(digits).is_some_and(|d| *d >= b'5');
    let mut kept: Vec<u8> = whole.bytes().chain(part.bytes().take(digits)).collect();
    if rounds_up {
        let mut at = kept.len();
        loop {
            if at == 0 {
                kept.insert(0, b'1');
                break;
            }
            at -= 1;
            if kept[at] == b'9' {
                kept[at] = b'0';
            } else {
                kept[at] += 1;
                break;
            }
        }
    }
    let is_zero = kept.iter().all(|d| *d == b'0');
    let mut out: String = kept.iter().map(|b| char::from(*b)).collect();
    if digits > 0 {
        out.insert(out.len() - digits, '.');
    }
    if value < 0.0 && !is_zero {
        format!("-{out}")
    } else {
        out
    }
}

const EXACT_DIGITS: usize = 800;

fn rounded(value: f64, count: usize) -> (String, i32) {
    let exact = format!("{:.*e}", EXACT_DIGITS, value.abs());
    let (mantissa, exponent) = exact.split_once('e').unwrap_or((&exact, "0"));
    let mut exponent: i32 = exponent.parse().unwrap_or(0);
    let mut digits: Vec<u8> = mantissa.bytes().filter(u8::is_ascii_digit).collect();
    let rounds_up = digits.get(count).is_some_and(|d| *d >= b'5');
    digits.resize(count, b'0');
    if rounds_up {
        match digits.iter().rposition(|d| *d != b'9') {
            Some(at) => {
                digits[at] += 1;
                digits[at + 1..].fill(b'0');
            }
            None => {
                digits.fill(b'0');
                digits[0] = b'1';
                exponent += 1;
            }
        }
    }
    (digits.into_iter().map(char::from).collect(), exponent)
}

fn scientific(sign: &str, digits: &str, exponent: i32) -> String {
    let (first, rest) = digits.split_at(1);
    let point = if rest.is_empty() { "" } else { "." };
    format!("{sign}{first}{point}{rest}e{exponent:+}")
}

pub fn to_exponential(value: f64, digits: Option<usize>) -> String {
    if !value.is_finite() {
        return to_text(value);
    }
    let sign = if value < 0.0 { "-" } else { "" };
    let Some(count) = digits else {
        let text = format!("{value:e}");
        return match text.split_once('e') {
            Some((mantissa, exponent)) if !exponent.starts_with('-') => format!("{mantissa}e+{exponent}"),
            _ => text,
        };
    };
    let (kept, exponent) = rounded(value, count + 1);
    scientific(sign, &kept, exponent)
}

pub fn to_precision(value: f64, digits: usize) -> String {
    if !value.is_finite() {
        return to_text(value);
    }
    let sign = if value < 0.0 { "-" } else { "" };
    let (kept, exponent) = rounded(value, digits);
    if !(-6..digits as i32).contains(&exponent) {
        return scientific(sign, &kept, exponent);
    }
    if exponent < 0 {
        return format!("{sign}0.{}{kept}", "0".repeat((-exponent - 1) as usize));
    }
    let (whole, part) = kept.split_at(exponent as usize + 1);
    let point = if part.is_empty() { "" } else { "." };
    format!("{sign}{whole}{point}{part}")
}
