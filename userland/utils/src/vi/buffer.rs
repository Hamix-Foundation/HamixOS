use std::ops::Range;

pub type Line = Vec<u8>;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct Position {
    pub line: usize,
    pub column: usize,
}

struct Change {
    at: usize,
    removed: Vec<Line>,
    added: usize,
}

struct Step {
    changes: Vec<Change>,
    cursor: Position,
}

pub struct Buffer {
    lines: Vec<Line>,
    open: Vec<Change>,
    past: Vec<Step>,
    future: Vec<Step>,
    chosen: Vec<bool>,
    unchecked: usize,
    began_vacant: bool,
    vacant: bool,
    pub modified: bool,
}

impl Buffer {
    pub fn new(text: &[u8]) -> Self {
        Self {
            lines: split(text),
            open: Vec::new(),
            past: Vec::new(),
            future: Vec::new(),
            chosen: Vec::new(),
            unchecked: 0,
            began_vacant: text.is_empty(),
            vacant: text.is_empty(),
            modified: false,
        }
    }

    pub fn len(&self) -> usize {
        self.lines.len()
    }

    pub fn is_vacant(&self) -> bool {
        self.vacant
    }

    pub fn last(&self) -> usize {
        self.lines.len() - 1
    }

    pub fn line(&self, at: usize) -> &[u8] {
        self.lines.get(at).map_or(&[], Vec::as_slice)
    }

    pub fn lines(&self, range: Range<usize>) -> &[Line] {
        let end = range.end.min(self.lines.len());
        &self.lines[range.start.min(end)..end]
    }

    pub fn text(&self, range: Range<usize>) -> Vec<u8> {
        let mut text = Vec::new();
        for line in self.lines(range) {
            text.extend_from_slice(line);
            text.push(b'\n');
        }
        text
    }

    pub fn replace(&mut self, range: Range<usize>, with: Vec<Line>) {
        let end = range.end.min(self.lines.len());
        let start = range.start.min(end);
        let added = with.len();
        let removed: Vec<Line> = self.lines.splice(start..end, with).collect();
        self.modified = true;
        self.vacant = false;
        self.follow_chosen(start..end, added);
        match self.open.last_mut() {
            Some(last) if start >= last.at && end <= last.at + last.added && end > start => {
                last.added = last.added + added - removed.len();
            }
            _ => self.open.push(Change {
                at: start,
                removed,
                added,
            }),
        }
        self.keep_a_line();
    }

    pub fn choose(&mut self, chosen: Vec<bool>) {
        self.chosen = chosen;
        self.unchecked = 0;
    }

    pub fn next_chosen(&mut self) -> Option<usize> {
        let line = self.unchecked + self.chosen.get(self.unchecked..)?.iter().position(|&c| c)?;
        self.chosen[line] = false;
        self.unchecked = line;
        Some(line)
    }

    fn follow_chosen(&mut self, range: Range<usize>, added: usize) {
        if self.chosen.is_empty() || range.len() == added {
            return;
        }
        if !range.is_empty() {
            self.unchecked = self.unchecked.min(range.start);
        }
        self.chosen.splice(range, std::iter::repeat_n(false, added));
    }

    fn keep_a_line(&mut self) {
        if self.lines.is_empty() {
            self.vacant = true;
            self.lines.push(Line::new());
            self.open.push(Change {
                at: 0,
                removed: Vec::new(),
                added: 1,
            });
        }
    }

    pub fn set_line(&mut self, at: usize, line: Line) {
        self.replace(at..at + 1, vec![line]);
    }

    pub fn insert(&mut self, at: usize, lines: Vec<Line>) {
        self.replace(at..at, lines);
    }

    pub fn commit(&mut self, cursor: Position) {
        if self.open.is_empty() {
            return;
        }
        let changes = std::mem::take(&mut self.open);
        self.past.push(Step { changes, cursor });
        self.future.clear();
    }

    pub fn undo(&mut self) -> Option<Position> {
        let step = self.past.pop()?;
        let (cursor, back) = self.reverse(step);
        self.future.push(back);
        Some(cursor)
    }

    pub fn redo(&mut self) -> Option<Position> {
        let step = self.future.pop()?;
        let (cursor, back) = self.reverse(step);
        self.past.push(back);
        Some(cursor)
    }

    fn reverse(&mut self, step: Step) -> (Position, Step) {
        let mut changes = Vec::with_capacity(step.changes.len());
        for change in step.changes.into_iter().rev() {
            let added = change.removed.len();
            let removed = self
                .lines
                .splice(change.at..change.at + change.added, change.removed)
                .collect();
            changes.push(Change {
                at: change.at,
                removed,
                added,
            });
        }
        self.modified = true;
        self.vacant = self.began_vacant && self.past.is_empty();
        let cursor = step.cursor;
        (cursor, Step { changes, cursor })
    }
}

pub fn split(text: &[u8]) -> Vec<Line> {
    let body = text.strip_suffix(b"\n").unwrap_or(text);
    body.split(|&b| b == b'\n').map(<[u8]>::to_vec).collect()
}
