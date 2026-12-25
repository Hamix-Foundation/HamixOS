use hxregex::{Options, Regex, Syntax};

use super::buffer::{Buffer, Line, Position};
use super::text;

const WHOLE: usize = 0;

pub struct Pattern(Regex);

impl Pattern {
    pub fn new(source: &str, ignore_case: bool) -> Result<Self, String> {
        let syntax = Syntax {
            ignore_case,
            ..Syntax::default()
        };
        Regex::new(source.as_bytes(), syntax)
            .map(Self)
            .map_err(|e| format!("bad regular expression: {e:?}"))
    }

    fn groups(&self, line: &[u8], from: usize) -> Option<Vec<Option<(usize, usize)>>> {
        let options = Options {
            not_bol: from > 0,
            not_eol: false,
        };
        let groups = self.0.find(line.get(from..)?, options).ok()??;
        Some(
            groups
                .iter()
                .map(|g| g.map(|m| (m.start + from, m.end + from)))
                .collect(),
        )
    }

    fn start(&self, line: &[u8], from: usize) -> Option<usize> {
        self.groups(line, from)?
            .first()
            .copied()
            .flatten()
            .map(|(start, _)| start)
    }

    pub fn matches(&self, line: &[u8]) -> bool {
        self.start(line, 0).is_some()
    }

    fn last_start(&self, line: &[u8], before: usize) -> Option<usize> {
        let mut found = None;
        let mut from = 0;
        while let Some(start) = self.start(line, from).filter(|&s| s < before) {
            found = Some(start);
            from = text::after(line, start);
            if from >= line.len() {
                break;
            }
        }
        found
    }

    pub fn search(&self, buffer: &Buffer, from: Position, forward: bool, wrap: bool) -> Option<Position> {
        let line = buffer.line(from.line);
        let count = buffer.len();
        let on_line = |line: usize, column: usize| Position { line, column };
        if forward {
            let next = text::after(line, from.column);
            if next < line.len()
                && let Some(column) = self.start(line, next)
            {
                return Some(on_line(from.line, column));
            }
            return (1..=count)
                .map(|n| from.line + n)
                .take_while(|&l| wrap || l < count)
                .map(|l| l % count)
                .find_map(|l| self.start(buffer.line(l), 0).map(|c| on_line(l, c)));
        }
        if let Some(column) = self.last_start(line, from.column) {
            return Some(on_line(from.line, column));
        }
        (1..=count)
            .take_while(|&n| wrap || n <= from.line)
            .map(|n| (from.line + count - n) % count)
            .find_map(|l| self.last_start(buffer.line(l), usize::MAX).map(|c| on_line(l, c)))
    }

    pub fn substitute(&self, line: &[u8], with: &str, nth: Option<usize>) -> Option<Vec<Line>> {
        let mut out: Vec<Line> = vec![Line::new()];
        let mut from = 0;
        let mut copied = 0;
        let mut count = 0;
        let mut replaced = false;
        while let Some(groups) = self.groups(line, from) {
            let Some((start, end)) = groups[WHOLE] else { break };
            count += 1;
            if nth.is_none_or(|n| n == count) {
                push(&mut out, &line[copied..start]);
                expand(&mut out, with, line, &groups);
                copied = end;
                replaced = true;
            }
            if nth.is_some_and(|n| n <= count) || end >= line.len() {
                break;
            }
            from = match end > start {
                true => end,
                false => text::after(line, end),
            };
        }
        push(&mut out, &line[copied..]);
        replaced.then_some(out)
    }
}

fn push(out: &mut [Line], bytes: &[u8]) {
    if let Some(last) = out.last_mut() {
        last.extend_from_slice(bytes);
    }
}

fn expand(out: &mut Vec<Line>, with: &str, line: &[u8], groups: &[Option<(usize, usize)>]) {
    let group = |out: &mut Vec<Line>, n: usize| {
        if let Some(&Some((start, end))) = groups.get(n) {
            push(out, &line[start..end]);
        }
    };
    let mut chars = with.chars();
    while let Some(c) = chars.next() {
        match c {
            '&' => group(out, WHOLE),
            '\\' => match chars.next() {
                Some('n') => out.push(Line::new()),
                Some('t') => push(out, b"\t"),
                Some(d) if d.is_ascii_digit() => group(out, d as usize - '0' as usize),
                Some(other) => push(out, other.encode_utf8(&mut [0; 4]).as_bytes()),
                None => push(out, b"\\"),
            },
            c => push(out, c.encode_utf8(&mut [0; 4]).as_bytes()),
        }
    }
}
