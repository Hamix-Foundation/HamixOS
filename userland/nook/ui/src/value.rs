use alloc::vec::Vec;

use hxdraw::Color;

pub fn split_top(text: &str, separator: char) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut depth = 0usize;
    let mut start = 0;
    for (i, c) in text.char_indices() {
        match c {
            '(' => depth += 1,
            ')' => depth = depth.saturating_sub(1),
            c if c == separator && depth == 0 => {
                parts.push(text[start..i].trim());
                start = i + c.len_utf8();
            }
            _ => {}
        }
    }
    parts.push(text[start..].trim());
    parts.retain(|p| !p.is_empty());
    parts
}

pub fn words(text: &str) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut depth = 0usize;
    let mut start = None;
    for (i, c) in text.char_indices() {
        match c {
            '(' => depth += 1,
            ')' => depth = depth.saturating_sub(1),
            c if c.is_whitespace() && depth == 0 => {
                if let Some(s) = start.take() {
                    parts.push(&text[s..i]);
                }
                continue;
            }
            _ => {}
        }
        start.get_or_insert(i);
    }
    parts.extend(start.map(|s| &text[s..]));
    parts
}

pub fn function<'a>(text: &'a str, name: &str) -> Option<&'a str> {
    let rest = text.trim().strip_prefix(name)?.trim_start().strip_prefix('(')?;
    rest.strip_suffix(')')
}

fn round(value: f32) -> i32 {
    match value < 0.0 {
        true => (value - 0.5) as i32,
        false => (value + 0.5) as i32,
    }
}

const ROOT_FONT_SIZE: f32 = 16.0;

pub fn length(word: &str, font_size: u32) -> Option<i32> {
    let word = word.trim();
    if word == "0" {
        return Some(0);
    }
    let units = [("px", 1.0), ("rem", ROOT_FONT_SIZE), ("em", font_size as f32)];
    let (number, scale) = units
        .iter()
        .find_map(|&(unit, scale)| word.strip_suffix(unit).map(|n| (n, scale)))?;
    number.parse::<f32>().ok().map(|n| round(n * scale))
}

pub fn unsigned(word: &str, font_size: u32) -> Option<u32> {
    length(word, font_size).and_then(|v| u32::try_from(v).ok())
}

fn hex_digit(c: u8) -> Option<u8> {
    (c as char).to_digit(16).map(|d| d as u8)
}

pub fn hex(digits: &str) -> Option<Color> {
    let bytes = digits.as_bytes();
    let nibbles: Option<Vec<u8>> = bytes.iter().map(|&b| hex_digit(b)).collect();
    let n = nibbles?;
    let (r, g, b, a) = match n.len() {
        3 => (n[0] * 17, n[1] * 17, n[2] * 17, 255),
        4 => (n[0] * 17, n[1] * 17, n[2] * 17, n[3] * 17),
        6 => (n[0] << 4 | n[1], n[2] << 4 | n[3], n[4] << 4 | n[5], 255),
        8 => (n[0] << 4 | n[1], n[2] << 4 | n[3], n[4] << 4 | n[5], n[6] << 4 | n[7]),
        _ => return None,
    };
    Some(Color::rgba(r, g, b, a))
}

fn channel(word: &str) -> Option<u8> {
    let value = match word.strip_suffix('%') {
        Some(p) => p.trim().parse::<f32>().ok()? * 2.55,
        None => word.trim().parse::<f32>().ok()?,
    };
    Some(round(value.clamp(0.0, 255.0)) as u8)
}

fn opacity(word: &str) -> Option<u8> {
    let value = match word.strip_suffix('%') {
        Some(p) => p.trim().parse::<f32>().ok()? / 100.0,
        None => word.trim().parse::<f32>().ok()?,
    };
    Some(round(value.clamp(0.0, 1.0) * 255.0) as u8)
}

fn functional(args: &str) -> Option<Color> {
    let flat: Vec<&str> = args
        .split([',', '/'])
        .flat_map(str::split_whitespace)
        .filter(|w| !w.is_empty())
        .collect();
    let (r, g, b) = (channel(flat.first()?)?, channel(flat.get(1)?)?, channel(flat.get(2)?)?);
    let a = match flat.get(3) {
        Some(w) => opacity(w)?,
        None => 255,
    };
    (flat.len() <= 4).then(|| Color::rgba(r, g, b, a))
}

fn mix_part(part: &str, current: Color) -> Option<(Color, Option<u32>)> {
    let part = part.trim();
    match part.rsplit_once(' ') {
        Some((colour, share)) if share.ends_with('%') => {
            let share = share.strip_suffix('%')?.trim().parse::<f32>().ok()?;
            Some((
                color(colour, current)?,
                Some(round(share.clamp(0.0, 100.0) * 2.56) as u32),
            ))
        }
        _ => Some((color(part, current)?, None)),
    }
}

fn mixed(args: &str, current: Color) -> Option<Color> {
    let parts = split_top(args, ',');
    let [space, first, second] = parts.as_slice() else {
        return None;
    };
    if space.trim() != "in srgb" {
        return None;
    }
    let (a, a_share) = mix_part(first, current)?;
    let (b, b_share) = mix_part(second, current)?;
    let full = 256;
    let weight = match (a_share, b_share) {
        (Some(s), _) => s,
        (None, Some(s)) => full - s.min(full),
        (None, None) => full / 2,
    };
    Some(b.mix(a, weight.min(full)))
}

pub fn color(word: &str, current: Color) -> Option<Color> {
    let word = word.trim();
    if let Some(digits) = word.strip_prefix('#') {
        return hex(digits);
    }
    if let Some(args) = function(word, "rgba").or_else(|| function(word, "rgb")) {
        return functional(args);
    }
    if let Some(args) = function(word, "color-mix") {
        return mixed(args, current);
    }
    Some(match word.to_ascii_lowercase().as_str() {
        "transparent" => Color::TRANSPARENT,
        "currentcolor" => current,
        "black" => Color::BLACK,
        "white" => Color::WHITE,
        "red" => Color::rgb(0xff, 0, 0),
        "green" => Color::rgb(0, 0x80, 0),
        "blue" => Color::rgb(0, 0, 0xff),
        "gray" | "grey" => Color::rgb(0x80, 0x80, 0x80),
        _ => return None,
    })
}
