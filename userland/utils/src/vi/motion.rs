use super::buffer::{Buffer, Position};
use super::text::{self, Class, char_at, class};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reach {
    Exclusive,
    Inclusive,
    Lines,
}

#[derive(Clone, Copy)]
pub struct Motion {
    pub to: Position,
    pub reach: Reach,
}

#[derive(Clone, Copy)]
pub struct Find {
    pub wanted: char,
    pub forward: bool,
    pub short: bool,
}

impl Find {
    pub fn reversed(self) -> Self {
        Self {
            forward: !self.forward,
            ..self
        }
    }
}

const fn at(line: usize, column: usize) -> Position {
    Position { line, column }
}

fn class_at(buffer: &Buffer, p: Position, big: bool) -> Class {
    char_at(buffer.line(p.line), p.column).map_or(Class::Blank, |c| class(c, big))
}

fn is_empty_line(buffer: &Buffer, p: Position) -> bool {
    buffer.line(p.line).is_empty()
}

fn step(buffer: &Buffer, p: Position) -> Option<Position> {
    let line = buffer.line(p.line);
    let next = text::after(line, p.column);
    match next < line.len() {
        true => Some(at(p.line, next)),
        false if p.line < buffer.last() => Some(at(p.line + 1, 0)),
        false => None,
    }
}

fn step_back(buffer: &Buffer, p: Position) -> Option<Position> {
    match p.column {
        0 if p.line == 0 => None,
        0 => Some(at(p.line - 1, text::last_char(buffer.line(p.line - 1)))),
        column => Some(at(p.line, text::before(buffer.line(p.line), column))),
    }
}

pub fn word_forward(buffer: &Buffer, from: Position, big: bool) -> Position {
    let end = at(buffer.last(), buffer.line(buffer.last()).len());
    let start = class_at(buffer, from, big);
    let mut cur = from;
    while start != Class::Blank && cur.line == from.line && class_at(buffer, cur, big) == start {
        match step(buffer, cur) {
            Some(next) => cur = next,
            None => return end,
        }
    }
    while class_at(buffer, cur, big) == Class::Blank {
        if is_empty_line(buffer, cur) && cur.line != from.line {
            return cur;
        }
        match step(buffer, cur) {
            Some(next) => cur = next,
            None => return end,
        }
    }
    cur
}

pub fn word_end(buffer: &Buffer, from: Position, big: bool) -> Position {
    let mut cur = from;
    loop {
        match step(buffer, cur) {
            Some(next) => cur = next,
            None => return cur,
        }
        if class_at(buffer, cur, big) != Class::Blank {
            break;
        }
    }
    let kind = class_at(buffer, cur, big);
    while let Some(next) = step(buffer, cur) {
        if next.line != cur.line || class_at(buffer, next, big) != kind {
            break;
        }
        cur = next;
    }
    cur
}

pub fn word_back(buffer: &Buffer, from: Position, big: bool) -> Position {
    let mut cur = from;
    loop {
        match step_back(buffer, cur) {
            Some(previous) => cur = previous,
            None => return cur,
        }
        if class_at(buffer, cur, big) != Class::Blank || is_empty_line(buffer, cur) {
            break;
        }
    }
    let kind = class_at(buffer, cur, big);
    while let Some(previous) = step_back(buffer, cur) {
        if previous.line != cur.line || class_at(buffer, previous, big) != kind {
            break;
        }
        cur = previous;
    }
    cur
}

pub fn paragraph_forward(buffer: &Buffer, from: usize) -> Position {
    let blank = |l: usize| buffer.line(l).is_empty();
    let text_from = (from..buffer.len()).find(|&l| !blank(l)).unwrap_or(buffer.last());
    match (text_from..buffer.len()).find(|&l| blank(l)) {
        Some(line) => at(line, 0),
        None => at(buffer.last(), buffer.line(buffer.last()).len()),
    }
}

pub fn paragraph_back(buffer: &Buffer, from: usize) -> Position {
    let blank = |l: usize| buffer.line(l).is_empty();
    let text_to = (0..from).rev().find(|&l| !blank(l)).unwrap_or(0);
    at((0..text_to).rev().find(|&l| blank(l)).unwrap_or(0), 0)
}

const PAIRS: [(char, char); 3] = [('(', ')'), ('[', ']'), ('{', '}')];

pub fn matching(buffer: &Buffer, from: Position) -> Option<Position> {
    let line = buffer.line(from.line);
    let bracket = |c: char| {
        PAIRS.iter().find_map(|&(open, close)| match c {
            c if c == open => Some((open, close, true)),
            c if c == close => Some((close, open, false)),
            _ => None,
        })
    };
    let mut cur = from;
    let (own, other, forward) = loop {
        if let Some(found) = bracket(char_at(line, cur.column)?) {
            break found;
        }
        cur.column = text::after(line, cur.column);
    };
    let mut depth = 0usize;
    loop {
        match char_at(buffer.line(cur.line), cur.column) {
            Some(c) if c == own => depth += 1,
            Some(c) if c == other => {
                depth -= 1;
                if depth == 0 {
                    return Some(cur);
                }
            }
            _ => {}
        }
        cur = match forward {
            true => step(buffer, cur)?,
            false => step_back(buffer, cur)?,
        };
    }
}

pub fn find(line: &[u8], from: usize, find: Find, count: usize, again: bool) -> Option<usize> {
    let next = |at: usize| match find.forward {
        true => Some(text::after(line, at)).filter(|&n| n < line.len()),
        false => (at > 0).then(|| text::before(line, at)),
    };
    let mut cur = from;
    if again && find.short && next(cur).and_then(|n| char_at(line, n)) == Some(find.wanted) {
        cur = next(cur)?;
    }
    for _ in 0..count {
        cur = next(cur)?;
        while char_at(line, cur) != Some(find.wanted) {
            cur = next(cur)?;
        }
    }
    Some(match (find.short, find.forward) {
        (false, _) => cur,
        (true, true) => text::before(line, cur),
        (true, false) => text::after(line, cur),
    })
}
