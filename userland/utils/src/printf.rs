use std::io::Write;

use crate::util::{Status, Tool, finish, output};

fn escape(chars: &mut std::iter::Peekable<std::str::Chars>, out: &mut Vec<u8>, in_b: bool) -> bool {
    let Some(c) = chars.next() else {
        out.push(b'\\');
        return false;
    };
    match c {
        'n' => out.push(b'\n'),
        't' => out.push(b'\t'),
        'r' => out.push(b'\r'),
        'a' => out.push(7),
        'b' => out.push(8),
        'f' => out.push(12),
        'v' => out.push(11),
        '\\' => out.push(b'\\'),
        'c' if in_b => return true,
        '0'..='7' => {
            let mut value = c.to_digit(8).unwrap_or(0);
            let limit = if in_b && c == '0' { 3 } else { 2 };
            for _ in 0..limit {
                match chars.peek().and_then(|d| d.to_digit(8)) {
                    Some(d) => {
                        value = value * 8 + d;
                        chars.next();
                    }
                    None => break,
                }
            }
            out.push(value as u8);
        }
        other => {
            out.push(b'\\');
            let mut buf = [0; 4];
            out.extend_from_slice(other.encode_utf8(&mut buf).as_bytes());
        }
    }
    false
}

fn integer(tool: &mut Tool, arg: &str) -> i64 {
    if let Some(c) = arg.strip_prefix(['\'', '"']) {
        return c.chars().next().map_or(0, |c| c as i64);
    }
    let parsed = if let Some(hex) = arg.strip_prefix("0x").or_else(|| arg.strip_prefix("0X")) {
        i64::from_str_radix(hex, 16)
    } else if arg.len() > 1 && arg.starts_with('0') {
        i64::from_str_radix(&arg[1..], 8)
    } else {
        arg.parse()
    };
    parsed.unwrap_or_else(|_| {
        if !arg.is_empty() {
            tool.warn(format!("{arg}: expected numeric value"));
        }
        0
    })
}

fn pad(text: String, width: usize, left: bool, zero: bool) -> String {
    let len = text.chars().count();
    if len >= width {
        return text;
    }
    let fill = width - len;
    match (left, zero) {
        (true, _) => format!("{text}{}", " ".repeat(fill)),
        (false, true) => match text.strip_prefix('-') {
            Some(rest) => format!("-{}{rest}", "0".repeat(fill)),
            None => format!("{}{text}", "0".repeat(fill)),
        },
        (false, false) => format!("{}{text}", " ".repeat(fill)),
    }
}

pub fn printf(tool: &mut Tool, args: &[String]) -> Status {
    let args = match args.first() {
        Some(mark) if mark == "--" => &args[1..],
        _ => args,
    };
    let Some((format, mut rest)) = args.split_first() else {
        return tool.usage("format [arguments ...]");
    };
    let mut out = output();
    loop {
        let consumed_before = rest.len();
        let mut bytes = Vec::new();
        let mut chars = format.chars().peekable();
        let mut stop = false;
        while let Some(c) = chars.next() {
            match c {
                '\\' => {
                    escape(&mut chars, &mut bytes, false);
                }
                '%' if chars.peek() == Some(&'%') => {
                    chars.next();
                    bytes.push(b'%');
                }
                '%' => {
                    let mut flags = String::new();
                    while let Some(&f) = chars.peek().filter(|f| "-+ #0".contains(**f)) {
                        flags.push(f);
                        chars.next();
                    }
                    let number = |chars: &mut std::iter::Peekable<std::str::Chars>| {
                        let mut digits = String::new();
                        while let Some(&d) = chars.peek().filter(|d| d.is_ascii_digit()) {
                            digits.push(d);
                            chars.next();
                        }
                        digits.parse::<usize>().ok()
                    };
                    let width = number(&mut chars).unwrap_or(0);
                    let precision = match chars.peek() {
                        Some('.') => {
                            chars.next();
                            Some(number(&mut chars).unwrap_or(0))
                        }
                        _ => None,
                    };
                    let Some(conversion) = chars.next() else {
                        break;
                    };
                    let arg = rest.first().cloned();
                    if !rest.is_empty() {
                        rest = &rest[1..];
                    }
                    let arg = arg.unwrap_or_default();
                    let left = flags.contains('-');
                    let zero = flags.contains('0') && !left && precision.is_none();
                    let text = match conversion {
                        's' => match precision {
                            Some(p) => arg.chars().take(p).collect(),
                            None => arg,
                        },
                        'b' => {
                            let mut expanded = Vec::new();
                            let mut it = arg.chars().peekable();
                            while let Some(c) = it.next() {
                                match c {
                                    '\\' => {
                                        if escape(&mut it, &mut expanded, true) {
                                            stop = true;
                                            break;
                                        }
                                    }
                                    c => {
                                        let mut buf = [0; 4];
                                        expanded.extend_from_slice(c.encode_utf8(&mut buf).as_bytes());
                                    }
                                }
                            }
                            String::from_utf8_lossy(&expanded).into_owned()
                        }
                        'c' => arg.chars().next().map(String::from).unwrap_or_default(),
                        'd' | 'i' => {
                            let n = integer(tool, &arg);
                            let mut t = n.abs().to_string();
                            if let Some(p) = precision {
                                t = format!("{t:0>p$}");
                            }
                            match (n < 0, flags.contains('+'), flags.contains(' ')) {
                                (true, _, _) => format!("-{t}"),
                                (false, true, _) => format!("+{t}"),
                                (false, false, true) => format!(" {t}"),
                                _ => t,
                            }
                        }
                        'u' => (integer(tool, &arg) as u64).to_string(),
                        'o' => format!("{:o}", integer(tool, &arg)),
                        'x' => format!("{:x}", integer(tool, &arg)),
                        'X' => format!("{:X}", integer(tool, &arg)),
                        'f' | 'e' | 'g' => {
                            let v: f64 = arg.parse().unwrap_or(0.0);
                            let p = precision.unwrap_or(6);
                            match conversion {
                                'e' => format!("{v:.p$e}"),
                                _ => format!("{v:.p$}"),
                            }
                        }
                        other => {
                            tool.warn(format!("%{other}: invalid conversion"));
                            return 1;
                        }
                    };
                    bytes.extend_from_slice(pad(text, width, left, zero).as_bytes());
                    if stop {
                        break;
                    }
                }
                c => {
                    let mut buf = [0; 4];
                    bytes.extend_from_slice(c.encode_utf8(&mut buf).as_bytes());
                }
            }
        }
        let _ = out.write_all(&bytes);
        if stop || rest.is_empty() || rest.len() == consumed_before {
            break;
        }
    }
    finish(&mut out, tool)
}
