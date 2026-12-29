use std::rc::Rc;

use super::entities::unescape_into;
use crate::atom::Atom;

#[derive(Debug)]
pub enum Token<'a> {
    Start {
        name: Atom,
        attributes: Vec<(Atom, Rc<str>)>,
        closed: bool,
    },
    End(Atom),
    Text(&'a str),
    RawText(&'a str),
    Comment(&'a str),
    Doctype(&'a str),
}

pub struct Tokenizer<'a> {
    text: &'a str,
    at: usize,
    raw: Option<Atom>,
}

const MAX_ATTRIBUTES: usize = 512;

fn is_space(byte: u8) -> bool {
    matches!(byte, b' ' | b'\t' | b'\n' | b'\r' | 0x0c)
}

impl<'a> Tokenizer<'a> {
    pub const fn new(text: &'a str) -> Self {
        Self { text, at: 0, raw: None }
    }

    pub const fn expect_raw_text(&mut self, tag: Atom) {
        self.raw = Some(tag);
    }

    fn rest(&self) -> &'a str {
        &self.text[self.at..]
    }

    fn peek(&self) -> Option<u8> {
        self.text.as_bytes().get(self.at).copied()
    }

    fn until(&mut self, stop: impl Fn(u8) -> bool) -> &'a str {
        let rest = self.rest();
        let end = rest.bytes().position(stop).unwrap_or(rest.len());
        self.at += end;
        &rest[..end]
    }

    fn skip_spaces(&mut self) {
        self.until(|b| !is_space(b));
    }

    fn find_close(&self, tag: &str) -> usize {
        let rest = self.rest();
        let bytes = rest.as_bytes();
        let mut from = 0;
        while let Some(found) = rest[from..].find("</") {
            let start = from + found;
            let end = start + 2 + tag.len();
            let matches = bytes
                .get(start + 2..end)
                .is_some_and(|n| n.eq_ignore_ascii_case(tag.as_bytes()));
            if matches && bytes.get(end).is_none_or(|b| is_space(*b) || matches!(b, b'>' | b'/')) {
                return start;
            }
            from = start + 2;
        }
        rest.len()
    }

    fn attribute_value(&mut self) -> &'a str {
        match self.peek() {
            Some(quote @ (b'"' | b'\'')) => {
                self.at += 1;
                let value = self.until(|b| b == quote);
                self.at = (self.at + 1).min(self.text.len());
                value
            }
            _ => self.until(|b| is_space(b) || b == b'>'),
        }
    }

    fn attributes(&mut self) -> (Vec<(Atom, Rc<str>)>, bool) {
        let mut attributes: Vec<(Atom, Rc<str>)> = Vec::new();
        let mut closed = false;
        loop {
            self.skip_spaces();
            match self.peek() {
                None => return (attributes, closed),
                Some(b'>') => {
                    self.at += 1;
                    attributes.shrink_to_fit();
                    return (attributes, closed);
                }
                Some(b'/') => {
                    self.at += 1;
                    closed = self.peek() == Some(b'>');
                    continue;
                }
                _ => {}
            }
            let start = self.at;
            self.at += usize::from(self.peek() == Some(b'='));
            self.until(|b| is_space(b) || matches!(b, b'=' | b'>' | b'/'));
            let name = Atom::lower(&self.text[start..self.at]);
            self.skip_spaces();
            let mut value = String::new();
            if self.peek() == Some(b'=') {
                self.at += 1;
                self.skip_spaces();
                unescape_into(&mut value, self.attribute_value(), true);
            }
            if attributes.len() < MAX_ATTRIBUTES && !attributes.iter().any(|(n, _)| *n == name) {
                attributes.push((name, value.into()));
            }
        }
    }

    fn comment(&mut self) -> Token<'a> {
        let body = &self.rest()[4..];
        if body.starts_with('>') || body.starts_with("->") {
            self.at += 5 + usize::from(body.starts_with('-'));
            return Token::Comment("");
        }
        let (length, tail) = match (body.find("-->"), body.find("--!>")) {
            (Some(a), Some(b)) if b < a => (b, 4),
            (Some(a), _) => (a, 3),
            (None, Some(b)) => (b, 4),
            (None, None) => (body.len(), 0),
        };
        self.at += 4 + length + tail;
        Token::Comment(&body[..length])
    }

    fn markup(&mut self) -> Token<'a> {
        let rest = self.rest();
        if rest.starts_with("<!--") {
            return self.comment();
        }
        let bytes = rest.as_bytes();
        if bytes.get(1) == Some(&b'!') && rest.starts_with("<![CDATA[") {
            let body = &rest[9..];
            let end = body.find("]]>").unwrap_or(body.len());
            self.at = (self.at + 9 + end + 3).min(self.text.len());
            return Token::RawText(&body[..end]);
        }
        let is_letter = |at: usize| bytes.get(at).is_some_and(u8::is_ascii_alphabetic);
        let skipped = match bytes.get(1) {
            Some(b'!') => Some(2),
            Some(b'?') => Some(1),
            Some(b'/') if !is_letter(2) => Some(2),
            _ => None,
        };
        if let Some(skipped) = skipped {
            self.at += skipped;
            let body = self.until(|b| b == b'>');
            self.at = (self.at + 1).min(self.text.len());
            let is_doctype = body.get(..7).is_some_and(|w| w.eq_ignore_ascii_case("doctype"));
            return match is_doctype && bytes[1] == b'!' {
                true => Token::Doctype(body[7..].trim()),
                false => Token::Comment(body),
            };
        }
        let closing = bytes.get(1) == Some(&b'/');
        self.at += 1 + usize::from(closing);
        let name = Atom::lower(self.until(|b| is_space(b) || matches!(b, b'>' | b'/')));
        let (attributes, closed) = self.attributes();
        match closing {
            true => Token::End(name),
            false => Token::Start {
                name,
                attributes,
                closed,
            },
        }
    }

    fn starts_markup(rest: &[u8]) -> bool {
        match rest {
            [b'<', b'!' | b'?', ..] | [b'<', b'/', _, ..] => true,
            [b'<', next, ..] => next.is_ascii_alphabetic(),
            _ => false,
        }
    }
}

impl<'a> Iterator for Tokenizer<'a> {
    type Item = Token<'a>;

    fn next(&mut self) -> Option<Token<'a>> {
        if self.at >= self.text.len() {
            return None;
        }
        if let Some(tag) = self.raw.take() {
            let rest = self.rest();
            let end = self.find_close(&tag);
            self.at += end;
            if end > 0 {
                let body = &rest[..end];
                return Some(match tag.as_str() {
                    "title" | "textarea" => Token::Text(body),
                    _ => Token::RawText(body),
                });
            }
            return self.next();
        }
        let rest = self.rest();
        if Self::starts_markup(rest.as_bytes()) {
            return Some(self.markup());
        }
        let bytes = rest.as_bytes();
        let end = (1..bytes.len())
            .find(|i| bytes[*i] == b'<' && Self::starts_markup(&bytes[*i..]))
            .unwrap_or(bytes.len());
        self.at += end;
        Some(Token::Text(&rest[..end]))
    }
}
