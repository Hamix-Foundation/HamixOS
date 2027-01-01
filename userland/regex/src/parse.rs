use alloc::boxed::Box;
use alloc::vec::Vec;

use crate::class::{Named, Set, decode};
use crate::{Error, MAX_GROUPS, Syntax};

pub const DUP_MAX: u32 = 255;
const MOST_STACKED_REPEATS: usize = 32;

#[derive(Clone, Debug)]
pub enum Node {
    Empty,
    Char(u32),
    Any,
    Set(Set),
    Bol,
    Eol,
    Group(Box<Node>, usize),
    Concat(Vec<Node>),
    Alt(Vec<Node>),
    Repeat(Box<Node>, u32, Option<u32>),
    Backref(usize),
}

struct Parser<'a> {
    text: &'a [u8],
    at: usize,
    extended: bool,
    groups: usize,
    closed: [bool; MAX_GROUPS],
    depth: usize,
}

pub fn parse(pattern: &[u8], syntax: Syntax) -> Result<(Node, usize), Error> {
    if syntax.literal {
        let mut items = Vec::new();
        let mut at = 0;
        while let Some((c, len)) = decode(pattern, at) {
            items.push(Node::Char(c));
            at += len;
        }
        return Ok((Node::Concat(items), 1));
    }
    let mut p = Parser {
        text: pattern,
        at: 0,
        extended: syntax.extended,
        groups: 1,
        closed: [false; MAX_GROUPS],
        depth: 0,
    };
    let tree = p.alternation()?;
    match p.at == p.text.len() {
        true => Ok((tree, p.groups)),
        false => Err(Error::UnbalancedParen),
    }
}

impl Parser<'_> {
    fn peek(&self) -> Option<u8> {
        self.text.get(self.at).copied()
    }

    fn peek2(&self) -> Option<u8> {
        self.text.get(self.at + 1).copied()
    }

    fn eat(&mut self, b: u8) -> bool {
        let hit = self.peek() == Some(b);
        self.at += usize::from(hit);
        hit
    }

    fn at_close(&self) -> bool {
        match self.extended {
            true => self.peek() == Some(b')') && self.depth > 0,
            false => self.peek() == Some(b'\\') && self.peek2() == Some(b')'),
        }
    }

    fn at_bar(&self) -> bool {
        match self.extended {
            true => self.peek() == Some(b'|'),
            false => self.peek() == Some(b'\\') && self.peek2() == Some(b'|'),
        }
    }

    fn alternation(&mut self) -> Result<Node, Error> {
        let mut branches = Vec::from([self.concatenation()?]);
        while self.at_bar() {
            self.at += if self.extended { 1 } else { 2 };
            branches.push(self.concatenation()?);
        }
        Ok(match branches.len() {
            1 => branches.pop().unwrap_or(Node::Empty),
            _ => Node::Alt(branches),
        })
    }

    fn concatenation(&mut self) -> Result<Node, Error> {
        let mut items = Vec::new();
        let start = self.at;
        while self.peek().is_some() && !self.at_bar() && !self.at_close() {
            let atom = self.atom(self.at == start)?;
            let atom = self.repeats(atom)?;
            items.push(atom);
        }
        Ok(Node::Concat(items))
    }

    fn at_end_of_branch(&self, after: usize) -> bool {
        let rest = &self.text[after..];
        rest.is_empty()
            || (!self.extended && (rest.starts_with(b"\\)") || rest.starts_with(b"\\|")))
            || (self.extended && rest[0] == b'|')
    }

    fn atom(&mut self, first: bool) -> Result<Node, Error> {
        let b = self.peek().ok_or(Error::BadPattern)?;
        match b {
            b'.' => {
                self.at += 1;
                Ok(Node::Any)
            }
            b'[' => {
                self.at += 1;
                self.bracket().map(Node::Set)
            }
            b'^' if self.extended || first => {
                self.at += 1;
                Ok(Node::Bol)
            }
            b'$' if self.extended || self.at_end_of_branch(self.at + 1) => {
                self.at += 1;
                Ok(Node::Eol)
            }
            b')' if self.extended => Err(Error::UnbalancedParen),
            b'(' if self.extended => {
                self.at += 1;
                self.group()
            }
            b'*' | b'+' | b'?' if self.extended => Err(Error::BadRepeat),
            b'{' if self.extended && self.peek2().is_some_and(|c| c.is_ascii_digit()) => Err(Error::BadRepeat),
            b'\\' => self.escape(),
            _ => self.literal(),
        }
    }

    fn literal(&mut self) -> Result<Node, Error> {
        let (c, len) = decode(self.text, self.at).ok_or(Error::BadPattern)?;
        self.at += len;
        Ok(Node::Char(c))
    }

    fn group(&mut self) -> Result<Node, Error> {
        let index = self.groups;
        if index >= MAX_GROUPS {
            return Err(Error::TooComplex);
        }
        self.groups += 1;
        self.depth += 1;
        let inner = self.alternation()?;
        self.depth -= 1;
        let closed = match self.extended {
            true => self.eat(b')'),
            false => self.eat(b'\\') && self.eat(b')'),
        };
        if !closed {
            return Err(Error::UnbalancedParen);
        }
        self.closed[index] = true;
        Ok(Node::Group(Box::new(inner), index))
    }

    fn escape(&mut self) -> Result<Node, Error> {
        self.at += 1;
        let b = self.peek().ok_or(Error::BadEscape)?;
        match b {
            b'(' if !self.extended => {
                self.at += 1;
                self.group()
            }
            b')' | b'{' | b'}' if !self.extended => Err(Error::UnbalancedParen),
            b'1'..=b'9' if !self.extended => {
                self.at += 1;
                let n = usize::from(b - b'0');
                match n < MAX_GROUPS && self.closed[n] {
                    true => Ok(Node::Backref(n)),
                    false => Err(Error::BadBackref),
                }
            }
            _ if decode(self.text, self.at).is_some_and(|(c, _)| char::from_u32(c).is_none()) => Err(Error::BadPattern),
            _ => self.literal(),
        }
    }

    fn number(&mut self) -> Option<u32> {
        let start = self.at;
        let mut value: u32 = 0;
        while let Some(d) = self.peek().filter(u8::is_ascii_digit) {
            value = value.saturating_mul(10).saturating_add(u32::from(d - b'0'));
            self.at += 1;
        }
        (self.at > start).then_some(value)
    }

    fn interval(&mut self) -> Result<(u32, Option<u32>), Error> {
        let min = self.number().ok_or(Error::BadBrace)?;
        let max = match self.eat(b',') {
            true => self.number(),
            false => Some(min),
        };
        let closed = match self.extended {
            true => self.eat(b'}'),
            false => self.eat(b'\\') && self.eat(b'}'),
        };
        if !closed {
            return Err(Error::UnbalancedBrace);
        }
        if min > DUP_MAX || max.is_some_and(|m| m > DUP_MAX || m < min) {
            return Err(Error::BadBrace);
        }
        Ok((min, max))
    }

    fn repeats(&mut self, mut atom: Node) -> Result<Node, Error> {
        if matches!(atom, Node::Bol) && !self.extended {
            return Ok(atom);
        }
        for _ in 0..MOST_STACKED_REPEATS {
            let (min, max) = match (self.peek(), self.peek2()) {
                (Some(b'*'), _) => (0, None),
                (Some(b'+'), _) if self.extended => (1, None),
                (Some(b'?'), _) if self.extended => (0, Some(1)),
                (Some(b'{'), Some(d)) if self.extended && d.is_ascii_digit() => {
                    self.at += 1;
                    let bounds = self.interval()?;
                    atom = repeat(atom, bounds)?;
                    continue;
                }
                (Some(b'\\'), Some(b'{')) if !self.extended => {
                    self.at += 2;
                    let bounds = self.interval()?;
                    atom = repeat(atom, bounds)?;
                    continue;
                }
                _ => return Ok(atom),
            };
            self.at += 1;
            atom = repeat(atom, (min, max))?;
        }
        Err(Error::TooComplex)
    }

    fn bracket(&mut self) -> Result<Set, Error> {
        let mut set = Set {
            negated: self.eat(b'^'),
            ..Set::default()
        };
        let mut first = true;
        loop {
            let b = self.peek().ok_or(Error::UnbalancedBracket)?;
            if b == b']' && !first {
                self.at += 1;
                return Ok(set);
            }
            first = false;
            if b == b'[' && self.peek2() == Some(b':') {
                self.at += 2;
                let name = self.until(b':')?;
                set.named.push(Named::parse(name).ok_or(Error::BadClass)?);
                continue;
            }
            let low = self.bracket_char()?;
            let ranged = self.peek() == Some(b'-') && self.peek2().is_some_and(|c| c != b']');
            match ranged {
                true => {
                    self.at += 1;
                    let high = self.bracket_char()?;
                    if high < low {
                        return Err(Error::BadBracket);
                    }
                    set.ranges.push((low, high));
                }
                false => set.ranges.push((low, low)),
            }
        }
    }

    fn until(&mut self, end: u8) -> Result<&[u8], Error> {
        let start = self.at;
        let rest = &self.text[start..];
        let close = rest
            .windows(2)
            .position(|w| w[0] == end && w[1] == b']')
            .ok_or(Error::UnbalancedBracket)?;
        self.at = start + close + 2;
        Ok(&self.text[start..start + close])
    }

    fn bracket_char(&mut self) -> Result<u32, Error> {
        if self.peek() == Some(b'[') && matches!(self.peek2(), Some(b'.') | Some(b'=')) {
            let end = self.peek2().unwrap_or(b'.');
            self.at += 2;
            let inner = self.until(end)?;
            return match decode(inner, 0) {
                Some((c, len)) if len == inner.len() => Ok(c),
                _ => Err(Error::BadBracket),
            };
        }
        let (c, len) = decode(self.text, self.at).ok_or(Error::UnbalancedBracket)?;
        self.at += len;
        Ok(c)
    }
}

fn repeat(atom: Node, (min, max): (u32, Option<u32>)) -> Result<Node, Error> {
    match atom {
        Node::Bol | Node::Eol | Node::Empty => Ok(atom),
        _ => Ok(Node::Repeat(Box::new(atom), min, max)),
    }
}
