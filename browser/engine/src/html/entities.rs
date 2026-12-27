use std::collections::HashMap;
use std::sync::OnceLock;

const SOURCE: &str = include_str!("../data/entities.txt");
const LONGEST: usize = 32;

struct Entity {
    bare: bool,
    text: String,
}

fn table() -> &'static HashMap<&'static str, Entity> {
    static TABLE: OnceLock<HashMap<&'static str, Entity>> = OnceLock::new();
    TABLE.get_or_init(|| {
        let parse = |line: &'static str| {
            let mut fields = line.split(' ');
            let (name, bare) = (fields.next()?, fields.next()? == "1");
            let codes = fields.filter_map(|f| u32::from_str_radix(f, 16).ok().and_then(char::from_u32));
            Some((
                name,
                Entity {
                    bare,
                    text: codes.collect(),
                },
            ))
        };
        SOURCE.lines().filter_map(parse).collect()
    })
}

fn numeric(text: &str) -> Option<(char, usize)> {
    let (digits, radix, prefix) = match text.strip_prefix(['x', 'X']) {
        Some(rest) => (rest, 16, 1),
        None => (text, 10, 0),
    };
    let count = digits.bytes().take_while(|b| (*b as char).is_digit(radix)).count();
    if count == 0 {
        return None;
    }
    let value = u32::from_str_radix(&digits[..count], radix).unwrap_or(u32::MAX);
    let c = match value {
        0 => char::REPLACEMENT_CHARACTER,
        0x80..=0x9f => super::encoding::decode(&[value as u8], Some("charset=windows-1252"))
            .chars()
            .next()
            .unwrap_or(char::REPLACEMENT_CHARACTER),
        _ => char::from_u32(value).unwrap_or(char::REPLACEMENT_CHARACTER),
    };
    let end = prefix + count;
    Some((c, end + usize::from(text[end..].starts_with(';'))))
}

pub fn unescape_into(out: &mut String, text: &str, in_attribute: bool) {
    let mut rest = text;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        rest = &rest[at + 1..];
        if let Some(body) = rest.strip_prefix('#') {
            match numeric(body) {
                Some((c, used)) => {
                    out.push(c);
                    rest = &body[used..];
                }
                None => out.push('&'),
            }
            continue;
        }
        let length = rest.bytes().take(LONGEST).take_while(u8::is_ascii_alphanumeric).count();
        let name = &rest[..length];
        let closed = rest[length..].starts_with(';');
        if closed && let Some(entity) = table().get(name) {
            out.push_str(&entity.text);
            rest = &rest[length + 1..];
            continue;
        }
        let shorter = (2..=length).rev().find_map(|end| {
            let entity = table().get(&name[..end]).filter(|e| e.bare)?;
            Some((entity, end))
        });
        match shorter {
            Some((entity, end)) if !in_attribute || (end == length && !rest[end..].starts_with('=')) => {
                out.push_str(&entity.text);
                rest = &rest[end..];
            }
            _ => out.push('&'),
        }
    }
    out.push_str(rest);
}
