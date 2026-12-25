use std::collections::HashMap;
use std::rc::Rc;

use hxregex::{Match, Options, Regex, Syntax};

const CACHED_PATTERNS: usize = 256;

pub struct Pattern(Regex);

impl Pattern {
    pub fn new(source: &[u8]) -> Result<Self, String> {
        let syntax = Syntax {
            extended: true,
            ..Syntax::default()
        };
        Regex::new(&translate(source), syntax).map(Self).map_err(|e| {
            let shown = String::from_utf8_lossy(source);
            format!("bad regular expression /{shown}/: {e:?}")
        })
    }

    pub fn find(&self, text: &[u8], continued: bool) -> Option<Match> {
        let options = Options {
            not_bol: continued,
            ..Options::default()
        };
        self.0.find(text, options).ok().flatten()?.first().copied().flatten()
    }

    pub fn is_match(&self, text: &[u8]) -> bool {
        self.find(text, false).is_some()
    }
}

#[derive(Default)]
pub struct Patterns(HashMap<Rc<[u8]>, Rc<Pattern>>);

impl Patterns {
    pub fn get(&mut self, source: &Rc<[u8]>) -> Result<Rc<Pattern>, String> {
        if let Some(found) = self.0.get(source) {
            return Ok(found.clone());
        }
        let made = Rc::new(Pattern::new(source)?);
        if self.0.len() >= CACHED_PATTERNS {
            self.0.clear();
        }
        self.0.insert(source.clone(), made.clone());
        Ok(made)
    }
}

pub fn escaped(text: &[u8], at: &mut usize) -> Option<u8> {
    let c = *text.get(*at)?;
    *at += 1;
    Some(match c {
        b'n' => b'\n',
        b't' => b'\t',
        b'r' => b'\r',
        b'f' => 12,
        b'v' => 11,
        b'a' => 7,
        b'b' => 8,
        b'0'..=b'7' => {
            let mut value = u32::from(c - b'0');
            for _ in 0..2 {
                match text.get(*at) {
                    Some(d @ b'0'..=b'7') => {
                        value = value * 8 + u32::from(d - b'0');
                        *at += 1;
                    }
                    _ => break,
                }
            }
            value as u8
        }
        _ => {
            *at -= 1;
            return None;
        }
    })
}

fn literal(out: &mut Vec<u8>, byte: u8) {
    if b"\\^$.[]|()*+?{}".contains(&byte) {
        out.push(b'\\');
    }
    out.push(byte);
}

fn is_interval(rest: &[u8]) -> bool {
    let Some(end) = rest.iter().position(|&b| b == b'}') else {
        return false;
    };
    rest[0].is_ascii_digit() && rest[..end].iter().all(|b| b.is_ascii_digit() || *b == b',')
}

#[derive(Default)]
struct Bracket {
    items: Vec<u8>,
    closing: bool,
    caret: bool,
    dash: bool,
}

impl Bracket {
    fn escaped(&mut self, byte: u8) {
        match byte {
            b']' => self.closing = true,
            b'^' => self.caret = true,
            b'-' => self.dash = true,
            other => self.items.push(other),
        }
    }

    fn write(self, negated: bool, out: &mut Vec<u8>) {
        if self.caret && !negated && !self.closing && !self.dash && self.items.is_empty() {
            return literal(out, b'^');
        }
        out.push(b'[');
        if negated {
            out.push(b'^');
        }
        if self.closing {
            out.push(b']');
        }
        out.extend_from_slice(&self.items);
        if self.caret {
            out.push(b'^');
        }
        if self.dash {
            out.push(b'-');
        }
        out.push(b']');
    }
}

fn bracket(source: &[u8], start: usize, out: &mut Vec<u8>) -> usize {
    let mut at = start + 1;
    let negated = source.get(at) == Some(&b'^');
    at += usize::from(negated);
    let mut set = Bracket::default();
    let first = at;
    while let Some(&byte) = source.get(at) {
        at += 1;
        match byte {
            b']' if at - 1 > first => {
                set.write(negated, out);
                return at;
            }
            b']' => set.closing = true,
            b'\\' => match (escaped(source, &mut at), source.get(at)) {
                (Some(control), _) => set.escaped(control),
                (None, Some(&plain)) => {
                    at += 1;
                    set.escaped(plain);
                }
                (None, None) => set.items.push(b'\\'),
            },
            b'[' if matches!(source.get(at), Some(b':' | b'.' | b'=')) => {
                let kind = source[at];
                let end = source[at + 1..]
                    .windows(2)
                    .position(|w| w == [kind, b']'])
                    .map_or(source.len(), |i| at + i + 3);
                set.items.extend_from_slice(&source[at - 1..end]);
                at = end;
            }
            other => set.items.push(other),
        }
    }
    out.extend_from_slice(&source[start..]);
    source.len()
}

fn translate(source: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(source.len());
    let mut at = 0;
    while let Some(&byte) = source.get(at) {
        match byte {
            b'\\' => {
                at += 1;
                match (escaped(source, &mut at), source.get(at)) {
                    (Some(control), _) => literal(&mut out, control),
                    (None, Some(&plain)) => {
                        at += 1;
                        literal(&mut out, plain);
                    }
                    (None, None) => literal(&mut out, b'\\'),
                }
            }
            b'[' => at = bracket(source, at, &mut out),
            b'{' if !is_interval(&source[at + 1..]) => {
                at += 1;
                literal(&mut out, b'{');
            }
            _ => {
                at += 1;
                out.push(byte);
            }
        }
    }
    out
}
