use alloc::string::String;
use alloc::vec::Vec;
use core::fmt::Write;

pub fn parse_ipv4(text: &[u8]) -> Option<[u8; 4]> {
    let mut out = [0u8; 4];
    let mut parts = text.split(|&b| b == b'.');
    for slot in &mut out {
        let part = parts.next()?;
        if part.is_empty()
            || part.len() > 3
            || !part.iter().all(u8::is_ascii_digit)
            || (part.len() > 1 && part[0] == b'0')
        {
            return None;
        }
        *slot = u8::try_from(part.iter().fold(0u32, |v, &d| v * 10 + u32::from(d - b'0'))).ok()?;
    }
    parts.next().is_none().then_some(out)
}

pub fn parse_legacy_ipv4(text: &[u8]) -> Option<[u8; 4]> {
    let parts: Vec<&[u8]> = text.split(|&b| b == b'.').collect();
    if parts.is_empty() || parts.len() > 4 {
        return None;
    }
    let mut values = Vec::new();
    for part in &parts {
        let (digits, radix) = match part {
            [b'0', b'x' | b'X', rest @ ..] => (rest, 16),
            [b'0', rest @ ..] if !rest.is_empty() => (rest, 8),
            _ => (*part, 10),
        };
        if digits.is_empty() && radix != 8 {
            return None;
        }
        let mut value: u64 = 0;
        for &d in digits.iter() {
            let digit = char::from(d).to_digit(radix)?;
            value = value.checked_mul(u64::from(radix))?.checked_add(u64::from(digit))?;
            if value > u64::from(u32::MAX) {
                return None;
            }
        }
        values.push(value as u32);
    }
    let last = values.len() - 1;
    let tail_bits = 8 * (4 - last as u32);
    if values[..last].iter().any(|&v| v > 0xff) || (tail_bits < 32 && values[last] >> tail_bits != 0) {
        return None;
    }
    let combined = values[..last]
        .iter()
        .enumerate()
        .fold(values[last], |acc, (i, &v)| acc | v << (24 - 8 * i as u32));
    Some(combined.to_be_bytes())
}

pub fn parse_ipv6(text: &[u8]) -> Option<[u8; 16]> {
    let (head, tail, compressed) = match text.windows(2).position(|w| w == b"::") {
        Some(at) => (&text[..at], &text[at + 2..], true),
        None => (text, &text[..0], false),
    };
    if compressed && tail.windows(2).any(|w| w == b"::") {
        return None;
    }
    let groups = |part: &[u8]| -> Option<Vec<u16>> {
        if part.is_empty() {
            return Some(Vec::new());
        }
        let pieces: Vec<&[u8]> = part.split(|&b| b == b':').collect();
        let mut out = Vec::new();
        for (i, piece) in pieces.iter().enumerate() {
            if i + 1 == pieces.len() && piece.contains(&b'.') {
                let v4 = parse_ipv4(piece)?;
                out.push(u16::from_be_bytes([v4[0], v4[1]]));
                out.push(u16::from_be_bytes([v4[2], v4[3]]));
                continue;
            }
            if piece.is_empty() || piece.len() > 4 {
                return None;
            }
            out.push(u16::from_str_radix(core::str::from_utf8(piece).ok()?, 16).ok()?);
        }
        Some(out)
    };
    let (front, back) = (groups(head)?, groups(tail)?);
    let total = front.len() + back.len();
    if (compressed && total > 7) || (!compressed && total != 8) {
        return None;
    }
    let mut words = [0u16; 8];
    words[..front.len()].copy_from_slice(&front);
    words[8 - back.len()..].copy_from_slice(&back);
    let mut out = [0u8; 16];
    for (i, w) in words.iter().enumerate() {
        out[2 * i..2 * i + 2].copy_from_slice(&w.to_be_bytes());
    }
    Some(out)
}

pub fn format_ipv4(a: [u8; 4]) -> String {
    let mut s = String::new();
    let _ = write!(s, "{}.{}.{}.{}", a[0], a[1], a[2], a[3]);
    s
}

pub fn format_ipv6(a: [u8; 16]) -> String {
    let words: Vec<u16> = a.chunks(2).map(|c| u16::from_be_bytes([c[0], c[1]])).collect();
    let mapped = words[..5].iter().all(|&w| w == 0) && words[5] == 0xffff;
    if mapped {
        return alloc::format!("::ffff:{}", format_ipv4([a[12], a[13], a[14], a[15]]));
    }
    let compatible = words[..6].iter().all(|&w| w == 0) && words[6] != 0;
    if compatible {
        return alloc::format!("::{}", format_ipv4([a[12], a[13], a[14], a[15]]));
    }
    let (mut best, mut best_len, mut run, mut run_len) = (0, 0, 0, 0);
    for (i, &w) in words.iter().enumerate() {
        match w {
            0 => {
                if run_len == 0 {
                    run = i;
                }
                run_len += 1;
                if run_len > best_len {
                    (best, best_len) = (run, run_len);
                }
            }
            _ => run_len = 0,
        }
    }
    let mut s = String::new();
    let mut i = 0;
    while i < 8 {
        if best_len >= 2 && i == best {
            s.push_str("::");
            i += best_len;
            continue;
        }
        if !s.is_empty() && !s.ends_with(':') {
            s.push(':');
        }
        let _ = write!(s, "{:x}", words[i]);
        i += 1;
    }
    s
}
