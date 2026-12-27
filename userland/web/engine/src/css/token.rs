use std::fmt::Write;
use std::rc::Rc;

#[derive(Clone, Debug, PartialEq)]
pub enum Token {
    Ident(Rc<str>),
    Function(Rc<str>),
    At(Rc<str>),
    Hash(Rc<str>),
    Text(Rc<str>),
    Url(Rc<str>),
    Number(f32),
    Percent(f32),
    Dimension(f32, Rc<str>),
    Space,
    Delim(char),
    Colon,
    Semicolon,
    Comma,
    Open(char),
    Close(char),
}

struct Scanner<'a> {
    text: &'a str,
    at: usize,
}

fn is_name_start(c: char) -> bool {
    c.is_ascii_alphabetic() || c == '_' || !c.is_ascii()
}

fn is_name(c: char) -> bool {
    is_name_start(c) || c.is_ascii_digit() || c == '-'
}

impl Scanner<'_> {
    fn peek(&self, ahead: usize) -> Option<char> {
        self.text[self.at..].chars().nth(ahead)
    }

    fn byte(&self, ahead: usize) -> Option<u8> {
        self.text.as_bytes().get(self.at + ahead).copied()
    }

    fn next(&mut self) -> Option<char> {
        let c = self.peek(0)?;
        self.at += c.len_utf8();
        Some(c)
    }

    fn escape(&mut self) -> char {
        let rest = &self.text[self.at..];
        let digits = rest.bytes().take(6).take_while(u8::is_ascii_hexdigit).count();
        if digits == 0 {
            return self.next().unwrap_or(char::REPLACEMENT_CHARACTER);
        }
        let code = u32::from_str_radix(&rest[..digits], 16).unwrap_or(0);
        self.at += digits;
        if self.byte(0).is_some_and(|b| b.is_ascii_whitespace()) {
            self.at += 1;
        }
        char::from_u32(code)
            .filter(|c| *c != '\0')
            .unwrap_or(char::REPLACEMENT_CHARACTER)
    }

    fn name(&mut self) -> String {
        let mut out = String::new();
        while let Some(c) = self.peek(0) {
            if is_name(c) {
                out.push(c);
                self.at += c.len_utf8();
            } else if c == '\\' && self.byte(1).is_some_and(|b| b != b'\n') {
                self.at += 1;
                out.push(self.escape());
            } else {
                break;
            }
        }
        out
    }

    fn starts_name(&self) -> bool {
        match (self.peek(0), self.peek(1)) {
            (Some('-'), Some(c)) => is_name_start(c) || c == '-' || c == '\\',
            (Some('\\'), Some(c)) => c != '\n',
            (Some(c), _) => is_name_start(c),
            _ => false,
        }
    }

    fn starts_number(&self) -> bool {
        let digit = |i: usize| self.byte(i).is_some_and(|b| b.is_ascii_digit());
        match self.byte(0) {
            Some(b'+' | b'-') => digit(1) || (self.byte(1) == Some(b'.') && digit(2)),
            Some(b'.') => digit(1),
            _ => digit(0),
        }
    }

    fn number(&mut self) -> Token {
        let start = self.at;
        let digits = |s: &mut Self| {
            while s.byte(0).is_some_and(|b| b.is_ascii_digit()) {
                s.at += 1;
            }
        };
        if matches!(self.byte(0), Some(b'+' | b'-')) {
            self.at += 1;
        }
        digits(self);
        if self.byte(0) == Some(b'.') && self.byte(1).is_some_and(|b| b.is_ascii_digit()) {
            self.at += 1;
            digits(self);
        }
        let exponent = matches!(self.byte(0), Some(b'e' | b'E'));
        let sign = usize::from(matches!(self.byte(1), Some(b'+' | b'-')));
        if exponent && self.byte(1 + sign).is_some_and(|b| b.is_ascii_digit()) {
            self.at += 1 + sign;
            digits(self);
        }
        let value = self.text[start..self.at].parse().unwrap_or(0.0);
        if self.byte(0) == Some(b'%') {
            self.at += 1;
            return Token::Percent(value);
        }
        match self.starts_name() {
            true => Token::Dimension(value, self.name().to_ascii_lowercase().into()),
            false => Token::Number(value),
        }
    }

    fn quoted(&mut self, quote: char) -> Token {
        let mut out = String::new();
        while let Some(c) = self.next() {
            match c {
                c if c == quote => break,
                '\\' if self.byte(0) == Some(b'\n') => self.at += 1,
                '\\' => out.push(self.escape()),
                '\n' => break,
                c => out.push(c),
            }
        }
        Token::Text(out.into())
    }

    fn url(&mut self) -> Token {
        let rest = &self.text[self.at..];
        let end = rest.find(')').unwrap_or(rest.len());
        self.at = (self.at + end + 1).min(self.text.len());
        Token::Url(rest[..end].trim().into())
    }

    fn word(&mut self) -> Token {
        let name = self.name();
        if self.byte(0) != Some(b'(') {
            return Token::Ident(name.into());
        }
        self.at += 1;
        if name.eq_ignore_ascii_case("url") {
            let rest = self.text[self.at..].trim_start();
            if !rest.starts_with(['"', '\'']) {
                return self.url();
            }
        }
        Token::Function(name.to_ascii_lowercase().into())
    }

    fn token(&mut self) -> Option<Token> {
        let c = self.peek(0)?;
        if c.is_ascii_whitespace() {
            while self.byte(0).is_some_and(|b| b.is_ascii_whitespace()) {
                self.at += 1;
            }
            return Some(Token::Space);
        }
        if self.starts_number() {
            return Some(self.number());
        }
        if self.text[self.at..].starts_with("-->") {
            self.at += 3;
            return Some(Token::Space);
        }
        if self.starts_name() {
            return Some(self.word());
        }
        self.at += c.len_utf8();
        Some(match c {
            '"' | '\'' => self.quoted(c),
            '#' if self.peek(0).is_some_and(|c| is_name(c) || c == '\\') => Token::Hash(self.name().into()),
            '@' if self.starts_name() => Token::At(self.name().to_ascii_lowercase().into()),
            ':' => Token::Colon,
            ';' => Token::Semicolon,
            ',' => Token::Comma,
            '(' | '[' | '{' => Token::Open(c),
            ')' | ']' | '}' => Token::Close(c),
            '<' if self.text[self.at..].starts_with("!--") => {
                self.at += 3;
                Token::Space
            }
            c => Token::Delim(c),
        })
    }
}

pub fn tokenize(text: &str) -> Vec<Token> {
    let mut scanner = Scanner { text, at: 0 };
    let mut tokens = Vec::with_capacity(text.len() / 4);
    loop {
        if text[scanner.at..].starts_with("/*") {
            let end = text[scanner.at + 2..].find("*/").map(|e| scanner.at + e + 4);
            scanner.at = end.unwrap_or(text.len());
            continue;
        }
        match scanner.token() {
            Some(token) => tokens.push(token),
            None => return tokens,
        }
    }
}

pub fn css_text(tokens: &[Token]) -> String {
    let mut out = String::new();
    for token in tokens {
        let _ = match token {
            Token::Ident(text) => write!(out, "{text}"),
            Token::Function(name) => write!(out, "{name}("),
            Token::At(name) => write!(out, "@{name}"),
            Token::Hash(name) => write!(out, "#{name}"),
            Token::Text(text) => write!(out, "{text:?}"),
            Token::Url(url) => write!(out, "url({url})"),
            Token::Number(number) => write!(out, "{number}"),
            Token::Percent(number) => write!(out, "{number}%"),
            Token::Dimension(number, unit) => write!(out, "{number}{unit}"),
            Token::Space => write!(out, " "),
            Token::Delim(c) | Token::Open(c) | Token::Close(c) => write!(out, "{c}"),
            Token::Colon => write!(out, ":"),
            Token::Semicolon => write!(out, ";"),
            Token::Comma => write!(out, ","),
        };
    }
    out.trim().into()
}
