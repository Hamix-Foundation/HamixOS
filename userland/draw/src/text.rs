use hxfont::Psf;

use crate::{Color, ImageMut, Rect};

pub struct Font<'a>(pub Psf<'a>);

pub fn text_width(font: &Font, text: &str) -> u32 {
    (text.chars().count() * font.0.width()) as u32
}

impl Font<'_> {
    pub fn height(&self) -> u32 {
        self.0.height() as u32
    }

    pub fn advance(&self) -> u32 {
        self.0.width() as u32
    }

    pub fn draw_bold(&self, target: &mut ImageMut, x: i32, y: i32, text: &str, color: Color) -> Rect {
        self.draw(target, x, y, text, color);
        let drawn = self.draw(target, x.saturating_add(1), y, text, color);
        Rect::new(x, y, drawn.width + 1, drawn.height)
    }

    pub fn draw(&self, target: &mut ImageMut, x: i32, y: i32, text: &str, color: Color) -> Rect {
        let psf = &self.0;
        let (width, height) = (psf.width(), psf.height());
        let mut pen = x;
        for c in text.chars() {
            let glyph = psf.glyph_at(psf.index_of(c).unwrap_or_else(|| psf.fallback()));
            for row in 0..height {
                for column in 0..width {
                    if psf.lit(glyph, column, row) {
                        target.set(pen + column as i32, y + row as i32, color);
                    }
                }
            }
            pen = pen.saturating_add(width as i32);
        }
        Rect::new(x, y, text_width(self, text), height as u32)
    }
}
