use crate::font;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Colour(pub u8, pub u8, pub u8);

pub const BACKGROUND: Colour = Colour(0xaa, 0x00, 0x00);
pub const TEXT: Colour = Colour(0xff, 0xff, 0xff);
pub const TITLE: Colour = Colour(0xff, 0xff, 0x55);
pub const FOOTER: Colour = Colour(0xaa, 0xaa, 0xaa);

pub const TITLE_TEXT: &[u8] = b"KERNEL PANIC";
pub const RULE: &[u8] = b"----------------------------------------";
pub const LOG_TITLE: &[u8] = b"Last kernel messages:";
pub const PHOTO: &[u8] = b"Please take a photo of this screen and attach it to the bug report";
pub const HALTED: &[u8] = b"System halted -- power cycle the machine to restart";

pub const TITLE_ROW: usize = 1;
pub const REASON_ROW: usize = TITLE_ROW + 3;
pub const LOG_TITLE_COLUMN: usize = 2;
pub const LOG_COLUMN: usize = 4;
pub const LOG_RIGHT_MARGIN: usize = 2;
pub const PHOTO_FROM_BOTTOM: usize = 3;
pub const HALTED_FROM_BOTTOM: usize = 2;
pub const FOOTER_ROWS: usize = 4;
pub const MAX_COLUMNS: usize = 256;

const TARGET_COLUMNS: usize = 80;
const MAX_SCALE: usize = 4;
const TALL: usize = 2;
const REASON_INDENT: usize = 8;
const MIN_COLUMNS: usize = 40;
const MIN_ROWS: usize = 12;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Geometry {
    pub scale: usize,
    pub scale_y: usize,
    pub columns: usize,
    pub rows: usize,
    pub left: usize,
}

impl Geometry {
    pub fn new(width: usize, height: usize) -> Self {
        let scale = (width / (TARGET_COLUMNS * font::WIDTH)).clamp(1, MAX_SCALE);
        let scale_y = scale * TALL;
        let columns = (width / (font::WIDTH * scale)).min(MAX_COLUMNS);
        Geometry {
            scale,
            scale_y,
            columns,
            rows: height / (font::HEIGHT * scale_y),
            left: (width - columns * font::WIDTH * scale) / 2,
        }
    }

    pub fn cell_width(&self) -> usize {
        font::WIDTH * self.scale
    }

    pub fn cell_height(&self) -> usize {
        font::HEIGHT * self.scale_y
    }

    pub fn origin(&self, column: usize, row: usize) -> (usize, usize) {
        (self.left + column * self.cell_width(), row * self.cell_height())
    }

    pub fn fits(&self) -> bool {
        self.columns >= MIN_COLUMNS && self.rows >= MIN_ROWS
    }

    pub fn centred_column(&self, len: usize) -> usize {
        (self.columns - len.min(self.columns)) / 2
    }

    pub fn reason_width(&self) -> usize {
        self.columns - REASON_INDENT
    }

    pub fn log_rows(&self, title_row: usize) -> Option<usize> {
        let rows = (self.rows - FOOTER_ROWS).checked_sub(title_row + 1)?;
        (rows > 0).then_some(rows)
    }
}
