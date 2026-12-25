use std::io::{self, Write};

use hxposix::fd::{Fd, STDIN, STDOUT};
use hxposix::terminal::{self, Termios};

use super::buffer::{Buffer, Position};
use super::text;

const DEFAULT_ROWS: usize = 24;
const DEFAULT_COLUMNS: usize = 80;
const NUMBER_CELLS: usize = 8;

struct Terminal {
    input: Fd,
    usual: Termios,
}

pub struct Screen {
    terminal: Option<Terminal>,
    rows: usize,
    columns: usize,
    shown: Vec<String>,
    pub top: usize,
    skipped: usize,
    pub numbers: bool,
}

pub struct Status<'a> {
    pub left: &'a str,
    pub at_status: Option<usize>,
}

impl Screen {
    pub fn open(visual: bool) -> Self {
        let mut screen = Self {
            terminal: None,
            rows: DEFAULT_ROWS,
            columns: DEFAULT_COLUMNS,
            shown: Vec::new(),
            top: 0,
            skipped: 0,
            numbers: false,
        };
        if visual
            && terminal::is_terminal(STDIN)
            && terminal::is_terminal(STDOUT)
            && let Ok(usual) = terminal::attributes(STDIN)
        {
            screen.terminal = Some(Terminal { input: STDIN, usual });
            screen.enter();
        }
        screen
    }

    pub fn is_live(&self) -> bool {
        self.terminal.is_some()
    }

    pub fn text_rows(&self) -> usize {
        self.rows - 1
    }

    pub fn enter(&mut self) {
        if let Some(t) = &self.terminal {
            let _ = terminal::set_attributes_now(t.input, &terminal::character_mode(&t.usual));
        }
        self.measure();
        self.shown.clear();
    }

    pub fn leave(&mut self) {
        let Some(t) = &self.terminal else { return };
        let mut out = io::stdout();
        let _ = write!(out, "\x1b[{};1H\x1b[K", self.rows);
        let _ = out.flush();
        let _ = terminal::set_attributes_now(t.input, &t.usual);
    }

    pub fn forget(&mut self) {
        self.shown.clear();
    }

    fn measure(&mut self) {
        let (rows, columns) = terminal::size(STDOUT).map_or((DEFAULT_ROWS, DEFAULT_COLUMNS), |(r, c)| {
            (usize::from(r).max(2), usize::from(c).max(NUMBER_CELLS * 2))
        });
        if (rows, columns) != (self.rows, self.columns) {
            (self.rows, self.columns) = (rows, columns);
            self.shown.clear();
        }
    }

    fn room(&self) -> usize {
        self.columns - if self.numbers { NUMBER_CELLS } else { 0 }
    }

    fn height_of(&self, line: &[u8]) -> usize {
        text::cells(line).len().div_ceil(self.room()).max(1)
    }

    fn follow(&mut self, buffer: &Buffer, cursor: Position) -> (usize, usize) {
        let height = self.text_rows();
        let cell = text::cell_of(buffer.line(cursor.line), cursor.column);
        let (row, column) = (cell / self.room(), cell % self.room());
        self.skipped = 0;
        if cursor.line < self.top || cursor.line - self.top >= 2 * height {
            self.top = match cursor.line + 1 == self.top {
                true => cursor.line,
                false => cursor.line.saturating_sub(height / 2),
            };
        }
        let mut above: usize = (self.top..cursor.line).map(|l| self.height_of(buffer.line(l))).sum();
        while above + row >= height && self.top < cursor.line {
            above -= self.height_of(buffer.line(self.top));
            self.top += 1;
        }
        self.skipped = (above + row + 1).saturating_sub(height);
        (above + row - self.skipped, column)
    }

    fn compose(&self, buffer: &Buffer) -> Vec<String> {
        let height = self.text_rows();
        let mut rows: Vec<String> = Vec::with_capacity(height + self.skipped);
        let mut line = self.top;
        while rows.len() < height + self.skipped && line < buffer.len() {
            let cells = text::cells(buffer.line(line));
            let mut pieces = cells.chunks(self.room());
            let first = pieces.next().unwrap_or(&[]).concat();
            match self.numbers {
                true => rows.push(format!("{:>6}  {first}", line + 1)),
                false => rows.push(first),
            }
            let indent = if self.numbers { NUMBER_CELLS } else { 0 };
            rows.extend(pieces.map(|piece| format!("{:indent$}{}", "", piece.concat())));
            line += 1;
        }
        rows.drain(..self.skipped.min(rows.len()));
        rows.resize(height, String::from("~"));
        rows
    }

    pub fn draw(&mut self, buffer: &Buffer, cursor: Position, status: &Status) {
        if !self.is_live() {
            return;
        }
        self.measure();
        let (row, column) = self.follow(buffer, cursor);
        let mut rows = self.compose(buffer);
        let place = format!("{},{}", cursor.line + 1, cursor.column + 1);
        let left: String = status
            .left
            .chars()
            .take(self.columns.saturating_sub(place.len() + 2))
            .collect();
        let gap = self.columns - 1 - place.len() - left.chars().count();
        rows.push(format!("{left}{:gap$}{place}", ""));
        let mut out = String::from("\x1b[?25l");
        for (at, wanted) in rows.iter().enumerate() {
            if self.shown.get(at) != Some(wanted) {
                out.push_str(&format!("\x1b[{};1H{wanted}\x1b[K", at + 1));
            }
        }
        let (row, column) = match status.at_status {
            Some(column) => (self.rows - 1, column.min(self.columns - 1)),
            None => (row, column + if self.numbers { NUMBER_CELLS } else { 0 }),
        };
        out.push_str(&format!("\x1b[{};{}H\x1b[?25h", row + 1, column + 1));
        self.shown = rows;
        let mut stdout = io::stdout();
        let _ = stdout.write_all(out.as_bytes());
        let _ = stdout.flush();
    }
}
