use alloc::vec::Vec;
use core::ops::Range;

use hxdraw::{Color, ImageMut, Rect};
use nook_ui::colors::readable;
use nook_ui::fonts::Text;
use nook_ui::terminal::{Cell, Position, Shade, Terminal, columns_of, palette, shapes};
use nook_ui::{Fonts, Style};

use crate::looks::background_of;

const LEAST_CONTRAST: u32 = 60;
const DIM_WEIGHT: u32 = 96;
const SELECTION_WEIGHT: u32 = 72;
const LINE_SHARE: u32 = 16;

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
        width: text.column_width().max(1),
        height: text.line_height().max(1),
    }
}

pub struct Painter<'a> {
    regular: Text<'a>,
    bold: Text<'a>,
    foreground: Color,
    background: Color,
    metrics: Metrics,
    origin: (i32, i32),
}

impl<'a> Painter<'a> {
    pub fn new(fonts: &'a Fonts, style: &Style, metrics: Metrics, origin: (i32, i32)) -> Self {
        let mut bold = style.clone();
        bold.bold = true;
        Self {
            regular: Text::of(fonts, style, ""),
            bold: Text::of(fonts, &bold, ""),
            foreground: style.color,
            background: background_of(style),
            metrics,
            origin,
        }
    }

    fn colors(&self, cell: &Cell) -> (Color, Color) {
        let a = cell.attributes;
        let mut fg = shade(a.foreground, self.foreground);
        let bg = shade(a.background, self.background);
        if matches!(a.foreground, Shade::Indexed(_)) && a.background == Shade::Default {
            fg = readable(fg, bg, LEAST_CONTRAST);
        }
        if a.dim {
            fg = fg.mix(bg, DIM_WEIGHT);
        }
        match a.inverse {
            true => (bg, fg),
            false => (fg, bg),
        }
    }

    fn cell_rect(&self, row: usize, column: usize, columns: usize) -> Rect {
        let m = self.metrics;
        Rect::new(
            self.origin.0 + (column as u32 * m.width) as i32,
            self.origin.1 + (row as u32 * m.height) as i32,
            columns as u32 * m.width,
            m.height,
        )
    }

    fn glyph(&self, image: &mut ImageMut, cell: &Cell, at: Rect, color: Color) {
        if matches!(cell.ch, ' ' | Cell::REST) || shapes::draw(image, cell.ch, at, color) {
            return;
        }
        let mut buf = [0u8; 4];
        let text = match cell.attributes.bold {
            true => &self.bold,
            false => &self.regular,
        };
        text.draw(image, at.x, at.y, cell.ch.encode_utf8(&mut buf), color);
    }

    fn paint_line(&self, image: &mut ImageMut, line: &[Cell], row: usize, selected: Range<usize>) {
        let look = |column: usize, cell: &Cell| {
            let (fg, bg) = self.colors(cell);
            match selected.contains(&column) {
                true => (fg, bg.mix(self.foreground, SELECTION_WEIGHT)),
                false => (fg, bg),
            }
        };
        for (column, cell) in line.iter().enumerate() {
            let (_, bg) = look(column, cell);
            if bg != self.background {
                image.fill(self.cell_rect(row, column, 1), bg);
            }
        }
        for (column, cell) in line.iter().enumerate() {
            let (fg, _) = look(column, cell);
            let at = self.cell_rect(row, column, columns_of(cell.ch).max(1));
            self.glyph(image, cell, at, fg);
            let thickness = (at.height / LINE_SHARE).max(1);
            if cell.attributes.underline {
                let y = at.y + (at.height - 2 * thickness) as i32;
                image.fill(Rect::new(at.x, y, at.width, thickness), fg);
            }
            if cell.attributes.struck {
                let y = at.y + (at.height / 2) as i32;
                image.fill(Rect::new(at.x, y, at.width, thickness), fg);
            }
        }
    }

    pub fn paint(&self, term: &Terminal, image: &mut ImageMut, focused: bool, rows: Range<usize>) {
        let (_, columns) = term.size();
        for row in rows.clone() {
            let line = term.line(row);
            let selected = term.selected_columns(row).unwrap_or(0..0);
            self.paint_line(image, &line[..line.len().min(columns)], row, selected);
        }
        let Some(at) = term.cursor().filter(|c| rows.contains(&c.row)) else {
            return;
        };
        let cell = term.line(at.row).get(at.column).copied().unwrap_or(Cell::BLANK);
        let place = self.cell_rect(at.row, at.column, columns_of(cell.ch).max(1));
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
struct ShownLine {
    cells: Vec<Cell>,
    selected: Option<Range<usize>>,
}

#[derive(Default)]
pub struct Shown {
    lines: Vec<ShownLine>,
    cursor: Option<Position>,
    focused: bool,
}

impl Shown {
    pub fn changed_rows(&mut self, term: &Terminal, focused: bool) -> Option<Range<usize>> {
        let (rows, _) = term.size();
        let cursor = term.cursor();
        let whole = self.lines.len() != rows || self.focused != focused;
        self.lines.resize_with(rows, ShownLine::default);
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
            let selected = term.selected_columns(row);
            if whole || shown.cells != line || shown.selected != selected {
                shown.cells.clear();
                shown.cells.extend_from_slice(line);
                shown.selected = selected;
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
