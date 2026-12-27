use hxweb_scene::{Glyph, Stroke};

use crate::css::Style;

const BOLD_FROM: u16 = 600;
const THICKENING: f32 = 1.0 / 52.0;
const SLANT: f32 = 0.2;

#[derive(Clone, Copy, Default)]
pub struct Synthesis {
    bold: bool,
    slant: bool,
}

impl Synthesis {
    pub fn new(style: &Style, heaviest: f32, is_italic: bool) -> Self {
        Self {
            bold: style.font_weight >= BOLD_FROM && heaviest < f32::from(BOLD_FROM),
            slant: style.italic && !is_italic,
        }
    }

    pub fn advance(self, plain: f32) -> f32 {
        match self.bold {
            true => plain + THICKENING,
            false => plain,
        }
    }

    pub fn glyph(self, mut glyph: Glyph) -> Glyph {
        glyph.advance = self.advance(glyph.advance);
        if self.slant {
            glyph.strokes = moved(&glyph.strokes, |x, y| (x + y * SLANT, y));
        }
        if self.bold {
            let second = moved(&glyph.strokes, |x, y| (x + THICKENING, y));
            glyph.strokes.extend(second);
        }
        glyph
    }
}

fn moved(strokes: &[Stroke], to: impl Fn(f32, f32) -> (f32, f32)) -> Vec<Stroke> {
    let shift = |stroke: &Stroke| match *stroke {
        Stroke::Move(x, y) => {
            let (x, y) = to(x, y);
            Stroke::Move(x, y)
        }
        Stroke::Line(x, y) => {
            let (x, y) = to(x, y);
            Stroke::Line(x, y)
        }
        Stroke::Quad(cx, cy, x, y) => {
            let ((cx, cy), (x, y)) = (to(cx, cy), to(x, y));
            Stroke::Quad(cx, cy, x, y)
        }
        Stroke::Close => Stroke::Close,
    };
    strokes.iter().map(shift).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_missing_weight_and_slant_are_made_from_the_outline() {
        let plain = Glyph {
            advance: 0.5,
            strokes: vec![Stroke::Move(0.0, 0.0), Stroke::Line(0.0, 1.0), Stroke::Close],
        };
        let both = Synthesis {
            bold: true,
            slant: true,
        }
        .glyph(plain.clone());
        assert_eq!(both.advance, 0.5 + THICKENING);
        assert_eq!(both.strokes.len(), 6);
        assert_eq!(both.strokes[1], Stroke::Line(SLANT, 1.0));
        assert_eq!(both.strokes[4], Stroke::Line(SLANT + THICKENING, 1.0));
        assert_eq!(Synthesis::default().glyph(plain.clone()), plain);
    }
}
