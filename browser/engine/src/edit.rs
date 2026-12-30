use hxweb_wire::{Key, Modifiers};

pub struct Edited {
    pub text: String,
    pub caret: usize,
}

fn byte_at(text: &str, index: usize) -> usize {
    text.char_indices().nth(index).map_or(text.len(), |(i, _)| i)
}

fn line_start(chars: &[char], caret: usize) -> usize {
    chars[..caret].iter().rposition(|c| *c == '\n').map_or(0, |i| i + 1)
}

fn line_end(chars: &[char], caret: usize) -> usize {
    chars[caret..]
        .iter()
        .position(|c| *c == '\n')
        .map_or(chars.len(), |i| caret + i)
}

fn word_before(chars: &[char], caret: usize) -> usize {
    let gap = chars[..caret]
        .iter()
        .rposition(|c| c.is_alphanumeric())
        .map_or(0, |i| i + 1);
    chars[..gap]
        .iter()
        .rposition(|c| !c.is_alphanumeric())
        .map_or(0, |i| i + 1)
}

fn word_after(chars: &[char], caret: usize) -> usize {
    let word = chars[caret..]
        .iter()
        .position(|c| c.is_alphanumeric())
        .map_or(chars.len(), |i| caret + i);
    chars[word..]
        .iter()
        .position(|c| !c.is_alphanumeric())
        .map_or(chars.len(), |i| word + i)
}

pub fn letters_before(text: &str, units: usize) -> usize {
    let ends = text.chars().scan(0, |end, c| {
        *end += c.len_utf16();
        Some(*end)
    });
    ends.take_while(|end| *end <= units).count()
}

pub fn between(text: &str, one: usize, other: usize) -> &str {
    &text[byte_at(text, one.min(other))..byte_at(text, one.max(other))]
}

pub fn erase(text: &str, one: usize, other: usize) -> Edited {
    let mut out = String::from(text);
    let caret = one.min(other).min(text.chars().count());
    out.replace_range(byte_at(text, caret)..byte_at(text, one.max(other)), "");
    Edited { caret, text: out }
}

pub fn insert(text: &str, caret: usize, added: &str, limit: usize) -> Edited {
    let room = limit.saturating_sub(text.chars().count());
    let added: String = added.chars().take(room).collect();
    let mut out = String::from(text);
    let caret = caret.min(text.chars().count());
    out.insert_str(byte_at(text, caret), &added);
    Edited {
        caret: caret + added.chars().count(),
        text: out,
    }
}

pub fn apply(text: &str, caret: usize, key: Key, modifiers: Modifiers) -> Option<Edited> {
    let mut chars: Vec<char> = text.chars().collect();
    let caret = caret.min(chars.len());
    let word = modifiers.control;
    let before = if word {
        word_before(&chars, caret)
    } else {
        caret.saturating_sub(1)
    };
    let after = if word {
        word_after(&chars, caret)
    } else {
        (caret + 1).min(chars.len())
    };
    let start = line_start(&chars, caret);
    let caret = match key {
        Key::Backspace => {
            chars.drain(before..caret);
            before
        }
        Key::Delete => {
            chars.drain(caret..after);
            caret
        }
        Key::Left => before,
        Key::Right => after,
        Key::Home => start,
        Key::End => line_end(&chars, caret),
        Key::Up if start > 0 => {
            let above = line_start(&chars, start - 1);
            (above + caret - start).min(start - 1)
        }
        Key::Down => {
            let end = line_end(&chars, caret);
            match end < chars.len() {
                true => (end + 1 + caret - start).min(line_end(&chars, end + 1)),
                false => end,
            }
        }
        _ => return None,
    };
    Some(Edited {
        text: chars.into_iter().collect(),
        caret,
    })
}
