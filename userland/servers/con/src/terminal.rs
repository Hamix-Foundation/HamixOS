use alloc::vec::Vec;

const TAB: usize = 8;
const MAX_PARAMS: usize = 16;
pub const DEFAULT_FG: u8 = 7;
pub const DEFAULT_BG: u8 = 0;
const BRIGHT: u8 = 8;

const ESC: u8 = 0x1b;
const BACKSPACE: u8 = 0x08;
const BELL: u8 = 0x07;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cell {
    pub ch: char,
    pub fg: u8,
    pub bg: u8,
}

const BLANK: Cell = Cell {
    ch: ' ',
    fg: DEFAULT_FG,
    bg: DEFAULT_BG,
};

const CUBE_START: u8 = 16;
const GREY_START: u8 = 232;
const GREY_LEVELS: u8 = 24;

fn cube_step(v: u8) -> u8 {
    match v {
        0..48 => 0,
        48..115 => 1,
        _ => (v - 35) / 40,
    }
}

fn cube_level(step: u8) -> u8 {
    match step {
        0 => 0,
        s => 55 + s * 40,
    }
}

fn distance(a: (u8, u8, u8), b: (u8, u8, u8)) -> u32 {
    let d = |x: u8, y: u8| u32::from(x.abs_diff(y)).pow(2);
    d(a.0, b.0) + d(a.1, b.1) + d(a.2, b.2)
}

fn nearest(r: u8, g: u8, b: u8) -> u8 {
    let (sr, sg, sb) = (cube_step(r), cube_step(g), cube_step(b));
    let cube = (cube_level(sr), cube_level(sg), cube_level(sb));
    let average = ((u16::from(r) + u16::from(g) + u16::from(b)) / 3) as u8;
    let grey_step = (average.saturating_sub(3) / 10).min(GREY_LEVELS - 1);
    let grey = 8 + grey_step * 10;
    match distance((r, g, b), (grey, grey, grey)) < distance((r, g, b), cube) {
        true => GREY_START + grey_step,
        false => CUBE_START + sr * 36 + sg * 6 + sb,
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum State {
    Ground,
    Escape,
    Csi,
}

pub struct Terminal {
    pub columns: usize,
    pub rows: usize,
    pub newline_returns: bool,
    cells: Vec<Cell>,
    pub cursor: (usize, usize),
    fg: u8,
    bg: u8,
    bold: bool,
    state: State,
    params: [u16; MAX_PARAMS],
    count: usize,
    private: bool,
    pending: Utf8,
    scrolled: usize,
}

#[derive(Clone, Copy, Default)]
struct Utf8 {
    value: u32,
    needed: u8,
}

const REPLACEMENT: char = '\u{fffd}';
const DELETE: u8 = 0x7f;

impl Terminal {
    pub fn new(columns: usize, rows: usize) -> Self {
        Self {
            columns,
            rows,
            newline_returns: true,
            cells: alloc::vec![BLANK; columns * rows],
            cursor: (0, 0),
            fg: DEFAULT_FG,
            bg: DEFAULT_BG,
            bold: false,
            state: State::Ground,
            params: [0; MAX_PARAMS],
            count: 0,
            private: false,
            pending: Utf8::default(),
            scrolled: 0,
        }
    }

    pub fn cell(&self, column: usize, row: usize) -> Cell {
        self.cells.get(row * self.columns + column).copied().unwrap_or(BLANK)
    }

    pub fn feed(&mut self, bytes: &[u8]) {
        bytes.iter().for_each(|&b| self.byte(b));
    }

    pub fn take_scrolled(&mut self) -> usize {
        core::mem::take(&mut self.scrolled)
    }

    fn byte(&mut self, b: u8) {
        if self.pending.needed > 0 {
            return self.continue_utf8(b);
        }
        match self.state {
            State::Ground if b >= 0x80 => self.start_utf8(b),
            State::Ground => self.ground(b),
            State::Escape => {
                self.state = if b == b'[' { State::Csi } else { State::Ground };
                self.params = [0; MAX_PARAMS];
                self.count = 0;
                self.private = false;
            }
            State::Csi => self.csi(b),
        }
    }

    fn ground(&mut self, b: u8) {
        let column = self.cursor.0;
        match b {
            ESC => self.state = State::Escape,
            b'\n' => {
                if self.newline_returns {
                    self.cursor.0 = 0;
                }
                self.next_row();
            }
            b'\r' => self.cursor.0 = 0,
            BACKSPACE => self.cursor.0 = column.saturating_sub(1),
            b'\t' => self.cursor.0 = ((column / TAB + 1) * TAB).min(self.columns - 1),
            BELL => {}
            0x20..DELETE => self.print(char::from(b)),
            _ => {}
        }
    }

    fn print(&mut self, ch: char) {
        if self.cursor.0 >= self.columns {
            self.line_feed();
        }
        let fg = if self.bold && self.fg < BRIGHT {
            self.fg | BRIGHT
        } else {
            self.fg
        };
        let at = self.here();
        if let Some(cell) = self.cells.get_mut(at) {
            *cell = Cell { ch, fg, bg: self.bg };
        }
        self.cursor.0 += 1;
    }

    fn start_utf8(&mut self, b: u8) {
        let (needed, value) = match b {
            0xc2..=0xdf => (1, b & 0x1f),
            0xe0..=0xef => (2, b & 0x0f),
            0xf0..=0xf4 => (3, b & 0x07),
            _ => return self.print(REPLACEMENT),
        };
        self.pending = Utf8 {
            value: u32::from(value),
            needed,
        };
    }

    fn continue_utf8(&mut self, b: u8) {
        if b & 0xc0 != 0x80 {
            self.pending = Utf8::default();
            self.print(REPLACEMENT);
            return self.byte(b);
        }
        self.pending.value = self.pending.value << 6 | u32::from(b & 0x3f);
        self.pending.needed -= 1;
        if self.pending.needed == 0 {
            let decoded = char::from_u32(self.pending.value).filter(|&c| c >= '\u{a0}');
            self.pending = Utf8::default();
            self.print(decoded.unwrap_or(REPLACEMENT));
        }
    }

    fn line_feed(&mut self) {
        self.cursor.0 = 0;
        self.next_row();
    }

    fn next_row(&mut self) {
        if self.cursor.1 + 1 < self.rows {
            self.cursor.1 += 1;
        } else {
            self.cells.copy_within(self.columns.., 0);
            self.scrolled += 1;
            let last = (self.rows - 1) * self.columns;
            let blank = self.blank();
            self.cells[last..].fill(blank);
        }
    }

    fn blank(&self) -> Cell {
        Cell {
            ch: ' ',
            fg: self.fg,
            bg: self.bg,
        }
    }

    fn param(&self, index: usize, default: u16) -> usize {
        match self.params.get(index).copied().filter(|_| index < self.count) {
            Some(0) | None => usize::from(default),
            Some(v) => usize::from(v),
        }
    }

    fn csi(&mut self, b: u8) {
        match b {
            b'0'..=b'9' => {
                let index = self.count.max(1) - 1;
                self.count = self.count.max(1);
                if let Some(p) = self.params.get_mut(index) {
                    *p = p.saturating_mul(10).saturating_add(u16::from(b - b'0'));
                }
            }
            b';' => self.count = (self.count.max(1) + 1).min(MAX_PARAMS),
            b'?' => self.private = true,
            0x40..=0x7e => {
                self.state = State::Ground;
                if !self.private {
                    self.command(b);
                }
            }
            _ => self.state = State::Ground,
        }
    }

    fn command(&mut self, b: u8) {
        let (column, row) = self.cursor;
        let n = self.param(0, 1);
        match b {
            b'A' => self.cursor.1 = row.saturating_sub(n),
            b'B' => self.cursor.1 = (row + n).min(self.rows - 1),
            b'C' => self.cursor.0 = (column + n).min(self.columns - 1),
            b'D' => self.cursor.0 = column.saturating_sub(n),
            b'H' | b'f' => {
                self.cursor = (
                    (self.param(1, 1) - 1).min(self.columns - 1),
                    (self.param(0, 1) - 1).min(self.rows - 1),
                )
            }
            b'J' => self.erase_display(self.param(0, 0)),
            b'K' => self.erase_line(self.param(0, 0)),
            b'm' => self.graphics(),
            _ => {}
        }
    }

    fn erase(&mut self, from: usize, to: usize) {
        let blank = self.blank();
        let end = to.min(self.cells.len());
        if let Some(cells) = self.cells.get_mut(from.min(end)..end) {
            cells.fill(blank);
        }
    }

    fn here(&self) -> usize {
        self.cursor.1 * self.columns + self.cursor.0.min(self.columns)
    }

    fn erase_display(&mut self, mode: usize) {
        match mode {
            0 => self.erase(self.here(), self.cells.len()),
            1 => self.erase(0, self.here() + 1),
            _ => self.erase(0, self.cells.len()),
        }
    }

    fn erase_line(&mut self, mode: usize) {
        let start = self.cursor.1 * self.columns;
        match mode {
            0 => self.erase(self.here(), start + self.columns),
            1 => self.erase(start, self.here() + 1),
            _ => self.erase(start, start + self.columns),
        }
    }

    fn graphics(&mut self) {
        let mut i = 0;
        while i < self.count.max(1) {
            match self.params[i] {
                0 => {
                    (self.fg, self.bg, self.bold) = (DEFAULT_FG, DEFAULT_BG, false);
                }
                1 => self.bold = true,
                22 => self.bold = false,
                p @ 30..=37 => self.fg = (p - 30) as u8,
                39 => self.fg = DEFAULT_FG,
                p @ 40..=47 => self.bg = (p - 40) as u8,
                49 => self.bg = DEFAULT_BG,
                p @ 90..=97 => self.fg = (p - 90) as u8 | BRIGHT,
                p @ 100..=107 => self.bg = (p - 100) as u8 | BRIGHT,
                p @ (38 | 48) => {
                    let (colour, used) = self.extended(i + 1);
                    match (p, colour) {
                        (38, Some(c)) => self.fg = c,
                        (_, Some(c)) => self.bg = c,
                        _ => {}
                    }
                    i += used;
                }
                _ => {}
            }
            i += 1;
        }
    }

    fn extended(&self, at: usize) -> (Option<u8>, usize) {
        let channel = |k: usize| (at + k < self.count).then(|| self.params[at + k].min(255) as u8);
        match channel(0) {
            Some(5) => (channel(1), 2),
            Some(2) => match (channel(1), channel(2), channel(3)) {
                (Some(r), Some(g), Some(b)) => (Some(nearest(r, g, b)), 4),
                _ => (None, self.count),
            },
            _ => (None, self.count),
        }
    }
}
