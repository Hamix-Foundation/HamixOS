use alloc::borrow::Cow;
use alloc::collections::BTreeMap;
use alloc::string::String;
use alloc::vec::Vec;
use core::cell::RefCell;

use hxdraw::{Color, Font, ImageMut, Mask, Path, Rect, Transform, text_width};
use hxfont::{Psf, TERMINUS, TrueType};

use crate::style::{Style, TRACKING_UNIT};

pub const LINE_GAP: u32 = 4;
const ELLIPSIS: &str = "...";

struct Glyph {
    mask: Option<Mask>,
    advance: f32,
}

pub struct Face {
    outlines: TrueType<'static>,
    cache: RefCell<BTreeMap<(u16, u32), Glyph>>,
}

impl Face {
    pub fn parse(bytes: &'static [u8]) -> Option<Self> {
        Some(Self {
            outlines: TrueType::parse(bytes).ok()?,
            cache: RefCell::new(BTreeMap::new()),
        })
    }

    pub fn is_fixed(bytes: &[u8]) -> bool {
        let Ok(outlines) = TrueType::parse(bytes) else {
            return false;
        };
        let advance = |c| outlines.glyph_index(c).map(|glyph| outlines.advance(glyph));
        advance('i').is_some_and(|narrow| narrow > 0 && Some(narrow) == advance('W'))
    }

    fn scale(&self, size: u32) -> f32 {
        size as f32 / f32::from(self.outlines.units_per_em())
    }

    fn ascent(&self, size: u32) -> i32 {
        (f32::from(self.outlines.ascender()) * self.scale(size) + 0.5) as i32
    }

    fn line_height(&self, size: u32) -> u32 {
        let o = &self.outlines;
        let units = f32::from(o.ascender()) - f32::from(o.descender()) + f32::from(o.line_gap());
        (units * self.scale(size) + 0.5) as u32
    }

    fn glyph_of(&self, c: char) -> u16 {
        self.outlines.glyph_index(c).unwrap_or(0)
    }

    fn with_glyph<R>(&self, glyph: u16, size: u32, f: impl FnOnce(&Glyph) -> R) -> R {
        let mut cache = self.cache.borrow_mut();
        let entry = cache.entry((glyph, size)).or_insert_with(|| {
            let scale = self.scale(size);
            let mut path = Path::new(Transform {
                scale_x: scale,
                scale_y: -scale,
                dx: 0.0,
                dy: 0.0,
            });
            let mask = match self.outlines.outline(glyph, &mut path) {
                Ok(()) if !path.is_empty() => path.rasterize(),
                _ => None,
            };
            Glyph {
                mask,
                advance: f32::from(self.outlines.advance(glyph)) * scale,
            }
        });
        f(entry)
    }

    fn width(&self, size: u32, tracking: f32, text: &str) -> f32 {
        text.chars()
            .map(|c| self.with_glyph(self.glyph_of(c), size, |g| g.advance) + tracking)
            .sum()
    }

    fn draw(
        &self,
        (size, tracking): (u32, f32),
        target: &mut ImageMut,
        at: (i32, i32),
        text: &str,
        color: Color,
    ) -> Rect {
        let (x, y) = at;
        let baseline = y + self.ascent(size);
        let mut pen = x as f32;
        for c in text.chars() {
            let advance = self.with_glyph(self.glyph_of(c), size, |g| {
                if let Some(mask) = &g.mask {
                    target.draw_mask(mask, (pen + 0.5) as i32, baseline, color);
                }
                g.advance
            });
            pen += advance + tracking;
        }
        Rect::new(x, y, (pen - x as f32 + 0.5) as u32, self.line_height(size))
    }
}

pub struct Fonts {
    sans: Option<Face>,
    bold: Option<Face>,
    mono: Option<Face>,
    bitmap: Vec<Psf<'static>>,
}

impl Fonts {
    pub fn new(sans: Option<Face>, bold: Option<Face>, mono: Option<Face>) -> Option<Self> {
        let bitmap: Vec<Psf<'static>> = TERMINUS.iter().filter_map(|bytes| Psf::parse(bytes).ok()).collect();
        (!bitmap.is_empty()).then_some(Self {
            sans,
            bold,
            mono,
            bitmap,
        })
    }

    pub fn bitmap_only() -> Option<Self> {
        Self::new(None, None, None)
    }

    pub fn set_mono(&mut self, face: Option<Face>) {
        self.mono = face;
    }

    fn terminus(&self, size: u32) -> Font<'static> {
        let fits = self.bitmap.iter().find(|f| f.height() as u32 >= size);
        Font(*fits.or(self.bitmap.last()).unwrap_or(&self.bitmap[0]))
    }
}

enum Renderer<'f> {
    Vector {
        face: &'f Face,
        size: u32,
        fake_bold: bool,
        tracking: f32,
    },
    Bitmap {
        font: Font<'static>,
        bold: bool,
    },
}

pub struct Text<'a> {
    renderer: Renderer<'a>,
    pub content: Cow<'a, str>,
}

impl<'a> Text<'a> {
    pub fn of(fonts: &'a Fonts, style: &Style, content: &'a str) -> Text<'a> {
        let face = match (style.mono, style.bold) {
            (true, _) => fonts.mono.as_ref().map(|f| (f, style.bold)),
            (false, true) => fonts
                .bold
                .as_ref()
                .map(|f| (f, false))
                .or(fonts.sans.as_ref().map(|f| (f, true))),
            (false, false) => fonts.sans.as_ref().map(|f| (f, false)),
        };
        let renderer = match face {
            Some((face, fake_bold)) => Renderer::Vector {
                face,
                size: style.font_size.max(1),
                fake_bold,
                tracking: style.tracking as f32 / TRACKING_UNIT,
            },
            None => Renderer::Bitmap {
                font: fonts.terminus(style.font_size),
                bold: style.bold,
            },
        };
        let content = match style.uppercase {
            true => Cow::Owned(content.to_uppercase()),
            false => Cow::Borrowed(content),
        };
        Text { renderer, content }
    }

    pub fn width_of(&self, s: &str) -> u32 {
        match &self.renderer {
            Renderer::Vector {
                face,
                size,
                fake_bold,
                tracking,
            } => (face.width(*size, *tracking, s) + 0.99) as u32 + u32::from(*fake_bold && !s.is_empty()),
            Renderer::Bitmap { font, bold } => text_width(font, s) + u32::from(*bold && !s.is_empty()),
        }
    }

    pub fn column_width(&self) -> u32 {
        match &self.renderer {
            Renderer::Vector { face, size, .. } => (face.width(*size, 0.0, "M") + 0.5) as u32,
            Renderer::Bitmap { font, .. } => text_width(font, "M"),
        }
    }

    pub fn line_height(&self) -> u32 {
        match &self.renderer {
            Renderer::Vector { face, size, .. } => face.line_height(*size),
            Renderer::Bitmap { font, .. } => font.height(),
        }
    }

    pub fn wrap(&self, width: u32) -> Vec<String> {
        let mut lines = Vec::new();
        for paragraph in self.content.split('\n') {
            let mut line = String::new();
            for word in paragraph.split(' ').filter(|w| !w.is_empty()) {
                let candidate_width = match line.is_empty() {
                    true => self.width_of(word),
                    false => self.width_of(&line) + self.width_of(" ") + self.width_of(word),
                };
                if !line.is_empty() && candidate_width > width {
                    lines.push(core::mem::take(&mut line));
                }
                if !line.is_empty() {
                    line.push(' ');
                }
                line.push_str(word);
            }
            lines.push(line);
        }
        lines
    }

    pub fn wrapped_height(&self, lines: usize) -> u32 {
        let gap = match self.renderer {
            Renderer::Vector { .. } => 0,
            Renderer::Bitmap { .. } => LINE_GAP,
        };
        match lines {
            0 => 0,
            n => n as u32 * self.line_height() + (n as u32 - 1) * gap,
        }
    }

    pub fn line_step(&self) -> u32 {
        self.wrapped_height(2) - self.line_height()
    }

    pub fn fitted(&self, width: u32) -> String {
        if self.width_of(&self.content) <= width {
            return String::from(self.content.as_ref());
        }
        let mut out = String::new();
        for c in self.content.chars() {
            out.push(c);
            if self.width_of(&out) + self.width_of(ELLIPSIS) > width {
                out.pop();
                break;
            }
        }
        out.push_str(ELLIPSIS);
        out
    }

    pub fn draw(&self, target: &mut ImageMut, x: i32, y: i32, line: &str, color: Color) -> Rect {
        match &self.renderer {
            Renderer::Vector {
                face,
                size,
                fake_bold,
                tracking,
            } => {
                let form = (*size, *tracking);
                if *fake_bold {
                    face.draw(form, target, (x + 1, y), line, color);
                }
                face.draw(form, target, (x, y), line, color)
            }
            Renderer::Bitmap { font, bold: true } => font.draw_bold(target, x, y, line, color),
            Renderer::Bitmap { font, bold: false } => font.draw(target, x, y, line, color),
        }
    }

    pub fn offset_of(&self, line: &str, column: usize) -> u32 {
        let prefix: String = line.chars().take(column).collect();
        self.width_of(&prefix)
    }

    pub fn column_at(&self, line: &str, x: i32) -> usize {
        let mut best = 0;
        for i in 0..line.chars().count() {
            let start = self.offset_of(line, i) as i32;
            let end = self.offset_of(line, i + 1) as i32;
            if x < (start + end) / 2 {
                return i;
            }
            best = i + 1;
        }
        best
    }
}
