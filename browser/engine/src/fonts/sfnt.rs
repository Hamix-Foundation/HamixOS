use std::cell::OnceCell;

use hxweb_scene::{Glyph, Stroke};

use super::bytes::Bytes;
use super::cff::Cff;
use super::container::Tables;
use super::ligature::Ligatures;
use super::shape::{Placed, Shape};
use super::variation::{Axis, Shifts, axes};

const MAX_DEPTH: usize = 6;
const MAX_STROKES: usize = 100_000;
const USES_TYPOGRAPHIC: u16 = 1 << 7;

#[derive(Clone, Copy)]
enum Map {
    Segments(usize),
    Groups(usize),
}

pub struct Font {
    tables: Tables,
    cff: Option<Cff>,
    map: Map,
    glyphs: u16,
    advances: Vec<u16>,
    has_long_offsets: bool,
    units: f32,
    pub ascent: f32,
    pub descent: f32,
    axes: Vec<Axis>,
    ligatures: OnceCell<Ligatures>,
}

fn character_map(cmap: &[u8]) -> Option<Map> {
    let mut r = Bytes::from(cmap, 2);
    let count = r.word()?;
    let mut segments = None;
    for _ in 0..count {
        let (platform, encoding, at) = (r.word()?, r.word()?, r.long()? as usize);
        match (platform, encoding, Bytes::from(cmap, at).word()?) {
            (0, _, 12) | (3, 10, 12) => return Some(Map::Groups(at)),
            (0, _, 4) | (3, 0 | 1, 4) => segments = Some(Map::Segments(at)),
            _ => {}
        }
    }
    segments
}

impl Font {
    pub fn parse(data: &[u8]) -> Option<Self> {
        let tables = Tables::open(data)?;
        let mut head = Bytes::from(tables.get(b"head"), 18);
        let units = f32::from(head.word().filter(|u| *u > 0)?);
        head.at = 50;
        let has_long_offsets = head.word()? != 0;
        let glyphs = Bytes::from(tables.get(b"maxp"), 4).word()?;
        let mut hhea = Bytes::from(tables.get(b"hhea"), 4);
        let (mut ascent, mut descent, mut gap) = (hhea.signed()?, hhea.signed()?, hhea.signed()?);
        hhea.at = 34;
        let measured = hhea.word().filter(|m| (1..=glyphs).contains(m))?;
        let stride = if tables.has_bare_metrics { 2 } else { 4 };
        let hmtx = tables.get(b"hmtx");
        let advances = (0..usize::from(measured)).map(|i| Bytes::from(hmtx, i * stride).word());
        let advances = advances.collect::<Option<Vec<_>>>()?;
        let mut os2 = Bytes::from(tables.get(b"OS/2"), 62);
        if os2.word().is_some_and(|s| s & USES_TYPOGRAPHIC != 0) {
            os2.at = 68;
            (ascent, descent, gap) = (os2.signed()?, os2.signed()?, os2.signed()?);
        }
        let map = character_map(tables.get(b"cmap"))?;
        let axes = axes(tables.get(b"fvar"), tables.get(b"avar")).unwrap_or_default();
        let half = f32::from(gap.max(0)) / 2.0;
        Some(Self {
            cff: Cff::parse(tables.get(b"CFF ")),
            map,
            glyphs,
            advances,
            has_long_offsets,
            units,
            ascent: (f32::from(ascent) + half) / units,
            descent: (half - f32::from(descent)) / units,
            axes,
            ligatures: OnceCell::new(),
            tables,
        })
    }

    pub fn place(&self, wanted: &[([u8; 4], f32)]) -> Vec<f32> {
        let find = |axis: &Axis| {
            let value = wanted.iter().find(|(tag, _)| *tag == axis.tag);
            axis.place(value.map_or(axis.usual(), |v| v.1))
        };
        let place: Vec<f32> = self.axes.iter().map(find).collect();
        match place.iter().all(|p| *p == 0.0) {
            true => Vec::new(),
            false => place,
        }
    }

    pub fn ligature(&self, glyphs: &[u16]) -> Option<u16> {
        let ligatures = self
            .ligatures
            .get_or_init(|| Ligatures::parse(self.tables.get(b"GSUB")));
        ligatures.join(glyphs).filter(|g| *g < self.glyphs)
    }

    pub fn index(&self, c: char) -> Option<u16> {
        let code = u32::from(c);
        let found = match self.map {
            Map::Groups(at) => self.in_groups(at, code),
            Map::Segments(at) => self.in_segments(at, u16::try_from(code).ok()?),
        };
        found.filter(|g| *g != 0 && *g < self.glyphs)
    }

    fn in_groups(&self, at: usize, code: u32) -> Option<u16> {
        let cmap = self.tables.get(b"cmap");
        let count = Bytes::from(cmap, at + 12).long()? as usize;
        let (mut low, mut high) = (0, count);
        while low < high {
            let middle = (low + high) / 2;
            let mut r = Bytes::from(cmap, at + 16 + 12 * middle);
            let (start, end, glyph) = (r.long()?, r.long()?, r.long()?);
            if code < start {
                high = middle;
            } else if code > end {
                low = middle + 1;
            } else {
                return u16::try_from(glyph.checked_add(code - start)?).ok();
            }
        }
        None
    }

    fn in_segments(&self, at: usize, code: u16) -> Option<u16> {
        let cmap = self.tables.get(b"cmap");
        let word = |at: usize| Bytes::from(cmap, at).word();
        let count = usize::from(word(at + 6)? / 2);
        let (ends, starts) = (at + 14, at + 16 + 2 * count);
        let (shifts, ranges) = (starts + 2 * count, starts + 4 * count);
        let (mut low, mut high) = (0, count);
        while low < high {
            let middle = (low + high) / 2;
            match word(ends + 2 * middle)? < code {
                true => low = middle + 1,
                false => high = middle,
            }
        }
        let start = word(starts + 2 * low).filter(|s| low < count && *s <= code)?;
        let shift = word(shifts + 2 * low)?;
        let range = ranges + 2 * low;
        match word(range)? {
            0 => Some(code.wrapping_add(shift)),
            offset => {
                let glyph = word(range + usize::from(offset) + 2 * usize::from(code - start))?;
                (glyph != 0).then(|| glyph.wrapping_add(shift))
            }
        }
    }

    fn shape(&self, glyph: u16) -> Option<Shape> {
        if let Some(shapes) = &self.tables.shapes {
            return shapes.get(usize::from(glyph)).cloned();
        }
        let (loca, index) = (self.tables.get(b"loca"), usize::from(glyph));
        let (start, end) = match self.has_long_offsets {
            true => {
                let mut r = Bytes::from(loca, 4 * index);
                (r.long()? as usize, r.long()? as usize)
            }
            false => {
                let mut r = Bytes::from(loca, 2 * index);
                (usize::from(r.word()?) * 2, usize::from(r.word()?) * 2)
            }
        };
        match start == end {
            true => Some(Shape::Empty),
            false => Shape::parse(self.tables.get(b"glyf").get(start..end)?),
        }
    }

    fn varied(&self, glyph: u16, place: &[f32]) -> Option<(Shape, f32)> {
        let mut shape = self.shape(glyph)?;
        if place.is_empty() {
            return Some((shape, 0.0));
        }
        let (places, ends): (Vec<(f32, f32)>, &[u16]) = match &shape {
            Shape::Empty => (Vec::new(), &[]),
            Shape::Simple { points, ends } => (points.iter().map(|p| (p.x, p.y)).collect(), ends),
            Shape::Composite(parts) => (parts.iter().map(|c| c.at).collect(), &[]),
        };
        let Some(shifts) = Shifts::find(self.tables.get(b"gvar"), glyph, place, &places, ends) else {
            return Some((shape, 0.0));
        };
        match &mut shape {
            Shape::Empty => {}
            Shape::Simple { points, .. } => {
                for (point, (x, y)) in points.iter_mut().zip(&shifts.all) {
                    (point.x, point.y) = (point.x + x, point.y + y);
                }
            }
            Shape::Composite(parts) => {
                for (part, (x, y)) in parts.iter_mut().zip(&shifts.all) {
                    part.at = (part.at.0 + x, part.at.1 + y);
                }
            }
        }
        let edges = &shifts.all[places.len()..];
        Some((shape, edges[1].0 - edges[0].0))
    }

    pub fn advance(&self, glyph: u16, place: &[f32]) -> f32 {
        let own = self.advances[usize::from(glyph).min(self.advances.len() - 1)];
        let shift = match place.is_empty() {
            true => 0.0,
            false => self.varied(glyph, place).map_or(0.0, |v| v.1),
        };
        (f32::from(own) + shift).max(0.0) / self.units
    }

    fn draw(&self, glyph: u16, place: &[f32], placed: &Placed, depth: usize, out: &mut Vec<Stroke>) {
        if depth == 0 || out.len() > MAX_STROKES {
            return;
        }
        match self.varied(glyph, place) {
            Some((Shape::Simple { points, ends }, _)) => placed.draw(&points, &ends, out),
            Some((Shape::Composite(parts), _)) => {
                for part in &parts {
                    self.draw(part.glyph, place, &placed.inside(part), depth - 1, out);
                }
            }
            _ => {}
        }
    }

    pub fn glyph(&self, glyph: u16, place: &[f32]) -> Glyph {
        let mut strokes = Vec::new();
        let scale = 1.0 / self.units;
        let placed = Placed {
            matrix: [scale, 0.0, 0.0, scale, 0.0, 0.0],
        };
        match &self.cff {
            Some(cff) => strokes = cff.outline(self.tables.get(b"CFF "), glyph, scale),
            None => self.draw(glyph, place, &placed, MAX_DEPTH, &mut strokes),
        }
        Glyph {
            advance: self.advance(glyph, place),
            strokes,
        }
    }
}
