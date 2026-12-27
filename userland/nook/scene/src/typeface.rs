use alloc::collections::BTreeMap;
use core::cell::RefCell;

use hxdraw::{Color, ImageMut, Mask, Path, Transform};
use hxfont::{Outline, TrueType};

use crate::item::{FontStyle, TextRun};

const PHASES: f32 = 4.0;
const SIZE_STEPS: f32 = 8.0;
const SLANT: f32 = 0.2;
const MAX_CACHED: usize = 8192;
const ASCII: usize = 128;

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
    glyph: u16,
    size: u16,
    phase: u8,
    italic: bool,
}

pub struct Typeface<'a> {
    outlines: TrueType<'a>,
    ascii: [(u16, u16); ASCII],
    masks: RefCell<BTreeMap<GlyphKey, Option<Mask>>>,
}

impl<'a> Typeface<'a> {
    pub fn parse(bytes: &'a [u8]) -> Option<Self> {
        let outlines = TrueType::parse(bytes).ok()?;
        let ascii = core::array::from_fn(|i| {
            let glyph = outlines.glyph_index(i as u8 as char).unwrap_or(0);
            (glyph, outlines.advance(glyph))
        });
        Some(Self {
            outlines,
            ascii,
            masks: RefCell::new(BTreeMap::new()),
        })
    }

    fn glyph(&self, c: char) -> (u16, u16) {
        match self.ascii.get(c as usize) {
            Some(known) => *known,
            None => {
                let glyph = self.outlines.glyph_index(c).unwrap_or(0);
                (glyph, self.outlines.advance(glyph))
            }
        }
    }

    fn scale(&self, size: f32) -> f32 {
        size / f32::from(self.outlines.units_per_em().max(1))
    }

    pub fn has(&self, c: char) -> bool {
        self.outlines.glyph_index(c).is_some_and(|g| g != 0)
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
                .outline(key.glyph, &mut Slanted { path: &mut path })
                .ok()?,
            false => self.outlines.outline(key.glyph, &mut path).ok()?,
        }
        match path.is_empty() {
            true => None,
            false => path.rasterize(),
        }
    }

    fn draw(&self, target: &mut ImageMut, run: &TextRun, dx: i32, dy: i32, color: Color) {
        let baseline = round(run.baseline) + dy;
        let size = (run.size * SIZE_STEPS + 0.5) as u16;
        let scale = self.scale(run.size);
        let clip = target.clip();
        let (left, right) = (clip.x as f32 - 2.0 * run.size, clip.right() as f32);
        let mut masks = self.masks.borrow_mut();
        if masks.len() > MAX_CACHED {
            masks.clear();
        }
        let mut pen = run.x + dx as f32;
        for c in run.text.chars() {
            let (glyph, advance) = self.glyph(c);
            if pen > right {
                return;
            }
            if pen >= left && c != ' ' {
                let steps = floor(pen * PHASES + 0.5);
                let whole = floor(steps / PHASES);
                let key = GlyphKey {
                    glyph,
                    size,
                    phase: (steps - whole * PHASES) as u8,
                    italic: run.style.italic,
                };
                let mask = masks.entry(key).or_insert_with(|| self.rasterize(key));
                if let Some(mask) = mask {
                    target.draw_mask(mask, whole as i32, baseline, color);
                }
            }
            pen += f32::from(advance) * scale + run.spacing;
        }
    }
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

    pub fn width(&self, style: FontStyle, size: f32, spacing: f32, text: &str) -> f32 {
        let face = self.face(style);
        let scale = face.scale(size);
        text.chars().map(|c| f32::from(face.glyph(c).1) * scale + spacing).sum()
    }

    pub fn draw(&self, target: &mut ImageMut, run: &TextRun, dx: i32, dy: i32, alpha: u32) {
        let color = match alpha {
            255 => run.color,
            _ => run.color.fade(alpha),
        };
        let face = self.face(run.style);
        face.draw(target, run, dx, dy, color);
        if run.style.mono && run.style.bold {
            face.draw(target, run, dx + 1, dy, color);
        }
    }
}
