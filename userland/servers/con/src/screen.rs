use alloc::vec::Vec;

use hxfont::{Layout, Psf};
use hxrt::sys::abi::bootinfo::extra::pixel;
use microhx_boot::splash::{self, Geometry, Mode, Rgb, Surface};

use crate::terminal::{Cell, Terminal};
use hxgpu::Canvas;

const BAR_STEP: u16 = 12;
const COLOURS: usize = 256;
const CUBE_LEVELS: [u8; 6] = [0x00, 0x5f, 0x87, 0xaf, 0xd7, 0xff];
const CUBE_START: usize = 16;
const GREY_START: usize = 232;
const GREY_BASE: usize = 8;
const GREY_STEP: usize = 10;
const BASIC: [(u8, u8, u8); 16] = [
    (0x00, 0x00, 0x00),
    (0xaa, 0x00, 0x00),
    (0x00, 0xaa, 0x00),
    (0xaa, 0x55, 0x00),
    (0x00, 0x00, 0xaa),
    (0xaa, 0x00, 0xaa),
    (0x00, 0xaa, 0xaa),
    (0xaa, 0xaa, 0xaa),
    (0x55, 0x55, 0x55),
    (0xff, 0x55, 0x55),
    (0x55, 0xff, 0x55),
    (0xff, 0xff, 0x55),
    (0x55, 0x55, 0xff),
    (0xff, 0x55, 0xff),
    (0x55, 0xff, 0xff),
    (0xff, 0xff, 0xff),
];

fn xterm(index: usize) -> (u8, u8, u8) {
    match index {
        0..CUBE_START => BASIC[index],
        CUBE_START..GREY_START => {
            let cube = index - CUBE_START;
            (CUBE_LEVELS[cube / 36], CUBE_LEVELS[cube / 6 % 6], CUBE_LEVELS[cube % 6])
        }
        _ => {
            let level = (GREY_BASE + (index - GREY_START) * GREY_STEP) as u8;
            (level, level, level)
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScreenError {
    Format,
    NoFont,
}

struct Glyphs {
    font: Psf<'static>,
    index: Vec<(char, usize)>,
    fallback: usize,
}

impl Glyphs {
    fn new(font: Psf<'static>) -> Self {
        let mut index: Vec<(char, usize)> = font.chars().map(|(i, c)| (c, i)).collect();
        index.sort_unstable();
        index.dedup_by_key(|&mut (c, _)| c);
        Self {
            fallback: font.fallback(),
            font,
            index,
        }
    }

    fn glyph(&self, c: char) -> &'static [u8] {
        let at = self
            .index
            .binary_search_by_key(&c, |&(ch, _)| ch)
            .map_or(self.fallback, |i| self.index[i].1);
        self.font.glyph_at(at)
    }
}

struct Dirty {
    first: usize,
    end: usize,
}

impl Dirty {
    const CLEAN: Self = Self {
        first: usize::MAX,
        end: 0,
    };

    fn add(&mut self, first: usize, end: usize) {
        self.first = self.first.min(first);
        self.end = self.end.max(end);
    }

    fn take(&mut self) -> Option<(usize, usize)> {
        let range = (self.first < self.end).then_some((self.first, self.end));
        *self = Self::CLEAN;
        range
    }
}

struct Splash {
    mode: Mode,
    geometry: Geometry,
    drawn: bool,
    shown: u16,
    target: u16,
    bar: bool,
}

pub struct Screen {
    splash: Option<Splash>,
    format: u32,
    width: usize,
    height: usize,
    layout: Layout,
    glyphs: Glyphs,
    palette: [u32; COLOURS],
    pixels: Canvas,
    shown: Vec<Option<Cell>>,
    cursor: Option<(usize, usize)>,
    dirty: Dirty,
}

impl Surface for Screen {
    fn width(&self) -> usize {
        self.width
    }

    fn height(&self) -> usize {
        self.height
    }

    fn get(&self, x: usize, y: usize) -> Rgb {
        match x < self.width && y < self.height {
            true => Rgb::decode(self.pixels[y * self.width + x], self.format),
            false => splash::BLACK,
        }
    }

    fn put(&mut self, x: usize, y: usize, colour: Rgb) {
        if x >= self.width || y >= self.height {
            return;
        }
        if let Some(value) = encode(self.format, (colour.0, colour.1, colour.2)) {
            self.pixels[y * self.width + x] = value;
            self.dirty.add(y, y + 1);
        }
    }
}

fn encode(format: u32, (r, g, b): (u8, u8, u8)) -> Option<u32> {
    let (r, g, b) = (u32::from(r), u32::from(g), u32::from(b));
    match format {
        pixel::RGBX8888 => Some(b << 16 | g << 8 | r),
        pixel::BGRX8888 => Some(r << 16 | g << 8 | b),
        _ => None,
    }
}

impl Screen {
    pub fn new(mut pixels: Canvas, mode: Mode) -> Result<Self, ScreenError> {
        let info = pixels.mode;
        let (width, height) = (info.width as usize, info.height as usize);
        let (font, layout) = Layout::choose(width, height).ok_or(ScreenError::NoFont)?;
        let mut palette = [0; COLOURS];
        for (index, dst) in palette.iter_mut().enumerate() {
            *dst = encode(info.format, xterm(index)).ok_or(ScreenError::Format)?;
        }
        let splash = match mode.shows_logo() {
            true => Geometry::new(width, height).map(|geometry| Splash {
                mode,
                geometry,
                drawn: false,
                shown: splash::CONSOLE_STARTED,
                target: splash::CONSOLE_STARTED,
                bar: true,
            }),
            false => None,
        };
        pixels.fill(palette[0]);
        let mut screen = Self {
            splash,
            format: info.format,
            width,
            height,
            layout,
            glyphs: Glyphs::new(font),
            palette,
            pixels,
            shown: alloc::vec![None; layout.columns * layout.rows],
            cursor: None,
            dirty: Dirty::CLEAN,
        };
        screen.dirty.add(0, height);
        Ok(screen)
    }

    pub fn columns(&self) -> usize {
        self.layout.columns
    }

    pub fn rows(&self) -> usize {
        self.layout.rows
    }

    fn text_hidden(&self) -> bool {
        self.splash.as_ref().is_some_and(|s| s.mode == Mode::Logo)
    }

    fn under_splash(&self, column: usize, row: usize) -> bool {
        let (x, y) = self.layout.origin(column, row);
        let (w, h) = (self.layout.cell_width, self.layout.cell_height);
        self.splash.as_ref().is_some_and(|s| s.geometry.overlaps(x, y, w, h))
    }

    fn uncover_splash(&mut self) {
        let columns = self.layout.columns;
        for index in 0..self.shown.len() {
            if self.under_splash(index % columns, index / columns) {
                self.shown[index] = None;
            }
        }
        if let Some(splash) = &mut self.splash {
            splash.drawn = false;
        }
    }

    fn draw(&mut self, column: usize, row: usize, cell: Cell, inverse: bool) {
        let (mut fg, mut bg) = (self.palette[usize::from(cell.fg)], self.palette[usize::from(cell.bg)]);
        if inverse {
            core::mem::swap(&mut fg, &mut bg);
        }
        let glyph = self.glyphs.glyph(cell.ch);
        let font = self.glyphs.font;
        let (x, y) = self.layout.origin(column, row);
        let (w, h) = (self.layout.cell_width, self.layout.cell_height);
        for line in 0..h {
            let start = (y + line) * self.width + x;
            let Some(pixels) = self.pixels.get_mut(start..start + w) else {
                return;
            };
            for (i, px) in pixels.iter_mut().enumerate() {
                *px = if font.lit(glyph, i, line) { fg } else { bg };
            }
        }
        self.dirty.add(y, y + h);
    }

    pub fn progress(&mut self, permille: u16) {
        if let Some(splash) = &mut self.splash {
            splash.target = splash.target.max(permille.min(splash::PERMILLE));
        }
    }

    pub fn bar_full(&self) -> bool {
        self.splash.as_ref().is_none_or(|s| s.shown >= splash::PERMILLE)
    }

    pub fn hide_bar(&mut self) {
        let Some(geometry) = self.splash.as_ref().filter(|s| s.bar).map(|s| s.geometry) else {
            return;
        };
        let background = self.palette[0];
        for y in geometry.bar_y..(geometry.bar_y + geometry.bar_height).min(self.height) {
            let row = y * self.width;
            let end = (geometry.bar_x + geometry.bar_width).min(self.width);
            if let Some(pixels) = self.pixels.get_mut(row + geometry.bar_x..row + end) {
                pixels.fill(background);
            }
        }
        self.dirty.add(geometry.bar_y, geometry.bar_y + geometry.bar_height);
        self.uncover_splash();
        if let Some(splash) = &mut self.splash {
            splash.bar = false;
        }
    }

    pub fn animating(&self) -> bool {
        self.splash.as_ref().is_some_and(|s| s.shown < s.target)
    }

    pub fn finish_splash(&mut self) {
        if self.splash.take().is_none() {
            return;
        }
        self.pixels.fill(self.palette[0]);
        self.shown.fill(None);
        self.cursor = None;
        self.dirty.add(0, self.height);
    }

    fn paint_splash(&mut self) {
        let Some(mut splash) = self.splash.take() else {
            return;
        };
        let next = splash.target.min(splash.shown.saturating_add(BAR_STEP));
        if !splash.drawn {
            splash.shown = next;
            match splash.bar {
                true => splash::draw(self, &splash.geometry, splash.shown),
                false => splash::draw_logo(self, &splash.geometry),
            }
            splash.drawn = true;
        } else if splash.bar && next != splash.shown {
            splash.shown = next;
            splash::draw_bar(self, &splash.geometry, splash.shown);
        }
        self.splash = Some(splash);
    }

    fn scroll(&mut self, lines: usize) {
        if self.text_hidden() {
            return;
        }
        let (columns, rows) = (self.layout.columns, self.layout.rows);
        if let Some((column, row)) = self.cursor.take()
            && let Some(slot) = self.shown.get_mut(row * columns + column)
        {
            *slot = None;
        }
        if lines >= rows {
            self.shown.fill(None);
            return;
        }
        self.shown.copy_within(lines * columns.., 0);
        let kept = (rows - lines) * columns;
        self.shown[kept..].fill(None);
        let top = self.layout.top;
        let shift = lines * self.layout.cell_height * self.width;
        let body = top * self.width..(top + rows * self.layout.cell_height) * self.width;
        self.pixels.copy_within(body.start + shift..body.end, body.start);
        self.dirty.add(top, top + rows * self.layout.cell_height);
        if self.splash.is_some() {
            self.forget_moved_splash(lines);
            self.uncover_splash();
        }
    }

    fn forget_moved_splash(&mut self, lines: usize) {
        let columns = self.layout.columns;
        let rows = (0..self.layout.rows).filter(|&row| (0..columns).any(|column| self.under_splash(column, row)));
        let (Some(first), Some(last)) = (rows.clone().min(), rows.max()) else {
            return;
        };
        let moved = first.saturating_sub(lines) * columns..(last + 1) * columns;
        self.shown[moved].fill(None);
    }

    pub fn show(&mut self, terminal: &mut Terminal) {
        let scrolled = terminal.take_scrolled();
        if scrolled > 0 {
            self.scroll(scrolled);
        }
        let (columns, rows) = (self.layout.columns, self.layout.rows);
        let cursor = (terminal.cursor.0.min(columns - 1), terminal.cursor.1.min(rows - 1));
        if self.text_hidden() {
            self.paint_splash();
            self.flush();
            return;
        }
        let covered = (0..rows * columns).any(|index| {
            let (column, row) = (index % columns, index / columns);
            let moved = self.cursor == Some((column, row)) || cursor == (column, row);
            self.under_splash(column, row) && (moved || self.shown[index] != Some(terminal.cell(column, row)))
        });
        if covered {
            self.uncover_splash();
        }
        for row in 0..rows {
            for column in 0..columns {
                let cell = terminal.cell(column, row);
                let index = row * columns + column;
                let moved = self.cursor == Some((column, row)) || cursor == (column, row);
                if self.shown[index] != Some(cell) || moved {
                    self.draw(column, row, cell, cursor == (column, row));
                    self.shown[index] = Some(cell);
                }
            }
        }
        self.cursor = Some(cursor);
        self.paint_splash();
        self.flush();
    }

    fn flush(&mut self) {
        let Some((first, end)) = self.dirty.take() else {
            return;
        };
        self.pixels.flush(first, end.min(self.height));
    }
}
