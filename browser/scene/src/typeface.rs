use alloc::collections::BTreeMap;
use alloc::vec::Vec;

use hxdraw::{Color, ImageMut, Mask, Path, Transform};
use hxfont::{Outline, TrueType};

use crate::crew::Shared;
use crate::item::{FontStyle, TextRun};

const PHASES: f32 = 4.0;
const SIZE_STEPS: f32 = 8.0;
const SLANT: f32 = 0.2;
const MAX_CACHED: usize = 8192;
const TABLED: usize = 0x530;

struct Slanted<'a> {
    path: &'a mut Path,
}

impl Outline for Slanted<'_> {
    fn move_to(&mut self, x: f32, y: f32) {
        self.path.move_to(x + y * SLANT, y);
    }

    fn line_to(&mut self, x: f32, y: f32) {
        self.path.line_to(x + y * SLANT, y);
    }

    fn quad_to(&mut self, cx: f32, cy: f32, x: f32, y: f32) {
        self.path.quad_to(cx + cy * SLANT, cy, x + y * SLANT, y);
    }

    fn close(&mut self) {
        self.path.close();
    }
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct GlyphKey {
    glyph: u32,
    size: u16,
    phase: u8,
    italic: bool,
}

type Masks = Shared<BTreeMap<GlyphKey, Option<Mask>>>;

pub struct Typeface<'a> {
    outlines: TrueType<'a>,
    tabled: [(u16, u16); TABLED],
    masks: Masks,
}

impl<'a> Typeface<'a> {
    pub fn parse(bytes: &'a [u8]) -> Option<Self> {
        let outlines = TrueType::parse(bytes).ok()?;
        let tabled = core::array::from_fn(|i| {
            let c = char::from_u32(i as u32).unwrap_or_default();
            Self::looked_up(&outlines, c)
        });
        Some(Self {
            outlines,
            tabled,
            masks: Masks::default(),
        })
    }

    fn looked_up(outlines: &TrueType, c: char) -> (u16, u16) {
        match outlines.glyph_index(c) {
            Some(glyph) if glyph != 0 => (glyph, outlines.advance(glyph)),
            _ if is_private(c) => (0, 0),
            _ => (0, outlines.advance(0)),
        }
    }

    fn glyph(&self, c: char) -> (u16, u16) {
        match self.tabled.get(c as usize) {
            Some(known) => *known,
            None => Self::looked_up(&self.outlines, c),
        }
    }

    fn scale(&self, size: f32) -> f32 {
        size / f32::from(self.outlines.units_per_em().max(1))
    }

    pub fn has(&self, c: char) -> bool {
        match self.tabled.get(c as usize) {
            Some(known) => known.0 != 0,
            None => self.outlines.glyph_index(c).is_some_and(|g| g != 0),
        }
    }

    pub fn advance(&self, c: char, size: f32) -> f32 {
        f32::from(self.glyph(c).1) * self.scale(size)
    }

    pub fn ascent(&self, size: f32) -> f32 {
        f32::from(self.outlines.ascender()) * self.scale(size)
    }

    pub fn descent(&self, size: f32) -> f32 {
        -f32::from(self.outlines.descender()) * self.scale(size)
    }

    fn rasterize(&self, key: GlyphKey) -> Option<Mask> {
        let scale = self.scale(f32::from(key.size) / SIZE_STEPS);
        let mut path = Path::new(Transform {
            scale_x: scale,
            scale_y: -scale,
            dx: f32::from(key.phase) / PHASES,
            dy: 0.0,
        });
        match key.italic {
            true => self
                .outlines
                .outline(key.glyph as u16, &mut Slanted { path: &mut path })
                .ok()?,
            false => self.outlines.outline(key.glyph as u16, &mut path).ok()?,
        }
        match path.is_empty() {
            true => None,
            false => path.rasterize(),
        }
    }

    fn draw(&self, target: &mut ImageMut, text: &str, line: &Line) -> f32 {
        let scale = self.scale(line.size);
        let glyph_of = |c| {
            let (glyph, advance) = self.glyph(c);
            (u32::from(glyph), f32::from(advance) * scale)
        };
        line.draw(target, text, &self.masks, glyph_of, |key| self.rasterize(key))
    }
}

struct Line {
    x: f32,
    baseline: i32,
    size: f32,
    spacing: f32,
    italic: bool,
    color: Color,
}

impl Line {
    fn draw(
        &self,
        target: &mut ImageMut,
        text: &str,
        masks: &Masks,
        glyph_of: impl Fn(char) -> (u32, f32),
        rasterize: impl Fn(GlyphKey) -> Option<Mask>,
    ) -> f32 {
        let size = (self.size * SIZE_STEPS + 0.5) as u16;
        let clip = target.clip();
        let (left, right) = (clip.x as f32 - 2.0 * self.size, clip.right() as f32);
        let mut pen = self.x;
        let mut placed: Vec<(GlyphKey, i32)> = Vec::with_capacity(text.len());
        for c in text.chars() {
            let (glyph, advance) = glyph_of(c);
            if pen > right {
                break;
            }
            if pen >= left && c != ' ' && (advance > 0.0 || !is_private(c)) {
                let steps = floor(pen * PHASES + 0.5);
                let whole = floor(steps / PHASES);
                let key = GlyphKey {
                    glyph,
                    size,
                    phase: (steps - whole * PHASES) as u8,
                    italic: self.italic,
                };
                placed.push((key, whole as i32));
            }
            pen += advance + self.spacing;
        }
        let missing: Vec<GlyphKey> = masks.read(|known| {
            let is_missing = |(key, _): &(GlyphKey, i32)| (!known.contains_key(key)).then_some(*key);
            placed.iter().filter_map(is_missing).collect()
        });
        if !missing.is_empty() {
            masks.write(|known| {
                if known.len() > MAX_CACHED {
                    known.clear();
                }
                for key in missing {
                    known.entry(key).or_insert_with(|| rasterize(key));
                }
            });
        }
        masks.read(|known| {
            for (key, x) in &placed {
                let made = match known.get(key) {
                    Some(_) => None,
                    None => rasterize(*key),
                };
                if let Some(mask) = known.get(key).unwrap_or(&made) {
                    target.draw_mask(mask, *x, self.baseline, self.color);
                }
            }
        });
        pen
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Stroke {
    Move(f32, f32),
    Line(f32, f32),
    Quad(f32, f32, f32, f32),
    Close,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Glyph {
    pub advance: f32,
    pub strokes: Vec<Stroke>,
}

#[derive(Default)]
pub struct Sketch {
    pub ascent: f32,
    pub descent: f32,
    pub glyphs: BTreeMap<char, Glyph>,
    masks: Masks,
}

pub type Sketches = BTreeMap<u32, Sketch>;

impl Sketch {
    pub fn new(ascent: f32, descent: f32) -> Self {
        Self {
            ascent,
            descent,
            ..Self::default()
        }
    }

    fn rasterize(&self, key: GlyphKey) -> Option<Mask> {
        let glyph = self.glyphs.get(&char::from_u32(key.glyph)?)?;
        let scale = f32::from(key.size) / SIZE_STEPS;
        let mut path = Path::new(Transform {
            scale_x: scale,
            scale_y: -scale,
            dx: f32::from(key.phase) / PHASES,
            dy: 0.0,
        });
        for stroke in &glyph.strokes {
            match *stroke {
                Stroke::Move(x, y) => path.move_to(x, y),
                Stroke::Line(x, y) => path.line_to(x, y),
                Stroke::Quad(cx, cy, x, y) => path.quad_to(cx, cy, x, y),
                Stroke::Close => path.close(),
            }
        }
        match path.is_empty() {
            true => None,
            false => path.rasterize(),
        }
    }

    fn draw(&self, target: &mut ImageMut, text: &str, line: &Line) -> f32 {
        let glyph_of = |c: char| {
            let advance = self.glyphs.get(&c).map_or(0.0, |g| g.advance);
            (u32::from(c), advance * line.size)
        };
        line.draw(target, text, &self.masks, glyph_of, |key| self.rasterize(key))
    }
}

const fn is_private(c: char) -> bool {
    matches!(c, '\u{e000}'..='\u{f8ff}')
}

fn floor(x: f32) -> f32 {
    let whole = x as i32 as f32;
    match whole > x {
        true => whole - 1.0,
        false => whole,
    }
}

fn round(x: f32) -> i32 {
    floor(x + 0.5) as i32
}

pub struct Typefaces<'a> {
    pub sans: Typeface<'a>,
    pub bold: Typeface<'a>,
    pub mono: Typeface<'a>,
}

impl<'a> Typefaces<'a> {
    pub fn parse(sans: &'a [u8], bold: &'a [u8], mono: &'a [u8]) -> Option<Self> {
        Some(Self {
            sans: Typeface::parse(sans)?,
            bold: Typeface::parse(bold)?,
            mono: Typeface::parse(mono)?,
        })
    }

    pub const fn face(&self, style: FontStyle) -> &Typeface<'a> {
        match (style.mono, style.bold) {
            (true, _) => &self.mono,
            (false, true) => &self.bold,
            (false, false) => &self.sans,
        }
    }

    fn covering(&self, style: FontStyle, c: char) -> &Typeface<'a> {
        let own = self.face(style);
        match c.is_ascii() || own.has(c) || !self.mono.has(c) {
            true => own,
            false => &self.mono,
        }
    }

    pub fn advance(&self, style: FontStyle, c: char, size: f32) -> f32 {
        self.covering(style, c).advance(c, size)
    }

    pub fn width(&self, style: FontStyle, size: f32, spacing: f32, text: &str) -> f32 {
        if text.is_ascii() {
            let face = self.face(style);
            let units: u32 = text.chars().map(|c| u32::from(face.glyph(c).1)).sum();
            return units as f32 * face.scale(size) + spacing * text.len() as f32;
        }
        text.chars().map(|c| self.advance(style, c, size) + spacing).sum()
    }

    fn draw_covered(&self, target: &mut ImageMut, style: FontStyle, text: &str, line: &mut Line) -> f32 {
        let mut rest = text;
        while let Some(first) = rest.chars().next() {
            let face = self.covering(style, first);
            let end = rest.find(|c| !core::ptr::eq(self.covering(style, c), face));
            let end = end.unwrap_or(rest.len());
            line.x = face.draw(target, &rest[..end], line);
            rest = &rest[end..];
        }
        line.x
    }

    pub fn draw(&self, target: &mut ImageMut, sketches: &Sketches, run: &TextRun, dx: i32, dy: i32, alpha: u32) {
        let color = match alpha {
            255 => run.color,
            _ => run.color.fade(alpha),
        };
        let mut line = Line {
            x: run.x + dx as f32,
            baseline: round(run.baseline) + dy,
            size: run.size,
            spacing: run.spacing,
            italic: run.style.italic,
            color,
        };
        let Some(sketch) = sketches.get(&run.style.face) else {
            let start = line.x;
            self.draw_covered(target, run.style, &run.text, &mut line);
            if run.style.mono && run.style.bold {
                line.x = start + 1.0;
                self.draw_covered(target, run.style, &run.text, &mut line);
            }
            return;
        };
        let is_known = |c: &char| sketch.glyphs.contains_key(c);
        let mut rest = run.text.as_str();
        while let Some(first) = rest.chars().next() {
            let known = is_known(&first);
            let end = rest.find(|c| is_known(&c) != known).unwrap_or(rest.len());
            line.x = match known {
                true => sketch.draw(target, &rest[..end], &line),
                false => self.draw_covered(target, run.style, &rest[..end], &mut line),
            };
            rest = &rest[end..];
        }
    }
}

#[cfg(test)]
mod tests {
    extern crate std;

    use super::*;

    const NOTO: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../userland/font/fonts/noto/");

    fn font(name: &str) -> &'static [u8] {
        std::fs::read(alloc::format!("{NOTO}{name}.ttf"))
            .expect("a font")
            .leak()
    }

    #[test]
    fn a_sign_the_text_face_lacks_comes_from_the_fixed_one() {
        let faces = Typefaces::parse(
            font("NotoSans-Regular"),
            font("NotoSans-Bold"),
            font("NotoSansMono-Regular"),
        )
        .expect("faces");
        let style = FontStyle::default();
        assert!(!faces.sans.has('≥') && faces.mono.has('≥'));
        assert_eq!(faces.advance(style, '≥', 16.0), faces.mono.advance('≥', 16.0));
        assert_eq!(faces.advance(style, 'a', 16.0), faces.sans.advance('a', 16.0));
        assert_eq!(faces.advance(style, '\u{f1b2}', 16.0), 0.0);
    }
}
