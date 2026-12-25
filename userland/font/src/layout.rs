use crate::{Psf, TERMINUS};

pub const MIN_COLUMNS: usize = 80;
pub const MIN_ROWS: usize = 25;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Layout {
    pub font: usize,
    pub cell_width: usize,
    pub cell_height: usize,
    pub columns: usize,
    pub rows: usize,
    pub left: usize,
    pub top: usize,
}

impl Layout {
    fn for_font(font: usize, psf: &Psf, width: usize, height: usize) -> Option<Self> {
        let (cell_width, cell_height) = (psf.width(), psf.height());
        let (columns, rows) = (width / cell_width, height / cell_height);
        (columns > 0 && rows > 0).then_some(Self {
            font,
            cell_width,
            cell_height,
            columns,
            rows,
            left: (width - columns * cell_width) / 2,
            top: (height - rows * cell_height) / 2,
        })
    }

    pub fn choose(width: usize, height: usize) -> Option<(Psf<'static>, Self)> {
        let fonts = TERMINUS
            .iter()
            .enumerate()
            .filter_map(|(i, bytes)| Some((i, Psf::parse(bytes).ok()?)));
        let mut smallest = None;
        let mut best = None;
        for (i, psf) in fonts {
            let Some(layout) = Self::for_font(i, &psf, width, height) else {
                continue;
            };
            if smallest.is_none() {
                smallest = Some((psf, layout));
            }
            if layout.columns >= MIN_COLUMNS && layout.rows >= MIN_ROWS {
                best = Some((psf, layout));
            }
        }
        best.or(smallest)
    }

    pub const fn origin(&self, column: usize, row: usize) -> (usize, usize) {
        (self.left + column * self.cell_width, self.top + row * self.cell_height)
    }
}
