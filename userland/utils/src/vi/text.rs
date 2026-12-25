const LONGEST_CHAR: usize = 4;
pub const TAB_STOP: usize = 8;

pub fn char_len(text: &[u8], at: usize) -> usize {
    let rest = &text[at.min(text.len())..text.len().min(at + LONGEST_CHAR)];
    let valid = match std::str::from_utf8(rest) {
        Ok(s) => s,
        Err(e) => std::str::from_utf8(&rest[..e.valid_up_to()]).unwrap_or(""),
    };
    valid
        .chars()
        .next()
        .map_or(usize::from(!rest.is_empty()), char::len_utf8)
}

pub fn char_at(text: &[u8], at: usize) -> Option<char> {
    let len = char_len(text, at);
    match len {
        0 => None,
        _ => std::str::from_utf8(&text[at..at + len])
            .ok()
            .and_then(|s| s.chars().next())
            .or(Some(char::REPLACEMENT_CHARACTER)),
    }
}

pub fn before(text: &[u8], at: usize) -> usize {
    (1..=LONGEST_CHAR.min(at))
        .rev()
        .find(|&n| char_len(text, at - n) == n)
        .map_or(at.saturating_sub(1), |n| at - n)
}

pub fn after(text: &[u8], at: usize) -> usize {
    at + char_len(text, at)
}

pub fn last_char(text: &[u8]) -> usize {
    before(text, text.len())
}

pub fn first_nonblank(text: &[u8]) -> usize {
    text.iter()
        .position(|b| !b.is_ascii_whitespace())
        .unwrap_or_else(|| last_char(text))
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Class {
    Blank,
    Word,
    Mark,
}

pub fn class(c: char, big: bool) -> Class {
    match c {
        c if c.is_whitespace() => Class::Blank,
        _ if big => Class::Word,
        c if c.is_alphanumeric() || c == '_' => Class::Word,
        _ => Class::Mark,
    }
}

fn push_shown(out: &mut Vec<String>, text: &[u8], at: usize) {
    let byte = text[at];
    match char_at(text, at) {
        Some('\t') => {
            let stop = (out.len() / TAB_STOP + 1) * TAB_STOP;
            out.resize(stop, String::from(" "));
        }
        Some(c) if c.is_ascii_control() => {
            out.push(String::from("^"));
            out.push(char::from((c as u8) ^ 0x40).to_string());
        }
        Some(char::REPLACEMENT_CHARACTER) if char_len(text, at) == 1 => {
            out.extend(format!("\\x{byte:02x}").chars().map(String::from));
        }
        Some(c) if c.is_control() => out.extend(c.escape_unicode().map(String::from)),
        Some(c) => out.push(c.to_string()),
        None => {}
    }
}

pub fn cells(text: &[u8]) -> Vec<String> {
    cells_to(text, text.len())
}

fn cells_to(text: &[u8], end: usize) -> Vec<String> {
    let mut out = Vec::with_capacity(end);
    let mut at = 0;
    while at < end {
        push_shown(&mut out, text, at);
        at = after(text, at);
    }
    out
}

pub fn cell_of(text: &[u8], column: usize) -> usize {
    cells_to(text, column.min(text.len())).len()
}

pub fn column_at(text: &[u8], cell: usize) -> usize {
    let mut out = Vec::new();
    let mut at = 0;
    while at < text.len() {
        push_shown(&mut out, text, at);
        if out.len() > cell {
            return at;
        }
        at = after(text, at);
    }
    last_char(text)
}
