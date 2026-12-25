use std::fmt::Write;

use crate::theme::Rgb;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Style {
    pub fg: Option<Rgb>,
    pub bg: Option<Rgb>,
    pub bold: bool,
}

impl Style {
    pub const PLAIN: Self = Self {
        fg: None,
        bg: None,
        bold: false,
    };

    pub const fn fg(colour: Rgb) -> Self {
        Self {
            fg: Some(colour),
            bg: None,
            bold: false,
        }
    }

    pub const fn bold(self) -> Self {
        Self { bold: true, ..self }
    }

    pub const fn on(self, colour: Rgb) -> Self {
        Self {
            bg: Some(colour),
            ..self
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cell {
    pub ch: char,
    pub style: Style,
}

const BLANK: Cell = Cell {
    ch: ' ',
    style: Style {
        fg: None,
        bg: None,
        bold: false,
    },
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Rect {
    pub x: usize,
    pub y: usize,
    pub width: usize,
    pub height: usize,
}

impl Rect {
    pub const fn new(x: usize, y: usize, width: usize, height: usize) -> Self {
        Self { x, y, width, height }
    }

    pub const fn right(self) -> usize {
        self.x + self.width
    }

    pub const fn bottom(self) -> usize {
        self.y + self.height
    }

    pub const fn contains(self, x: usize, y: usize) -> bool {
        x >= self.x && x < self.right() && y >= self.y && y < self.bottom()
    }
}

pub struct Screen {
    pub width: usize,
    pub height: usize,
    cells: Vec<Cell>,
    shown: Vec<Option<Cell>>,
}

impl Screen {
    pub fn new(width: usize, height: usize) -> Self {
        Self {
            width,
            height,
            cells: vec![BLANK; width * height],
            shown: vec![None; width * height],
        }
    }

    pub fn clear(&mut self) {
        self.cells.fill(BLANK);
    }

    pub fn put(&mut self, x: usize, y: usize, ch: char, style: Style) {
        if x < self.width && y < self.height {
            let cell = &mut self.cells[y * self.width + x];
            let bg = style.bg.or(cell.style.bg);
            *cell = Cell {
                ch,
                style: Style { bg, ..style },
            };
        }
    }

    pub fn text(&mut self, x: usize, y: usize, text: &str, style: Style, room: usize) -> usize {
        let mut used = 0;
        for ch in text.chars().take(room) {
            self.put(x + used, y, ch, style);
            used += 1;
        }
        used
    }

    pub fn text_right(&mut self, right: usize, y: usize, text: &str, style: Style) {
        let length = text.chars().count();
        self.text(right.saturating_sub(length), y, text, style, length);
    }

    pub fn paint(&mut self, area: Rect, colour: Rgb) {
        for y in area.y..area.bottom().min(self.height) {
            for x in area.x..area.right().min(self.width) {
                let cell = &mut self.cells[y * self.width + x];
                *cell = Cell {
                    ch: ' ',
                    style: Style {
                        bg: Some(colour),
                        ..BLANK.style
                    },
                };
            }
        }
    }

    pub fn render(&mut self, out: &mut String) {
        let mut cursor = None;
        let mut current = None;
        for y in 0..self.height {
            for x in 0..self.width {
                let index = y * self.width + x;
                let cell = self.cells[index];
                if self.shown[index] == Some(cell) {
                    continue;
                }
                if cursor != Some((x, y)) {
                    let _ = write!(out, "\x1b[{};{}H", y + 1, x + 1);
                }
                if current != Some(cell.style) {
                    select(out, cell.style);
                    current = Some(cell.style);
                }
                out.push(cell.ch);
                self.shown[index] = Some(cell);
                cursor = Some((x + 1, y));
            }
        }
        if current.is_some() {
            out.push_str("\x1b[0m");
        }
    }

    pub fn lines(&self) -> Vec<String> {
        self.cells
            .chunks(self.width.max(1))
            .map(|row| row.iter().map(|c| c.ch).collect::<String>().trim_end().to_string())
            .collect()
    }
}

fn select(out: &mut String, style: Style) {
    out.push_str("\x1b[0");
    if style.bold {
        out.push_str(";1");
    }
    if let Some(Rgb(r, g, b)) = style.fg {
        let _ = write!(out, ";38;2;{r};{g};{b}");
    }
    if let Some(Rgb(r, g, b)) = style.bg {
        let _ = write!(out, ";48;2;{r};{g};{b}");
    }
    out.push('m');
}
