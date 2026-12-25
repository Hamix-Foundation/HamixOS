use std::collections::HashMap;
use std::sync::{Arc, OnceLock};

use crate::syntax::{
    Arm, Assign, Command, HereDoc, Item, Param, ParamOp, Part, Redir, RedirOp, Simple, Word, is_name, literal_text,
};

#[derive(Debug)]
pub enum ParseError {
    Incomplete,
    Syntax(String),
}

type Parsed<T> = Result<T, ParseError>;

#[derive(Clone, Debug)]
enum Token {
    Word(Word, String),
    IoNumber(i32),
    Op(&'static str),
    Newline,
    Eof,
}

const OPERATORS: [&str; 17] = [
    "&&", "||", ";;", "<<-", "<<", "<&", "<>", ">>", ">&", ">|", ";", "&", "|", "(", ")", "<", ">",
];

static END: Token = Token::Eof;

const RESERVED: [&str; 16] = [
    "if", "then", "else", "elif", "fi", "do", "done", "case", "esac", "while", "until", "for", "{", "}", "!", "in",
];

struct Pending {
    slot: Arc<OnceLock<HereDoc>>,
    delimiter: String,
    strip: bool,
    quoted: bool,
}

pub type Aliases = Arc<HashMap<String, String>>;

struct Expansion {
    name: String,
    end: usize,
    blank: bool,
}

pub struct Parser {
    chars: Vec<char>,
    origins: Vec<usize>,
    source_len: usize,
    aliases: Aliases,
    expanding: Vec<Expansion>,
    pos: usize,
    peeked: Option<(Token, usize)>,
    last_end: usize,
    pending: Vec<Pending>,
}

fn is_meta(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\n' | ';' | '&' | '|' | '<' | '>' | '(' | ')')
}

fn is_special_param(c: char) -> bool {
    matches!(c, '@' | '*' | '#' | '?' | '-' | '$' | '!' | '0'..='9')
}

fn describe(token: &Token) -> String {
    match token {
        Token::Word(_, raw) => raw.clone(),
        Token::IoNumber(n) => n.to_string(),
        Token::Op(op) => (*op).to_string(),
        Token::Newline => "newline".into(),
        Token::Eof => "end of file".into(),
    }
}

fn unexpected(token: &Token) -> ParseError {
    match token {
        Token::Eof => ParseError::Incomplete,
        other => ParseError::Syntax(format!("syntax error near unexpected '{}'", describe(other))),
    }
}

fn reserved(token: &Token) -> Option<&str> {
    match token {
        Token::Word(word, raw) => literal_text(word).filter(|&t| t == raw && RESERVED.contains(&t)),
        _ => None,
    }
}

fn tilde(mut word: Word) -> Word {
    let Some(Part::Literal(text)) = word.first() else {
        return word;
    };
    if !text.starts_with('~') {
        return word;
    }
    let (prefix, rest) = match text.find('/') {
        Some(at) => (text[1..at].to_string(), text[at..].to_string()),
        None if word.len() == 1 => (text[1..].to_string(), String::new()),
        None => return word,
    };
    let mut parts = vec![Part::Tilde(prefix)];
    if !rest.is_empty() {
        parts.push(Part::Literal(rest));
    }
    parts.extend(word.drain(1..));
    parts
}

fn assignment(word: &Word, raw: &str) -> Option<Assign> {
    let at = raw.find('=')?;
    let name = &raw[..at];
    if !is_name(name) {
        return None;
    }
    let Some(Part::Literal(first)) = word.first() else {
        return None;
    };
    let rest = first.strip_prefix(name)?.strip_prefix('=')?;
    let mut value = Vec::new();
    if !rest.is_empty() {
        value.push(Part::Literal(rest.to_string()));
    }
    value.extend(word[1..].iter().cloned());
    Some(Assign {
        name: name.to_string(),
        value: tilde(value),
    })
}

fn delimiter(raw: &str) -> (String, bool) {
    let quoted = raw.contains(['\'', '"', '\\']);
    (
        raw.chars().filter(|c| !matches!(c, '\'' | '"' | '\\')).collect(),
        quoted,
    )
}

impl Parser {
    pub fn new(text: &str) -> Self {
        let chars: Vec<char> = text.chars().collect();
        Self {
            origins: (0..chars.len()).collect(),
            source_len: chars.len(),
            chars,
            aliases: Aliases::default(),
            expanding: Vec::new(),
            pos: 0,
            peeked: None,
            last_end: 0,
            pending: Vec::new(),
        }
    }

    pub fn with_aliases(mut self, aliases: &Aliases) -> Self {
        self.aliases = Arc::clone(aliases);
        self
    }

    fn position(&self) -> usize {
        match &self.peeked {
            Some((_, start)) => *start,
            None => self.pos,
        }
    }

    pub fn offset(&self) -> usize {
        self.origins.get(self.position()).copied().unwrap_or(self.source_len)
    }

    fn alias_at(&mut self, command_word: bool) -> Parsed<Option<String>> {
        if self.aliases.is_empty() {
            return Ok(None);
        }
        self.peek()?;
        let Some((Token::Word(word, raw), start)) = &self.peeked else {
            return Ok(None);
        };
        let (start, plain) = (*start, literal_text(word) == Some(raw));
        let name = raw.clone();
        let follows_blank = self.expanding.iter().any(|e| e.blank && e.end <= start);
        self.expanding.retain(|e| e.end > start);
        if !command_word && !follows_blank {
            return Ok(None);
        }
        let active = self.expanding.iter().any(|e| e.name == name);
        Ok((plain && !active && self.aliases.contains_key(&name)).then_some(name))
    }

    fn expand_aliases(&mut self, command_word: bool) -> Parsed<()> {
        let mut command_word = command_word;
        while let Some(name) = self.alias_at(command_word)? {
            command_word = true;
            let Some((_, start)) = self.peeked.take() else {
                break;
            };
            let value: Vec<char> = self.aliases[&name].chars().collect();
            let origin = self.origins.get(self.pos).copied().unwrap_or(self.source_len);
            let added = value.len();
            let removed = self.pos - start;
            let blank = value.last().is_some_and(|&c| c == ' ' || c == '\t');
            self.chars.splice(start..self.pos, value);
            self.origins.splice(start..self.pos, std::iter::repeat_n(origin, added));
            let end = self.pos;
            for e in &mut self.expanding {
                e.end = match e.end >= end {
                    true => e.end + added - removed,
                    false => start + added,
                };
            }
            self.expanding.push(Expansion {
                name,
                end: start + added,
                blank,
            });
            self.pos = start;
        }
        Ok(())
    }

    fn skip_blanks(&mut self) {
        while let Some(&c) = self.chars.get(self.pos) {
            match c {
                ' ' | '\t' => self.pos += 1,
                '\\' if self.chars.get(self.pos + 1) == Some(&'\n') => self.pos += 2,
                '#' => {
                    while self.chars.get(self.pos).is_some_and(|&c| c != '\n') {
                        self.pos += 1;
                    }
                }
                _ => break,
            }
        }
    }

    fn lex(&mut self) -> Parsed<Token> {
        self.skip_blanks();
        let Some(&c) = self.chars.get(self.pos) else {
            return Ok(Token::Eof);
        };
        if c == '\n' {
            self.pos += 1;
            self.read_here_documents()?;
            return Ok(Token::Newline);
        }
        for op in OPERATORS {
            if op
                .chars()
                .enumerate()
                .all(|(i, o)| self.chars.get(self.pos + i) == Some(&o))
            {
                self.pos += op.len();
                return Ok(Token::Op(op));
            }
        }
        let (word, raw) = self.read_word(None)?;
        if !raw.is_empty()
            && raw.chars().all(|c| c.is_ascii_digit())
            && matches!(self.chars.get(self.pos), Some('<' | '>'))
            && let Ok(n) = raw.parse()
        {
            return Ok(Token::IoNumber(n));
        }
        Ok(Token::Word(word, raw))
    }

    fn peek(&mut self) -> Parsed<&Token> {
        if self.peeked.is_none() {
            self.skip_blanks();
            let start = self.pos;
            let token = self.lex()?;
            self.peeked = Some((token, start));
        }
        match &self.peeked {
            Some((token, _)) => Ok(token),
            None => Ok(&END),
        }
    }

    fn next(&mut self) -> Parsed<Token> {
        self.peek()?;
        self.last_end = self.pos;
        Ok(self.peeked.take().map_or(Token::Eof, |(token, _)| token))
    }

    fn read_here_documents(&mut self) -> Parsed<()> {
        for pending in std::mem::take(&mut self.pending) {
            let mut body = String::new();
            loop {
                if self.pos >= self.chars.len() {
                    return Err(ParseError::Incomplete);
                }
                let start = self.pos;
                while self.chars.get(self.pos).is_some_and(|&c| c != '\n') {
                    self.pos += 1;
                }
                let mut line: String = self.chars[start..self.pos].iter().collect();
                self.pos = (self.pos + 1).min(self.chars.len());
                if pending.strip {
                    line = line.trim_start_matches('\t').to_string();
                }
                if line == pending.delimiter {
                    break;
                }
                body.push_str(&line);
                body.push('\n');
            }
            let word = match pending.quoted {
                true => vec![Part::Quoted(body)],
                false => Parser::new(&body).read_double(None, false)?,
            };
            let _ = pending.slot.set(HereDoc { body: word });
        }
        Ok(())
    }

    fn read_word(&mut self, terminator: Option<char>) -> Parsed<(Word, String)> {
        let start = self.pos;
        let mut parts = Vec::new();
        let mut literal = String::new();
        let flush = |literal: &mut String, parts: &mut Word| {
            if !literal.is_empty() {
                parts.push(Part::Literal(std::mem::take(literal)));
            }
        };
        while let Some(&c) = self.chars.get(self.pos) {
            if terminator == Some(c) || (terminator.is_none() && is_meta(c)) {
                break;
            }
            match c {
                '\\' => {
                    self.pos += 1;
                    match self.chars.get(self.pos) {
                        None => literal.push('\\'),
                        Some('\n') => self.pos += 1,
                        Some(&n) => {
                            flush(&mut literal, &mut parts);
                            parts.push(Part::Quoted(n.to_string()));
                            self.pos += 1;
                        }
                    }
                }
                '\'' => {
                    flush(&mut literal, &mut parts);
                    self.pos += 1;
                    let begin = self.pos;
                    while self.chars.get(self.pos).is_some_and(|&c| c != '\'') {
                        self.pos += 1;
                    }
                    if self.pos >= self.chars.len() {
                        return Err(ParseError::Incomplete);
                    }
                    parts.push(Part::Quoted(self.chars[begin..self.pos].iter().collect()));
                    self.pos += 1;
                }
                '"' => {
                    flush(&mut literal, &mut parts);
                    self.pos += 1;
                    let inner = self.read_double(Some('"'), true)?;
                    parts.push(Part::Double(inner));
                }
                '$' => match self.read_dollar()? {
                    Some(part) => {
                        flush(&mut literal, &mut parts);
                        parts.push(part);
                    }
                    None => {
                        literal.push('$');
                        self.pos += 1;
                    }
                },
                '`' => {
                    flush(&mut literal, &mut parts);
                    parts.push(self.read_backquote(false)?);
                }
                _ => {
                    literal.push(c);
                    self.pos += 1;
                }
            }
        }
        flush(&mut literal, &mut parts);
        Ok((parts, self.chars[start..self.pos].iter().collect()))
    }

    fn read_double(&mut self, end: Option<char>, in_quotes: bool) -> Parsed<Word> {
        let mut parts = Vec::new();
        let mut literal = String::new();
        loop {
            let Some(&c) = self.chars.get(self.pos) else {
                if end.is_some() {
                    return Err(ParseError::Incomplete);
                }
                break;
            };
            if Some(c) == end {
                self.pos += 1;
                break;
            }
            match c {
                '\\' => match self.chars.get(self.pos + 1) {
                    Some('\n') => self.pos += 2,
                    Some(&n) if matches!(n, '$' | '`' | '\\') || (in_quotes && n == '"') => {
                        literal.push(n);
                        self.pos += 2;
                    }
                    _ => {
                        literal.push('\\');
                        self.pos += 1;
                    }
                },
                '$' => match self.read_dollar()? {
                    Some(part) => {
                        if !literal.is_empty() {
                            parts.push(Part::Literal(std::mem::take(&mut literal)));
                        }
                        parts.push(part);
                    }
                    None => {
                        literal.push('$');
                        self.pos += 1;
                    }
                },
                '`' => {
                    if !literal.is_empty() {
                        parts.push(Part::Literal(std::mem::take(&mut literal)));
                    }
                    parts.push(self.read_backquote(in_quotes)?);
                }
                _ => {
                    literal.push(c);
                    self.pos += 1;
                }
            }
        }
        if !literal.is_empty() {
            parts.push(Part::Literal(literal));
        }
        Ok(parts)
    }

    fn read_backquote(&mut self, in_quotes: bool) -> Parsed<Part> {
        self.pos += 1;
        let mut raw = String::new();
        loop {
            let Some(&c) = self.chars.get(self.pos) else {
                return Err(ParseError::Incomplete);
            };
            self.pos += 1;
            match c {
                '`' => break,
                '\\' => match self.chars.get(self.pos) {
                    Some(&n) if matches!(n, '$' | '`' | '\\') || (in_quotes && n == '"') => {
                        raw.push(n);
                        self.pos += 1;
                    }
                    _ => raw.push('\\'),
                },
                _ => raw.push(c),
            }
        }
        let program = Parser::new(&raw).parse_program().map_err(|e| match e {
            ParseError::Incomplete => ParseError::Syntax("unterminated command substitution".into()),
            other => other,
        })?;
        Ok(Part::Command(Arc::new(program)))
    }

    fn read_arithmetic(&mut self) -> Parsed<Part> {
        self.pos += 3;
        let start = self.pos;
        let mut depth = 0usize;
        loop {
            match self.chars.get(self.pos) {
                None => return Err(ParseError::Incomplete),
                Some('(') => depth += 1,
                Some(')') if depth == 0 && self.chars.get(self.pos + 1) == Some(&')') => break,
                Some(')') if depth == 0 => {
                    return Err(ParseError::Syntax("bad arithmetic expansion".into()));
                }
                Some(')') => depth -= 1,
                _ => {}
            }
            self.pos += 1;
        }
        let text: String = self.chars[start..self.pos].iter().collect();
        self.pos += 2;
        Ok(Part::Arith(Parser::new(&text).read_double(None, false)?))
    }

    fn read_substitution(&mut self) -> Parsed<Part> {
        self.pos += 2;
        let body = self.list(&[], true)?;
        match self.next()? {
            Token::Op(")") => {}
            other => return Err(unexpected(&other)),
        }
        Ok(Part::Command(Arc::new(body)))
    }

    fn read_dollar(&mut self) -> Parsed<Option<Part>> {
        let Some(&next) = self.chars.get(self.pos + 1) else {
            return Ok(None);
        };
        match next {
            '(' if self.chars.get(self.pos + 2) == Some(&'(') => self.read_arithmetic().map(Some),
            '(' => self.read_substitution().map(Some),
            '{' => self.read_braced().map(Some),
            c if is_special_param(c) => {
                self.pos += 2;
                Ok(Some(plain(c.to_string())))
            }
            c if c == '_' || c.is_ascii_alphabetic() => {
                self.pos += 1;
                let start = self.pos;
                while self
                    .chars
                    .get(self.pos)
                    .is_some_and(|&c| c == '_' || c.is_ascii_alphanumeric())
                {
                    self.pos += 1;
                }
                Ok(Some(plain(self.chars[start..self.pos].iter().collect())))
            }
            _ => Ok(None),
        }
    }

    fn read_param_name(&mut self) -> Parsed<String> {
        let start = self.pos;
        match self.chars.get(self.pos) {
            Some(c) if c.is_ascii_digit() => {
                while self.chars.get(self.pos).is_some_and(char::is_ascii_digit) {
                    self.pos += 1;
                }
            }
            Some(&c) if is_special_param(c) => self.pos += 1,
            Some(&c) if c == '_' || c.is_ascii_alphabetic() => {
                while self
                    .chars
                    .get(self.pos)
                    .is_some_and(|&c| c == '_' || c.is_ascii_alphanumeric())
                {
                    self.pos += 1;
                }
            }
            None => return Err(ParseError::Incomplete),
            _ => return Err(ParseError::Syntax("bad substitution".into())),
        }
        Ok(self.chars[start..self.pos].iter().collect())
    }

    fn read_braced(&mut self) -> Parsed<Part> {
        self.pos += 2;
        let length = self.chars.get(self.pos) == Some(&'#')
            && self
                .chars
                .get(self.pos + 1)
                .is_some_and(|&c| c != '}' && (is_special_param(c) || c == '_' || c.is_ascii_alphabetic()));
        if length {
            self.pos += 1;
        }
        let name = self.read_param_name()?;
        let at = |p: &Self, i: usize| p.chars.get(p.pos + i).copied();
        let (op, colon, used) = match (at(self, 0), at(self, 1)) {
            (Some('}'), _) => (ParamOp::Plain, false, 0),
            _ if length => return Err(ParseError::Syntax("bad substitution".into())),
            (Some(':'), Some('-')) => (ParamOp::Default, true, 2),
            (Some(':'), Some('=')) => (ParamOp::Assign, true, 2),
            (Some(':'), Some('?')) => (ParamOp::Error, true, 2),
            (Some(':'), Some('+')) => (ParamOp::Alternative, true, 2),
            (Some('-'), _) => (ParamOp::Default, false, 1),
            (Some('='), _) => (ParamOp::Assign, false, 1),
            (Some('?'), _) => (ParamOp::Error, false, 1),
            (Some('+'), _) => (ParamOp::Alternative, false, 1),
            (Some('%'), Some('%')) => (ParamOp::LargestSuffix, false, 2),
            (Some('%'), _) => (ParamOp::SmallestSuffix, false, 1),
            (Some('#'), Some('#')) => (ParamOp::LargestPrefix, false, 2),
            (Some('#'), _) => (ParamOp::SmallestPrefix, false, 1),
            (None, _) => return Err(ParseError::Incomplete),
            _ => return Err(ParseError::Syntax("bad substitution".into())),
        };
        self.pos += used;
        let word = match op {
            ParamOp::Plain => Vec::new(),
            _ => self.read_word(Some('}'))?.0,
        };
        match self.chars.get(self.pos) {
            Some('}') => self.pos += 1,
            None => return Err(ParseError::Incomplete),
            Some(_) => return Err(ParseError::Syntax("bad substitution".into())),
        }
        let op = if length { ParamOp::Length } else { op };
        Ok(Part::Param(Box::new(Param { name, op, colon, word })))
    }

    fn skip_newlines(&mut self) -> Parsed<()> {
        while matches!(self.peek()?, Token::Newline) {
            self.next()?;
        }
        Ok(())
    }

    fn expect(&mut self, word: &str) -> Parsed<()> {
        let token = self.next()?;
        match reserved(&token) == Some(word) {
            true => Ok(()),
            false => Err(unexpected(&token)),
        }
    }

    fn peek_reserved(&mut self) -> Parsed<Option<String>> {
        Ok(reserved(self.peek()?).map(str::to_string))
    }

    pub fn parse_line(&mut self) -> Parsed<Option<Command>> {
        self.skip_newlines()?;
        if matches!(self.peek()?, Token::Eof) {
            return Ok(None);
        }
        let list = self.list(&[], false)?;
        match self.next()? {
            Token::Newline | Token::Eof => Ok(Some(list)),
            other => Err(unexpected(&other)),
        }
    }

    pub fn parse_program(&mut self) -> Parsed<Command> {
        let list = self.list(&[], true)?;
        match self.next()? {
            Token::Eof => Ok(list),
            other => Err(unexpected(&other)),
        }
    }

    fn list(&mut self, stops: &[&str], multiline: bool) -> Parsed<Command> {
        let mut items = Vec::new();
        loop {
            if multiline {
                self.skip_newlines()?;
            }
            let token = self.peek()?;
            let stop = match token {
                Token::Eof | Token::Newline | Token::Op(")" | ";;") => true,
                other => reserved(other).is_some_and(|r| stops.contains(&r)),
            };
            if stop {
                break;
            }
            let start = self.position();
            let command = self.and_or()?;
            let text: String = self.chars[start..self.last_end].iter().collect();
            let mut item = Item {
                command,
                background: false,
                text: text.trim().to_string(),
            };
            match self.peek()? {
                Token::Op("&") => {
                    self.next()?;
                    item.background = true;
                }
                Token::Op(";") => {
                    self.next()?;
                }
                Token::Newline if multiline => {}
                _ => {
                    items.push(item);
                    break;
                }
            }
            items.push(item);
        }
        if multiline && items.is_empty() {
            let token = self.peek()?.clone();
            return Err(unexpected(&token));
        }
        Ok(Command::List(items))
    }

    fn and_or(&mut self) -> Parsed<Command> {
        let mut left = self.pipeline()?;
        loop {
            let and = match self.peek()? {
                Token::Op("&&") => true,
                Token::Op("||") => false,
                _ => return Ok(left),
            };
            self.next()?;
            self.skip_newlines()?;
            let right = Box::new(self.pipeline()?);
            left = match and {
                true => Command::And(Box::new(left), right),
                false => Command::Or(Box::new(left), right),
            };
        }
    }

    fn pipeline(&mut self) -> Parsed<Command> {
        let negate = self.peek_reserved()?.as_deref() == Some("!");
        if negate {
            self.next()?;
        }
        let mut stages = vec![self.command()?];
        while matches!(self.peek()?, Token::Op("|")) {
            self.next()?;
            self.skip_newlines()?;
            stages.push(self.command()?);
        }
        match (negate, stages.len()) {
            (false, 1) => Ok(stages.remove(0)),
            _ => Ok(Command::Pipeline { negate, stages }),
        }
    }

    fn function_follows(&self) -> bool {
        let mut at = self.pos;
        let skip = |at: &mut usize| {
            while matches!(self.chars.get(*at), Some(' ' | '\t')) {
                *at += 1;
            }
        };
        skip(&mut at);
        if self.chars.get(at) != Some(&'(') {
            return false;
        }
        at += 1;
        skip(&mut at);
        self.chars.get(at) == Some(&')')
    }

    fn function_name(&mut self) -> Parsed<Option<String>> {
        let name = match self.peek()? {
            Token::Word(word, raw) if is_name(raw) && literal_text(word) == Some(raw) => Some(raw.clone()),
            _ => None,
        };
        Ok(name.filter(|_| self.function_follows()))
    }

    fn command(&mut self) -> Parsed<Command> {
        self.expand_aliases(true)?;
        if let Some(name) = self.function_name()? {
            self.peeked = None;
            while self.chars.get(self.pos).is_some_and(|&c| c != ')') {
                self.pos += 1;
            }
            self.pos += 1;
            self.last_end = self.pos;
            self.skip_newlines()?;
            let body = self.command()?;
            return Ok(Command::Function {
                name,
                body: Arc::new(body),
            });
        }
        let compound = match self.peek_reserved()?.as_deref() {
            Some("{") => {
                self.next()?;
                let body = self.list(&["}"], true)?;
                self.expect("}")?;
                Command::Group(Box::new(body))
            }
            Some("if") => self.if_clause()?,
            Some(w @ ("while" | "until")) => {
                let until = w == "until";
                self.next()?;
                let condition = Box::new(self.list(&["do"], true)?);
                self.expect("do")?;
                let body = Box::new(self.list(&["done"], true)?);
                self.expect("done")?;
                Command::Loop { until, condition, body }
            }
            Some("for") => self.for_clause()?,
            Some("case") => self.case_clause()?,
            Some(_) => {
                let token = self.next()?;
                return Err(unexpected(&token));
            }
            None => match self.peek()? {
                Token::Op("(") => {
                    self.next()?;
                    let body = self.list(&[], true)?;
                    match self.next()? {
                        Token::Op(")") => Command::Subshell(Box::new(body)),
                        other => return Err(unexpected(&other)),
                    }
                }
                _ => return self.simple(),
            },
        };
        let redirs = self.redirects()?;
        Ok(match redirs.is_empty() {
            true => compound,
            false => Command::Redirected(Box::new(compound), redirs),
        })
    }

    fn if_clause(&mut self) -> Parsed<Command> {
        self.next()?;
        let mut branches = Vec::new();
        let mut otherwise = None;
        loop {
            let condition = self.list(&["then"], true)?;
            self.expect("then")?;
            let body = self.list(&["elif", "else", "fi"], true)?;
            branches.push((condition, body));
            match self.peek_reserved()?.as_deref() {
                Some("elif") => {
                    self.next()?;
                }
                Some("else") => {
                    self.next()?;
                    otherwise = Some(Box::new(self.list(&["fi"], true)?));
                    self.expect("fi")?;
                    break;
                }
                _ => {
                    self.expect("fi")?;
                    break;
                }
            }
        }
        Ok(Command::If { branches, otherwise })
    }

    fn for_clause(&mut self) -> Parsed<Command> {
        self.next()?;
        let name = match self.next()? {
            Token::Word(word, raw) if is_name(&raw) && literal_text(&word) == Some(&raw) => raw,
            other => return Err(unexpected(&other)),
        };
        self.skip_newlines()?;
        let mut items = None;
        if self.peek_reserved()?.as_deref() == Some("in") {
            self.next()?;
            let mut words = Vec::new();
            loop {
                match self.next()? {
                    Token::Word(word, _) => words.push(tilde(word)),
                    Token::Op(";") | Token::Newline => break,
                    other => return Err(unexpected(&other)),
                }
            }
            items = Some(words);
        } else if matches!(self.peek()?, Token::Op(";")) {
            self.next()?;
        }
        self.skip_newlines()?;
        self.expect("do")?;
        let body = Box::new(self.list(&["done"], true)?);
        self.expect("done")?;
        Ok(Command::For { name, items, body })
    }

    fn case_clause(&mut self) -> Parsed<Command> {
        self.next()?;
        let subject = match self.next()? {
            Token::Word(word, _) => tilde(word),
            other => return Err(unexpected(&other)),
        };
        self.skip_newlines()?;
        self.expect("in")?;
        let mut arms = Vec::new();
        loop {
            self.skip_newlines()?;
            if self.peek_reserved()?.as_deref() == Some("esac") {
                self.next()?;
                break;
            }
            if matches!(self.peek()?, Token::Op("(")) {
                self.next()?;
            }
            let mut patterns = Vec::new();
            loop {
                match self.next()? {
                    Token::Word(word, _) => patterns.push(tilde(word)),
                    other => return Err(unexpected(&other)),
                }
                match self.next()? {
                    Token::Op("|") => continue,
                    Token::Op(")") => break,
                    other => return Err(unexpected(&other)),
                }
            }
            self.skip_newlines()?;
            let ends_here = matches!(self.peek()?, Token::Op(";;")) || self.peek_reserved()?.as_deref() == Some("esac");
            let body = match ends_here {
                true => None,
                false => Some(self.list(&["esac"], true)?),
            };
            arms.push(Arm { patterns, body });
            if matches!(self.peek()?, Token::Op(";;")) {
                self.next()?;
            }
        }
        Ok(Command::Case { subject, arms })
    }

    fn redirect_op(token: &Token) -> Option<RedirOp> {
        Some(match token {
            Token::Op("<") => RedirOp::Input,
            Token::Op(">") => RedirOp::Output,
            Token::Op(">|") => RedirOp::Clobber,
            Token::Op(">>") => RedirOp::Append,
            Token::Op("<>") => RedirOp::ReadWrite,
            Token::Op("<&") => RedirOp::DupInput,
            Token::Op(">&") => RedirOp::DupOutput,
            Token::Op("<<" | "<<-") => RedirOp::Here,
            _ => return None,
        })
    }

    fn redirect(&mut self, fd: Option<i32>) -> Parsed<Redir> {
        let token = self.next()?;
        let op = Self::redirect_op(&token).ok_or_else(|| unexpected(&token))?;
        let strip = matches!(token, Token::Op("<<-"));
        let (target, raw) = match self.next()? {
            Token::Word(word, raw) => (word, raw),
            other => return Err(unexpected(&other)),
        };
        let mut here = None;
        if op == RedirOp::Here {
            let (delimiter, quoted) = delimiter(&raw);
            let slot = Arc::new(OnceLock::new());
            self.pending.push(Pending {
                slot: slot.clone(),
                delimiter,
                strip,
                quoted,
            });
            here = Some(slot);
        }
        Ok(Redir {
            fd,
            op,
            target: tilde(target),
            here,
        })
    }

    fn redirects(&mut self) -> Parsed<Vec<Redir>> {
        let mut redirs = Vec::new();
        loop {
            match self.peek()? {
                Token::IoNumber(n) => {
                    let n = *n;
                    self.next()?;
                    redirs.push(self.redirect(Some(n))?);
                }
                token if Self::redirect_op(token).is_some() => redirs.push(self.redirect(None)?),
                _ => return Ok(redirs),
            }
        }
    }

    fn simple(&mut self) -> Parsed<Command> {
        let mut simple = Simple {
            assigns: Vec::new(),
            words: Vec::new(),
            redirs: Vec::new(),
        };
        loop {
            match self.peek()? {
                Token::IoNumber(_) => simple.redirs.extend(self.redirects()?),
                token if Self::redirect_op(token).is_some() => simple.redirs.extend(self.redirects()?),
                Token::Word(..) => {
                    self.expand_aliases(simple.words.is_empty())?;
                    let Token::Word(..) = self.peek()? else {
                        continue;
                    };
                    if let Token::Word(word, raw) = self.next()? {
                        match (simple.words.is_empty(), assignment(&word, &raw)) {
                            (true, Some(assign)) => simple.assigns.push(assign),
                            _ => simple.words.push(tilde(word)),
                        }
                    }
                }
                _ => break,
            }
        }
        if simple.assigns.is_empty() && simple.words.is_empty() && simple.redirs.is_empty() {
            let token = self.next()?;
            return Err(unexpected(&token));
        }
        Ok(Command::Simple(simple))
    }
}

fn plain(name: String) -> Part {
    Part::Param(Box::new(Param {
        name,
        op: ParamOp::Plain,
        colon: false,
        word: Vec::new(),
    }))
}

impl Parser {
    pub fn prompt_word(&mut self) -> Result<Word, ParseError> {
        self.read_double(None, false)
    }
}
