use alloc::vec::Vec;
use core::ops::Range;

use hxdraw::{Color, ImageMut, Rect};
use nook_ui::fonts::Text;
use nook_ui::style::Fill;
use nook_ui::terminal::{Cell, Position, Shade, Terminal, palette};
use nook_ui::{Fonts, Style};

const UNDERLINE: u32 = 1;

#[derive(Clone, Copy)]
pub struct Metrics {
    pub width: u32,
    pub height: u32,
}

fn shade(s: Shade, default: Color) -> Color {
    match s {
        Shade::Default => default,
        Shade::Indexed(i) => {
            let (r, g, b) = palette(i);
            Color::rgb(r, g, b)
        }
        Shade::Rgb(r, g, b) => Color::rgb(r, g, b),
    }
}

pub fn background_of(style: &Style) -> Color {
    match style.fill {
        Fill::Solid(c) => c,
        _ => Color::WHITE,
    }
}

pub fn inner(frame: Rect, style: &Style) -> Rect {
    let p = style.padding;
    Rect::new(
        frame.x + p.left as i32,
        frame.y + p.top as i32,
        frame.width.saturating_sub(p.left + p.right),
        frame.height.saturating_sub(p.top + p.bottom),
    )
}

pub fn metrics(fonts: &Fonts, style: &Style) -> Metrics {
    let text = Text::of(fonts, style, "");
    Metrics {
        width: text.width_of("M").max(1),
        height: text.line_height().max(1),
    }
}

pub struct Painter<'a> {
    pub regular: Text<'a>,
    pub bold: Text<'a>,
    pub foreground: Color,
    pub background: Color,
    pub metrics: Metrics,
    pub origin: (i32, i32),
}

impl Painter<'_> {
    fn colors(&self, cell: &Cell) -> (Color, Color) {
        let a = cell.attributes;
        let fg = shade(a.foreground, self.foreground);
        let bg = shade(a.background, self.background);
        match a.inverse {
            true => (bg, fg),
            false => (fg, bg),
        }
    }

    fn cell_rect(&self, row: usize, column: usize) -> Rect {
        let m = self.metrics;
        Rect::new(
            self.origin.0 + (column as u32 * m.width) as i32,
            self.origin.1 + (row as u32 * m.height) as i32,
            m.width,
            m.height,
        )
    }

    fn glyph(&self, image: &mut ImageMut, cell: &Cell, at: Rect, color: Color) {
        if cell.ch == ' ' {
            return;
        }
        let mut buf = [0u8; 4];
        let text = match cell.attributes.bold {
            true => &self.bold,
            false => &self.regular,
        };
        text.draw(image, at.x, at.y, cell.ch.encode_utf8(&mut buf), color);
    }

    fn paint_cell(&self, image: &mut ImageMut, cell: &Cell, at: Rect) {
        let (fg, bg) = self.colors(cell);
        if bg != self.background {
            image.fill(at, bg);
        }
        self.glyph(image, cell, at, fg);
        if cell.attributes.underline {
            let line = Rect::new(at.x, at.y + at.height as i32 - 2, at.width, UNDERLINE);
            image.fill(line, fg);
        }
    }

    pub fn paint(&self, term: &Terminal, image: &mut ImageMut, focused: bool, rows: Range<usize>) {
        let (_, columns) = term.size();
        for row in rows.clone() {
            let line = term.line(row);
            for column in 0..columns {
                let cell = line.get(column).copied().unwrap_or(Cell::BLANK);
                self.paint_cell(image, &cell, self.cell_rect(row, column));
            }
        }
        let Some(at) = term.cursor().filter(|c| rows.contains(&c.row)) else {
            return;
        };
        let cell = term.line(at.row).get(at.column).copied().unwrap_or(Cell::BLANK);
        let place = self.cell_rect(at.row, at.column);
        let (fg, bg) = self.colors(&cell);
        match focused {
            true => {
                image.fill(place, fg);
                self.glyph(image, &cell, place, bg);
            }
            false => image.outline(place, 1, fg),
        }
    }
}

#[derive(Default)]
pub struct Shown {
    lines: Vec<Vec<Cell>>,
    cursor: Option<Position>,
    focused: bool,
}

impl Shown {
    pub fn changed_rows(&mut self, term: &Terminal, focused: bool) -> Option<Range<usize>> {
        let (rows, _) = term.size();
        let cursor = term.cursor();
        let whole = self.lines.len() != rows || self.focused != focused;
        self.lines.resize(rows, Vec::new());
        let mut changed: Option<Range<usize>> = None;
        let mut include = |row: usize| {
            changed = Some(
                changed
                    .clone()
                    .map_or(row..row + 1, |c| c.start.min(row)..c.end.max(row + 1)),
            );
        };
        for (row, shown) in self.lines.iter_mut().enumerate() {
            let line = term.line(row);
            if whole || shown.as_slice() != line {
                shown.clear();
                shown.extend_from_slice(line);
                include(row);
            }
        }
        if cursor != self.cursor {
            for at in [self.cursor, cursor].into_iter().flatten() {
                include(at.row);
            }
        }
        self.cursor = cursor;
        self.focused = focused;
        changed
    }
}
