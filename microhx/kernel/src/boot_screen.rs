use hxfont::{Layout, Psf};
use microhx_boot::panic_screen::Colour;
use microhx_boot::splash::{self, Geometry, Mode, Rgb, Surface};

use crate::framebuffer::{self, Screen};
use crate::sync::Global;

const MAX_COLUMNS: usize = 256;
const MAX_ROWS: usize = 128;
const ASCII: usize = 128;
const BLANK: u8 = b' ';
const UNPAINTED: u8 = 0;
const UNKNOWN: u8 = b'?';
const ESCAPE: u8 = 0x1b;
const BACKGROUND: Colour = Colour(0, 0, 0);
const FOREGROUND: Colour = Colour(0xaa, 0xaa, 0xaa);
const BLANK_ROW: [u8; MAX_COLUMNS] = [BLANK; MAX_COLUMNS];

type Cells = [[u8; MAX_COLUMNS]; MAX_ROWS];

#[derive(Clone, Copy, PartialEq, Eq)]
enum Escape {
    Idle,
    Started,
    Sequence,
}

struct Painter {
    screen: Screen,
    font: Psf<'static>,
    layout: Layout,
    glyphs: [u16; ASCII],
    splash: Option<Geometry>,
}

impl Surface for Painter {
    fn width(&self) -> usize {
        self.screen.width()
    }

    fn height(&self) -> usize {
        self.screen.height()
    }

    fn get(&self, x: usize, y: usize) -> Rgb {
        Rgb::decode(self.screen.get(x, y), self.screen.format())
    }

    fn put(&mut self, x: usize, y: usize, colour: Rgb) {
        self.screen
            .put(x, y, self.screen.encode(Colour(colour.0, colour.1, colour.2)));
    }
}

impl Painter {
    fn new(screen: Screen, mode: Mode) -> Option<Self> {
        let (font, layout) = Layout::choose(screen.width(), screen.height())?;
        let fallback = font.index_of('?').unwrap_or(0) as u16;
        let mut glyphs = [fallback; ASCII];
        for (code, slot) in glyphs.iter_mut().enumerate().skip(usize::from(BLANK)) {
            if let Some(i) = char::from_u32(code as u32).and_then(|c| font.index_of(c)) {
                *slot = i as u16;
            }
        }
        let splash = match mode.shows_logo() {
            true => Geometry::new(screen.width(), screen.height()),
            false => None,
        };
        Some(Self {
            screen,
            font,
            layout,
            glyphs,
            splash,
        })
    }

    fn under_splash(&self, column: usize, row: usize) -> bool {
        let (x, y) = self.layout.origin(column, row);
        self.splash
            .is_some_and(|g| g.overlaps(x, y, self.layout.cell_width, self.layout.cell_height))
    }

    fn cell(&mut self, column: usize, row: usize, c: u8, colour: u32) {
        let glyph = self.font.glyph_at(usize::from(self.glyphs[usize::from(c) % ASCII]));
        let background = self.screen.encode(BACKGROUND);
        let (left, top) = self.layout.origin(column, row);
        for y in 0..self.layout.cell_height {
            for x in 0..self.layout.cell_width {
                let lit = self.font.lit(glyph, x, y);
                self.screen
                    .put(left + x, top + y, if lit { colour } else { background });
            }
        }
    }
}

struct Text {
    cells: Cells,
    shown: Cells,
    columns: usize,
    rows: usize,
    column: usize,
    row: usize,
    escape: Escape,
    painter: Option<Painter>,
    mode: Mode,
    progress: u16,
    released: bool,
}

static STATE: Global<Text> = Global::new(Text {
    cells: [BLANK_ROW; MAX_ROWS],
    shown: [BLANK_ROW; MAX_ROWS],
    columns: MAX_COLUMNS,
    rows: MAX_ROWS,
    column: 0,
    row: 0,
    escape: Escape::Idle,
    painter: None,
    mode: Mode::Console,
    progress: 0,
    released: false,
});

impl Text {
    fn put(&mut self, b: u8) {
        match (self.escape, b) {
            (Escape::Started, b'[') => self.escape = Escape::Sequence,
            (Escape::Started, _) | (Escape::Sequence, 0x40..=0x7e) => self.escape = Escape::Idle,
            (Escape::Sequence, _) => {}
            (Escape::Idle, ESCAPE) => self.escape = Escape::Started,
            (Escape::Idle, b'\n') => self.newline(),
            (Escape::Idle, b'\r') => self.column = 0,
            (Escape::Idle, 0x20..=0x7e) => self.glyph(b),
            (Escape::Idle, 0xc0..) => self.glyph(UNKNOWN),
            _ => {}
        }
    }

    fn glyph(&mut self, b: u8) {
        if self.column == self.columns {
            self.newline();
        }
        self.cells[self.row][self.column] = b;
        self.column += 1;
    }

    fn newline(&mut self) {
        self.column = 0;
        if self.row + 1 < self.rows {
            self.row += 1;
            return;
        }
        self.cells.copy_within(1..self.rows, 0);
        self.cells[self.rows - 1] = BLANK_ROW;
    }

    fn reflow(&mut self, columns: usize, rows: usize) {
        self.shown.copy_from_slice(&self.cells);
        let (last_row, last_column) = (self.row, self.column);
        self.cells.fill(BLANK_ROW);
        (self.columns, self.rows, self.column, self.row) = (columns, rows, 0, 0);
        for line in 0..=last_row {
            if line > 0 {
                self.newline();
            }
            let len = match line == last_row {
                true => last_column,
                false => self.shown[line].iter().rposition(|&b| b != BLANK).map_or(0, |i| i + 1),
            };
            for i in 0..len {
                self.glyph(self.shown[line][i]);
            }
        }
        self.shown.fill(BLANK_ROW);
    }

    fn paint(&mut self) {
        let progress = self.progress;
        let Some(painter) = &mut self.painter else {
            return;
        };
        if !self.mode.shows_text() {
            return;
        }
        let colour = painter.screen.encode(FOREGROUND);
        let cells = (0..self.rows).flat_map(|row| (0..self.columns).map(move |column| (column, row)));
        let covered = cells.clone().any(|(column, row)| {
            self.shown[row][column] != self.cells[row][column] && painter.under_splash(column, row)
        });
        if covered {
            for (column, row) in cells.clone().filter(|&(column, row)| painter.under_splash(column, row)) {
                self.shown[row][column] = UNPAINTED;
            }
        }
        for (column, row) in cells {
            let c = self.cells[row][column];
            if self.shown[row][column] != c {
                painter.cell(column, row, c, colour);
                self.shown[row][column] = c;
            }
        }
        if covered && let Some(g) = painter.splash {
            splash::draw(painter, &g, progress);
        }
    }

    fn draw_splash(&mut self) {
        let progress = self.progress;
        if let Some(painter) = &mut self.painter
            && let Some(g) = painter.splash
        {
            splash::draw(painter, &g, progress);
        }
    }

    fn draw_bar(&mut self) {
        let progress = self.progress;
        if let Some(painter) = &mut self.painter
            && let Some(g) = painter.splash
        {
            splash::draw_bar(painter, &g, progress);
        }
    }
}

pub fn configure(cmdline: &str) {
    STATE.get().mode = Mode::from_cmdline(cmdline);
}

pub fn mode() -> Mode {
    STATE.get().mode
}

pub fn progress() -> u16 {
    STATE.get().progress
}

pub fn attach() {
    let Some(screen) = framebuffer::screen() else {
        return;
    };
    let text = STATE.get();
    if text.released {
        return;
    }
    let Some(painter) = Painter::new(screen, text.mode) else {
        return;
    };
    let (columns, rows) = (painter.layout.columns, painter.layout.rows);
    text.reflow(columns.min(MAX_COLUMNS), rows.min(MAX_ROWS));
    screen.fill(screen.encode(BACKGROUND));
    text.painter = Some(painter);
    text.progress = text.progress.max(splash::KERNEL_STARTED);
    text.paint();
    text.draw_splash();
}

pub fn advance(permille: u16) {
    let text = STATE.get();
    if text.released || permille <= text.progress {
        return;
    }
    text.progress = permille;
    text.draw_bar();
}

pub fn write(bytes: &[u8]) {
    let text = STATE.get();
    if !text.released {
        bytes.iter().for_each(|&b| text.put(b));
    }
}

pub fn paint() {
    STATE.get().paint();
}

pub fn release() {
    let text = STATE.get();
    text.released = true;
    text.painter = None;
}
