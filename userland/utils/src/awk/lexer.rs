use std::rc::Rc;

use super::pattern::escaped;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Keyword {
    Begin,
    End,
    Function,
    If,
    Else,
    While,
    For,
    Do,
    Break,
    Continue,
    Next,
    NextFile,
    Exit,
    Return,
    Delete,
    In,
    Getline,
    Print,
    Printf,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Builtin {
    Length,
    Substr,
    Index,
    Split,
    Sub,
    Gsub,
    Match,
    Sprintf,
    Sin,
    Cos,
    Atan2,
    Exp,
    Log,
    Sqrt,
    Int,
    Rand,
    Srand,
    ToLower,
    ToUpper,
    System,
    Close,
    Fflush,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Token {
    Number(f64),
    Text(Rc<[u8]>),
    Pattern(Rc<[u8]>),
    Name(String),
    Called(String),
    Key(Keyword),
    Builtin(Builtin),
    Sign(&'static str),
    Newline,
    End,
}

const KEYWORDS: [(&str, Keyword); 20] = [
    ("BEGIN", Keyword::Begin),
    ("END", Keyword::End),
    ("function", Keyword::Function),
    ("func", Keyword::Function),
    ("if", Keyword::If),
    ("else", Keyword::Else),
    ("while", Keyword::While),
    ("for", Keyword::For),
    ("do", Keyword::Do),
    ("break", Keyword::Break),
    ("continue", Keyword::Continue),
    ("next", Keyword::Next),
    ("nextfile", Keyword::NextFile),
    ("exit", Keyword::Exit),
    ("return", Keyword::Return),
    ("delete", Keyword::Delete),
    ("in", Keyword::In),
    ("getline", Keyword::Getline),
    ("print", Keyword::Print),
    ("printf", Keyword::Printf),
];

const BUILTINS: [(&str, Builtin); 22] = [
    ("length", Builtin::Length),
    ("substr", Builtin::Substr),
    ("index", Builtin::Index),
    ("split", Builtin::Split),
    ("sub", Builtin::Sub),
    ("gsub", Builtin::Gsub),
    ("match", Builtin::Match),
    ("sprintf", Builtin::Sprintf),
    ("sin", Builtin::Sin),
    ("cos", Builtin::Cos),
    ("atan2", Builtin::Atan2),
    ("exp", Builtin::Exp),
    ("log", Builtin::Log),
    ("sqrt", Builtin::Sqrt),
    ("int", Builtin::Int),
    ("rand", Builtin::Rand),
    ("srand", Builtin::Srand),
    ("tolower", Builtin::ToLower),
    ("toupper", Builtin::ToUpper),
    ("system", Builtin::System),
    ("close", Builtin::Close),
    ("fflush", Builtin::Fflush),
];

const SIGNS: [&str; 40] = [
    "**=", "&&", "||", "++", "--", "+=", "-=", "*=", "/=", "%=", "^=", "**", "==", "<=", ">=", "!=", ">>", "!~", "{",
    "}", "(", ")", "[", "]", ";", ",", "+", "-", "*", "/", "%", "^", "!", "<", ">", "|", "?", ":", "~", "=",
];

fn canonical(sign: &'static str) -> &'static str {
    match sign {
        "**" => "^",
        "**=" => "^=",
        other => other,
    }
}

pub fn unescape(source: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(source.len());
    let mut at = 0;
    while let Some(&byte) = source.get(at) {
        at += 1;
        if byte != b'\\' {
            out.push(byte);
            continue;
        }
        match (escaped(source, &mut at), source.get(at)) {
            (Some(control), _) => out.push(control),
            (None, Some(b'\n')) => at += 1,
            (None, Some(&plain)) => {
                at += 1;
                if !matches!(plain, b'"' | b'\\' | b'/') {
                    out.push(b'\\');
                }
                out.push(plain);
            }
            (None, None) => out.push(b'\\'),
        }
    }
    out
}

struct Lexer<'a> {
    source: &'a [u8],
    at: usize,
    line: usize,
}

impl<'a> Lexer<'a> {
    fn rest(&self) -> &'a [u8] {
        &self.source[self.at..]
    }

    fn take_while(&mut self, keep: impl Fn(u8) -> bool) -> &'a [u8] {
        let rest = self.rest();
        let taken = rest.iter().take_while(|&&b| keep(b)).count();
        self.at += taken;
        &rest[..taken]
    }

    fn skip_blanks(&mut self) {
        loop {
            self.take_while(|b| matches!(b, b' ' | b'\t' | b'\r'));
            match self.rest() {
                [b'#', ..] => {
                    self.take_while(|b| b != b'\n');
                }
                [b'\\', b'\n', ..] => {
                    self.at += 2;
                    self.line += 1;
                }
                [b'\\', b'\r', b'\n', ..] => {
                    self.at += 3;
                    self.line += 1;
                }
                _ => return,
            }
        }
    }

    fn quoted(&mut self, end: u8, what: &str) -> Result<&'a [u8], String> {
        self.at += 1;
        let start = self.at;
        let mut in_bracket = false;
        while let Some(&byte) = self.source.get(self.at) {
            self.at += 1;
            match byte {
                b'\\' => {
                    self.line += usize::from(self.source.get(self.at) == Some(&b'\n'));
                    self.at += 1;
                }
                b'\n' => break,
                b'[' if end == b'/' && !in_bracket => {
                    in_bracket = true;
                    self.at += usize::from(self.source.get(self.at) == Some(&b'^'));
                    self.at += usize::from(self.source.get(self.at) == Some(&b']'));
                }
                b']' => in_bracket = false,
                b if b == end && !in_bracket => return Ok(&self.source[start..self.at - 1]),
                _ => {}
            }
        }
        Err(format!("line {}: unterminated {what}", self.line))
    }

    fn number(&mut self) -> Token {
        let start = self.at;
        self.take_while(|b| b.is_ascii_digit());
        if self.rest().first() == Some(&b'.') {
            self.at += 1;
            self.take_while(|b| b.is_ascii_digit());
        }
        if let [b'e' | b'E', after @ ..] = self.rest() {
            let signed = usize::from(matches!(after.first(), Some(b'+' | b'-')));
            if after.get(signed).is_some_and(u8::is_ascii_digit) {
                self.at += 1 + signed;
                self.take_while(|b| b.is_ascii_digit());
            }
        }
        let shown = std::str::from_utf8(&self.source[start..self.at]).unwrap_or("0");
        Token::Number(shown.parse().unwrap_or(0.0))
    }

    fn word(&mut self) -> Token {
        let word = self.take_while(|b| b.is_ascii_alphanumeric() || b == b'_');
        let word = String::from_utf8_lossy(word).into_owned();
        if let Some((_, key)) = KEYWORDS.iter().find(|(name, _)| *name == word) {
            return Token::Key(*key);
        }
        if let Some((_, builtin)) = BUILTINS.iter().find(|(name, _)| *name == word) {
            return Token::Builtin(*builtin);
        }
        match self.rest().first() {
            Some(b'(') => Token::Called(word),
            _ => Token::Name(word),
        }
    }

    fn next(&mut self, previous: Option<&Token>) -> Result<Token, String> {
        self.skip_blanks();
        let rest = self.rest();
        let Some(&first) = rest.first() else {
            return Ok(Token::End);
        };
        match first {
            b'\n' => {
                self.at += 1;
                self.line += 1;
                Ok(Token::Newline)
            }
            b'"' => self.quoted(b'"', "string").map(|t| Token::Text(Rc::from(unescape(t)))),
            b'/' if !ends_operand(previous) => self
                .quoted(b'/', "regular expression")
                .map(|t| Token::Pattern(Rc::from(t))),
            b'0'..=b'9' => Ok(self.number()),
            b'.' if rest.get(1).is_some_and(u8::is_ascii_digit) => Ok(self.number()),
            b'a'..=b'z' | b'A'..=b'Z' | b'_' => Ok(self.word()),
            b'$' => {
                self.at += 1;
                Ok(Token::Sign("$"))
            }
            _ => {
                let sign = SIGNS.iter().find(|s| rest.starts_with(s.as_bytes()));
                let sign = sign.ok_or_else(|| format!("line {}: unexpected character", self.line))?;
                self.at += sign.len();
                Ok(Token::Sign(canonical(sign)))
            }
        }
    }
}

fn ends_operand(previous: Option<&Token>) -> bool {
    matches!(
        previous,
        Some(
            Token::Number(_)
                | Token::Text(_)
                | Token::Pattern(_)
                | Token::Name(_)
                | Token::Builtin(_)
                | Token::Sign(")" | "]" | "$" | "++" | "--")
        )
    )
}

pub fn tokens(source: &[u8]) -> Result<Vec<(Token, usize)>, String> {
    let mut lexer = Lexer { source, at: 0, line: 1 };
    let mut out: Vec<(Token, usize)> = Vec::new();
    loop {
        let line = lexer.line;
        let token = lexer.next(out.last().map(|(t, _)| t))?;
        let last = token == Token::End;
        out.push((token, line));
        if last {
            return Ok(out);
        }
    }
}
