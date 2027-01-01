use alloc::vec::Vec;
use core::ops::{Deref, DerefMut, RangeInclusive};

use super::{Attributes, Cell};

const COMBINING: [RangeInclusive<u32>; 6] = [
    0x0300..=0x036f,
    0x0483..=0x0489,
    0x200b..=0x200f,
    0x20d0..=0x20ff,
    0xfe00..=0xfe0f,
    0xfe20..=0xfe2f,
];
const WIDE: [RangeInclusive<u32>; 12] = [
    0x1100..=0x115f,
    0x2e80..=0x303e,
    0x3041..=0xa4cf,
    0xac00..=0xd7a3,
    0xf900..=0xfaff,
    0xfe30..=0xfe6f,
    0xff00..=0xff60,
    0xffe0..=0xffe6,
    0x1f300..=0x1f64f,
    0x1f680..=0x1f6ff,
    0x1f900..=0x1f9ff,
    0x20000..=0x3fffd,
];
const LINE_DRAWING: [char; 31] = [
    '◆', '▒', '␉', '␌', '␍', '␊', '°', '±', '␤', '␋', '┘', '┐', '┌', '└', '┼', '⎺', '⎻', '─', '⎼', '⎽', '├', '┤', '┴',
    '┬', '│', '≤', '≥', 'π', '≠', '£', '·',
];
const FIRST_DRAWN: u32 = 0x60;

pub fn columns_of(c: char) -> usize {
    let code = u32::from(c);
    let within = |ranges: &[RangeInclusive<u32>]| ranges.iter().any(|range| range.contains(&code));
    match code {
        0..0x300 => 1,
        _ if within(&COMBINING) => 0,
        _ if within(&WIDE) => 2,
        _ => 1,
    }
}

pub(super) fn drawn(c: char) -> char {
    let place = u32::from(c).checked_sub(FIRST_DRAWN);
    place.and_then(|i| LINE_DRAWING.get(i as usize)).copied().unwrap_or(c)
}

#[derive(Clone, Debug, Default)]
pub(super) struct Line {
    cells: Vec<Cell>,
    pub wraps: bool,
}

impl Line {
    pub fn blank(columns: usize, attributes: Attributes) -> Self {
        Self {
            cells: alloc::vec![Cell::blank(attributes); columns],
            wraps: false,
        }
    }

    pub fn widen(&mut self, columns: usize) {
        if self.cells.len() < columns {
            self.cells.resize(columns, Cell::BLANK);
        }
    }

    pub fn cut(&mut self, columns: usize) {
        self.cells.truncate(columns);
        self.wraps = false;
    }
}

impl Deref for Line {
    type Target = [Cell];

    fn deref(&self) -> &[Cell] {
        &self.cells
    }
}

impl DerefMut for Line {
    fn deref_mut(&mut self) -> &mut [Cell] {
        &mut self.cells
    }
}
