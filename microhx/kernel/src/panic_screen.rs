use core::fmt::{self, Write};
use core::sync::atomic::{AtomicBool, Ordering};

use microhx_boot::panic_screen as layout;

use crate::framebuffer::{self, Grid};

const REASON_BYTES: usize = 512;
const LOG_TAIL_BYTES: usize = 2048;

static DRAWN: AtomicBool = AtomicBool::new(false);

struct Buffer<const N: usize> {
    bytes: [u8; N],
    len: usize,
}

impl<const N: usize> Write for Buffer<N> {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        for b in s.bytes() {
            if self.len == N {
                return Err(fmt::Error);
            }
            self.bytes[self.len] = b;
            self.len += 1;
        }
        Ok(())
    }
}

fn reason_lines(grid: &Grid, reason: &[u8], mut row: usize) -> usize {
    let width = grid.geometry.reason_width();
    let mut line = [0u8; layout::MAX_COLUMNS];
    let mut len = 0;
    let flush = |line: &[u8], row: &mut usize| {
        grid.centred(*row, line, layout::TEXT);
        *row += 1;
    };
    for word in reason.split(|&b| b == b' ').filter(|w| !w.is_empty()) {
        let gap = usize::from(len > 0);
        if len + gap + word.len() > width {
            if len > 0 {
                flush(&line[..len], &mut row);
            }
            let mut rest = word;
            while rest.len() > width {
                flush(&rest[..width], &mut row);
                rest = &rest[width..];
            }
            line[..rest.len()].copy_from_slice(rest);
            len = rest.len();
            continue;
        }
        if gap == 1 {
            line[len] = b' ';
            len += 1;
        }
        line[len..len + word.len()].copy_from_slice(word);
        len += word.len();
    }
    if len > 0 {
        flush(&line[..len], &mut row);
    }
    row
}

fn log_tail(grid: &Grid, top: usize) {
    let g = &grid.geometry;
    let Some(rows) = g.log_rows(top) else {
        return;
    };
    grid.left(top, layout::LOG_TITLE_COLUMN, layout::LOG_TITLE, layout::TITLE);
    let mut tail = [0u8; LOG_TAIL_BYTES];
    let head = crate::log::head();
    let (_, n) = crate::log::read(head.saturating_sub(LOG_TAIL_BYTES), &mut tail);
    let lines = tail[..n]
        .split(|&b| b == b'\n')
        .map(|l| l.strip_suffix(b"\r").unwrap_or(l))
        .filter(|l| !l.is_empty());
    let total = lines.clone().count();
    let width = g.columns.saturating_sub(layout::LOG_COLUMN + layout::LOG_RIGHT_MARGIN);
    for (i, line) in lines.skip(total.saturating_sub(rows)).enumerate() {
        let shown = &line[..line.len().min(width)];
        grid.left(top + 1 + i, layout::LOG_COLUMN, shown, layout::TEXT);
    }
}

pub fn show(reason: fmt::Arguments) {
    let Some(screen) = framebuffer::screen() else {
        return;
    };
    if DRAWN.swap(true, Ordering::AcqRel) {
        return;
    }
    let grid = Grid::new(screen, layout::BACKGROUND);
    if !grid.geometry.fits() {
        return;
    }
    let mut text = Buffer::<REASON_BYTES> {
        bytes: [0; REASON_BYTES],
        len: 0,
    };
    let _ = text.write_fmt(reason);
    grid.clear();
    grid.centred(layout::TITLE_ROW, layout::TITLE_TEXT, layout::TITLE);
    grid.centred(layout::TITLE_ROW + 1, layout::RULE, layout::TEXT);
    let after = reason_lines(&grid, &text.bytes[..text.len], layout::REASON_ROW);
    log_tail(&grid, after + 1);
    let rows = grid.geometry.rows;
    grid.centred(rows - layout::PHOTO_FROM_BOTTOM, layout::PHOTO, layout::TITLE);
    grid.centred(rows - layout::HALTED_FROM_BOTTOM, layout::HALTED, layout::FOOTER);
}
