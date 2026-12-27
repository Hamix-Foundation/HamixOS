use crate::heap::QuickSet;
use std::cell::RefCell;
use std::rc::Rc;

use crate::big::Big;

#[derive(Clone, Debug, PartialEq)]
pub enum Token {
    End,
    Name(Rc<str>, bool),
    Private(Rc<str>),
    Number(f64),
    Big(Rc<Big>),
    String(Rc<[u16]>),
    Template {
        cooked: Option<Rc<[u16]>>,
        raw: Rc<str>,
        last: bool,
    },
    Regex(Rc<str>, Rc<str>),
    Punct(&'static str),
}

#[derive(Clone, Debug)]
pub struct SyntaxError {
    pub message: String,
    pub at: u32,
}

#[derive(Clone)]
pub struct Lexer<'a> {
    pub text: &'a str,
    pub at: usize,
    pub newline: bool,
    pub start: usize,
    names: Rc<RefCell<QuickSet<Rc<str>>>>,
}

const PUNCTUATORS: [&str; 58] = [
    ">>>=", "...", "===", "!==", "**=", "<<=", ">>=", ">>>", "&&=", "||=", "??=", "=>", "==", "!=", "<=", ">=", "&&",
    "||", "??", "?.", "++", "--", "+=", "-=", "*=", "/=", "%=", "&=", "|=", "^=", "<<", ">>", "**", "{", "}", "(", ")",
    "[", "]", ";", ",", "<", ">", "+", "-", "*", "/", "%", "&", "|", "^", "!", "~", "?", ":", "=", ".", "@",
];

const EXTRA_START: [char; 4] = ['\u{2118}', '\u{212e}', '\u{309b}', '\u{309c}'];

fn is_start(c: char) -> bool {
    c.is_ascii_alphabetic()
        || c == '$'
        || c == '_'
        || (!c.is_ascii() && (c.is_alphabetic() || EXTRA_START.contains(&c)))
}

fn is_part(c: char) -> bool {
    is_start(c) || c.is_ascii_digit() || (!c.is_ascii() && !c.is_whitespace() && !c.is_control())
}

fn is_space(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\u{b}' | '\u{c}' | '\u{a0}' | '\u{feff}') || (!c.is_ascii() && c.is_whitespace())
}

const fn is_newline(c: char) -> bool {
    matches!(c, '\n' | '\r' | '\u{2028}' | '\u{2029}')
}

fn push_code(out: &mut Vec<u16>, code: u32) {
    match char::from_u32(code) {
        Some(c) => out.extend_from_slice(c.encode_utf16(&mut [0; 2])),
        None => out.push(code as u16),
    }
}

const fn starting() -> [u64; 128] {
    let mut table = [0; 128];
    let mut at = 0;
    while at < PUNCTUATORS.len() {
        table[PUNCTUATORS[at].as_bytes()[0] as usize] |= 1 << at;
        at += 1;
    }
    table
}

static STARTING: [u64; 128] = starting();
const MAX_PLAIN_DIGITS: usize = 9;

impl<'a> Lexer<'a> {
    pub fn new(text: &'a str) -> Self {
        let mut lexer = Self {
            text,
            at: 0,
            newline: false,
            start: 0,
            names: Rc::default(),
        };
        if text.starts_with("#!") {
            lexer.skip_line();
        }
        lexer
    }

    pub fn error<T>(&self, message: impl Into<String>) -> Result<T, SyntaxError> {
        Err(SyntaxError {
            message: message.into(),
            at: self.start as u32,
        })
    }

    fn peek(&self) -> Option<char> {
        let byte = *self.text.as_bytes().get(self.at)?;
        match byte.is_ascii() {
            true => Some(char::from(byte)),
            false => self.text[self.at..].chars().next(),
        }
    }

    fn byte(&self, ahead: usize) -> u8 {
        self.text.as_bytes().get(self.at + ahead).copied().unwrap_or(0)
    }

    fn bump(&mut self) -> Option<char> {
        let c = self.peek()?;
        self.at += c.len_utf8();
        Some(c)
    }

    fn skip_line(&mut self) {
        while self.peek().is_some_and(|c| !is_newline(c)) {
            self.bump();
        }
    }

    fn at_line_comment(&self) -> bool {
        let rest = &self.text[self.at..];
        rest.starts_with("//") || rest.starts_with("<!--") || self.newline && rest.starts_with("-->")
    }

    fn skip_space(&mut self) -> Result<(), SyntaxError> {
        while let Some(c) = self.peek() {
            if is_newline(c) {
                self.newline = true;
                self.bump();
            } else if is_space(c) {
                self.bump();
            } else if self.at_line_comment() {
                self.skip_line();
            } else if c == '/' && self.byte(1) == b'*' {
                self.start = self.at;
                let Some(length) = self.text[self.at + 2..].find("*/") else {
                    return self.error("Unterminated comment");
                };
                let end = self.at + length + 4;
                self.newline |= self.text[self.at..end].contains(is_newline);
                self.at = end;
            } else {
                break;
            }
        }
        Ok(())
    }

    fn hex(&mut self, digits: usize) -> Option<u32> {
        let text = self.text.get(self.at..self.at + digits)?;
        let is_hex = text.bytes().all(|b| b.is_ascii_hexdigit());
        let value = u32::from_str_radix(text, 16).ok().filter(|_| is_hex)?;
        self.at += digits;
        Some(value)
    }

    fn unicode_escape(&mut self) -> Option<u32> {
        if self.byte(0) != b'{' {
            return self.hex(4);
        }
        let end = self.text[self.at..].find('}')?;
        let value = u32::from_str_radix(&self.text[self.at + 1..self.at + end], 16).ok()?;
        self.at += end + 1;
        (value <= 0x10_ffff).then_some(value)
    }

    fn known(&mut self, start: usize) -> Rc<str> {
        let text = &self.text[start..self.at];
        if let Some(known) = self.names.borrow().get(text) {
            return known.clone();
        }
        let name: Rc<str> = text.into();
        self.names.borrow_mut().insert(name.clone());
        name
    }

    fn name(&mut self) -> Result<(Rc<str>, bool), SyntaxError> {
        let start = self.at;
        while self.byte(0).is_ascii_alphanumeric() || matches!(self.byte(0), b'_' | b'$') {
            self.at += 1;
        }
        if self.byte(0).is_ascii() && self.byte(0) != b'\\' {
            return Ok((self.known(start), false));
        }
        let mut out = String::from(&self.text[start..self.at]);
        let mut escaped = false;
        while let Some(c) = self.peek() {
            if c == '\\' && self.byte(1) == b'u' {
                self.at += 2;
                escaped = true;
                match self.unicode_escape().and_then(char::from_u32) {
                    Some(c) => out.push(c),
                    None => return self.error("Invalid Unicode escape"),
                }
            } else if is_part(c) {
                out.push(c);
                self.bump();
            } else {
                break;
            }
        }
        Ok((out.into(), escaped))
    }

    fn big(&mut self, start: usize) -> Result<Token, SyntaxError> {
        let digits = self.text[start..self.at].replace('_', "");
        self.at += 1;
        let is_octal = digits.len() > 1 && digits.starts_with('0') && digits.bytes().all(|b| b.is_ascii_digit());
        match Big::parse(&digits).filter(|_| !is_octal && !self.peek().is_some_and(is_start)) {
            Some(value) => Ok(Token::Big(Rc::new(value))),
            None => self.error("Invalid number"),
        }
    }

    fn number(&mut self) -> Result<Token, SyntaxError> {
        let radix = match (self.byte(0), self.byte(1) | 0x20) {
            (b'0', b'x') => 16,
            (b'0', b'o') => 8,
            (b'0', b'b') => 2,
            _ => 10,
        };
        if radix != 10 {
            let start = self.at;
            self.at += 2;
            let mut value = 0.0;
            let mut count = 0;
            while let Some(c) = self.peek().filter(|c| c.is_ascii_hexdigit() || *c == '_') {
                self.at += 1;
                if c == '_' {
                    continue;
                }
                let Some(digit) = c.to_digit(radix) else {
                    return self.error("Invalid number");
                };
                value = value * f64::from(radix) + f64::from(digit);
                count += 1;
            }
            return if count == 0 {
                self.error("Invalid number")
            } else if self.byte(0) == b'n' {
                self.big(start)
            } else if self.peek().is_some_and(is_start) {
                self.error("Invalid number")
            } else {
                Ok(Token::Number(value))
            };
        }
        let start = self.at;
        let digits = |lexer: &mut Self| {
            while lexer.byte(0).is_ascii_digit() || lexer.byte(0) == b'_' {
                lexer.at += 1;
            }
        };
        digits(self);
        if self.byte(0) == b'n' {
            return self.big(start);
        }
        let whole = &self.text[start..self.at];
        if whole.len() > 1 && whole.starts_with('0') && whole.bytes().all(|b| (b'0'..b'8').contains(&b)) {
            let value = whole.bytes().fold(0.0, |v, b| v * 8.0 + f64::from(b - b'0'));
            return Ok(Token::Number(value));
        }
        if self.byte(0) == b'.' {
            self.at += 1;
            digits(self);
        }
        if self.byte(0) | 0x20 == b'e' {
            let sign = usize::from(matches!(self.byte(1), b'+' | b'-'));
            if self.byte(1 + sign).is_ascii_digit() {
                self.at += 1 + sign;
                digits(self);
            }
        }
        if self.peek().is_some_and(is_start) {
            return self.error("Invalid number");
        }
        let written = &self.text[start..self.at];
        if written.len() < MAX_PLAIN_DIGITS && written.bytes().all(|b| b.is_ascii_digit()) {
            let value = written.bytes().fold(0, |v, b| v * 10 + u32::from(b - b'0'));
            return Ok(Token::Number(f64::from(value)));
        }
        match written.replace('_', "").parse() {
            Ok(value) => Ok(Token::Number(value)),
            Err(_) => self.error("Invalid number"),
        }
    }

    fn escape(&mut self, out: &mut Vec<u16>) -> Option<()> {
        let c = self.bump()?;
        match c {
            'n' => out.push(10),
            't' => out.push(9),
            'r' => out.push(13),
            'b' => out.push(8),
            'f' => out.push(12),
            'v' => out.push(11),
            '\r' if self.byte(0) == b'\n' => self.at += 1,
            c if is_newline(c) => {}
            'x' => {
                let code = self.hex(2)?;
                out.push(code as u16);
            }
            'u' => {
                let code = self.unicode_escape()?;
                push_code(out, code);
            }
            '0'..='7' => {
                let mut value = c.to_digit(8)?;
                while value < 32
                    && let Some(digit) = self.peek().and_then(|c| c.to_digit(8))
                {
                    value = value * 8 + digit;
                    self.at += 1;
                }
                out.push(value as u16);
            }
            c => push_code(out, u32::from(c)),
        }
        Some(())
    }

    fn string(&mut self, quote: char) -> Result<Token, SyntaxError> {
        self.bump();
        let rest = &self.text.as_bytes()[self.at..];
        let is_plain = |b: &u8| b.is_ascii() && !matches!(b, b'\\' | b'\n' | b'\r') && char::from(*b) != quote;
        let plain = rest.iter().position(|b| !is_plain(b)).unwrap_or(rest.len());
        let mut out: Vec<u16> = rest[..plain].iter().map(|b| u16::from(*b)).collect();
        self.at += plain;
        loop {
            match self.bump() {
                Some(c) if c == quote => return Ok(Token::String(out.into())),
                Some('\\') => {
                    if self.escape(&mut out).is_none() {
                        return self.error("Invalid escape in a string");
                    }
                }
                Some('\n' | '\r') | None => return self.error("Unterminated string"),
                Some(c) => push_code(&mut out, u32::from(c)),
            }
        }
    }

    pub fn template(&mut self) -> Result<Token, SyntaxError> {
        let mut out = Vec::new();
        let mut valid = true;
        let from = self.at;
        loop {
            let here = self.at;
            let finished = match self.bump() {
                Some('`') => Some(true),
                Some('$') if self.byte(0) == b'{' => {
                    self.at += 1;
                    Some(false)
                }
                Some('\\') => {
                    valid &= self.escape(&mut out).is_some();
                    None
                }
                Some('\r') => {
                    if self.byte(0) != b'\n' {
                        out.push(10);
                    }
                    None
                }
                Some(c) => {
                    push_code(&mut out, u32::from(c));
                    None
                }
                None => return self.error("Unterminated template"),
            };
            if let Some(last) = finished {
                return Ok(Token::Template {
                    cooked: valid.then(|| out.into()),
                    raw: self.text[from..here].replace("\r\n", "\n").into(),
                    last,
                });
            }
        }
    }

    pub fn regex(&mut self) -> Result<Token, SyntaxError> {
        self.at = self.start + 1;
        let mut in_class = false;
        loop {
            match self.bump() {
                Some('/') if !in_class => break,
                Some('[') => in_class = true,
                Some(']') => in_class = false,
                Some('\\') if self.peek().is_some_and(|c| !is_newline(c)) => {
                    self.bump();
                }
                Some(c) if !is_newline(c) => {}
                _ => return self.error("Unterminated regular expression"),
            }
        }
        let body = self.text[self.start + 1..self.at - 1].into();
        let (flags, _) = self.name()?;
        Ok(Token::Regex(body, flags))
    }

    pub fn next(&mut self) -> Result<Token, SyntaxError> {
        self.newline = self.at == 0;
        self.skip_space()?;
        self.start = self.at;
        let Some(c) = self.peek() else {
            return Ok(Token::End);
        };
        if is_start(c) || c == '\\' {
            let (name, escaped) = self.name()?;
            if name.is_empty() {
                return self.error("Unexpected character");
            }
            return Ok(Token::Name(name, escaped));
        }
        if c.is_ascii_digit() || c == '.' && self.byte(1).is_ascii_digit() {
            return self.number();
        }
        match c {
            '"' | '\'' => return self.string(c),
            '`' => {
                self.at += 1;
                return self.template();
            }
            '#' => {
                self.at += 1;
                return Ok(Token::Private(self.name()?.0));
            }
            _ => {}
        }
        let rest = &self.text.as_bytes()[self.at..];
        let mut candidates = STARTING.get(usize::from(rest[0])).copied().unwrap_or(0);
        let mut found = None;
        while candidates != 0 && found.is_none() {
            let punctuator = &PUNCTUATORS[candidates.trailing_zeros() as usize];
            found = Some(punctuator).filter(|p| rest.starts_with(p.as_bytes()));
            candidates &= candidates - 1;
        }
        match found {
            Some(&"?.") if self.byte(2).is_ascii_digit() => {
                self.at += 1;
                Ok(Token::Punct("?"))
            }
            Some(punctuator) => {
                self.at += punctuator.len();
                Ok(Token::Punct(punctuator))
            }
            None => self.error(format!("Unexpected character {c:?}")),
        }
    }
}
