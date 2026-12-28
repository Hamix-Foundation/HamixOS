mod bytes;
mod cff;
mod container;
mod ligature;
mod sfnt;
mod shape;
mod synthesis;
#[cfg(test)]
mod tests;
mod variation;

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::atomic::{AtomicU32, Ordering};

use hxdraw::ImageMut;
use hxweb_scene::{FontStyle, Sketch, Sketches, TextRun, Typefaces};
use hxweb_wire::Drawn;

use crate::atom::{Atom, QuickMap};
use crate::css::{FaceRule, Style};
use sfnt::Font;
use synthesis::Synthesis;

const MAX_FACES: usize = 400;
const ASCII: usize = 128;
const UNKNOWN: f32 = -1.0;
const ABSENT: f32 = -2.0;
const SYSTEM: [&str; 12] = [
    "sans-serif",
    "serif",
    "monospace",
    "system-ui",
    "ui-sans-serif",
    "ui-monospace",
    "ui-serif",
    "arial",
    "helvetica",
    "noto sans",
    "courier new",
    "cursive",
];

static LAST_FACE: AtomicU32 = AtomicU32::new(0);

enum Source {
    Idle,
    Loading,
    Ready(Rc<Font>),
    Broken,
}

struct Part {
    rule: usize,
    place: Option<Vec<f32>>,
}

struct Face {
    parts: Vec<Part>,
    wanted: [([u8; 4], f32); 2],
    synthesis: Synthesis,
    ascii: [f32; ASCII],
    others: QuickMap<char, f32>,
    joined: Vec<Glyph>,
    words: QuickMap<Box<str>, char>,
}

type Glyph = (Rc<Font>, u16, Vec<f32>);

const FIRST_JOINED: u32 = 0x10_0000;
const MOST_JOINED: usize = 4096;
const SHORTEST_JOINED_WORD: usize = 3;
const LONGEST_JOINED_WORD: usize = 64;

pub fn is_joined(c: char) -> bool {
    u32::from(c) >= FIRST_JOINED
}

fn may_be_joined(word: &str) -> bool {
    (SHORTEST_JOINED_WORD..=LONGEST_JOINED_WORD).contains(&word.len())
        && word.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

#[derive(PartialEq, Eq, Hash)]
struct FaceKey {
    family: Atom,
    weight: u32,
    stretch: u32,
    italic: bool,
}

#[derive(Default)]
struct Web {
    rules: Vec<FaceRule>,
    sources: QuickMap<Rc<str>, Source>,
    keys: QuickMap<FaceKey, u32>,
    faces: QuickMap<u32, Face>,
    asked: Vec<Rc<str>>,
    sketches: Sketches,
    fresh: Vec<(u32, char)>,
}

pub struct Fonts {
    base: &'static Typefaces<'static>,
    generation: Cell<u32>,
    web: RefCell<Web>,
}

fn distance((low, high): (f32, f32), wanted: f32) -> f32 {
    match (wanted < low, wanted > high) {
        (true, _) => (low - wanted) * if wanted <= 500.0 { 1.5 } else { 1.0 },
        (_, true) => (wanted - high) * if wanted <= 500.0 { 1.0 } else { 1.5 },
        _ => 0.0,
    }
}

impl Web {
    fn face(&mut self, family: Atom, style: &Style) -> Option<u32> {
        let key = FaceKey {
            family,
            weight: u32::from(style.font_weight),
            stretch: style.stretch.to_bits(),
            italic: style.italic,
        };
        if let Some(known) = self.keys.get(&key) {
            return (*known != 0).then_some(*known);
        }
        if self.faces.len() >= MAX_FACES {
            return None;
        }
        let weight = f32::from(style.font_weight);
        let score = |rule: &FaceRule| {
            let slant = if rule.italic == style.italic { 0.0 } else { 1e6 };
            slant + distance(rule.stretch, style.stretch) * 1e3 + distance(rule.weight, weight)
        };
        let own = self.rules.iter().enumerate().filter(|(_, r)| r.family == family);
        let best = own.clone().map(|(_, r)| score(r)).fold(f32::MAX, f32::min);
        let chosen: Vec<(usize, &FaceRule)> = own.filter(|(_, r)| score(r) <= best).collect();
        let Some((_, first)) = chosen.first() else {
            self.keys.insert(key, 0);
            return None;
        };
        let within = |value: f32, (low, high): (f32, f32)| value.max(low).min(high);
        let wanted = [
            (*b"wght", within(weight, first.weight)),
            (*b"wdth", within(style.stretch, first.stretch)),
        ];
        let parts = chosen.iter().rev().map(|(rule, _)| Part {
            rule: *rule,
            place: None,
        });
        let face = Face {
            parts: parts.collect(),
            wanted,
            synthesis: Synthesis::new(style, first.weight.1, first.italic),
            ascii: [UNKNOWN; ASCII],
            others: QuickMap::default(),
            joined: Vec::new(),
            words: QuickMap::default(),
        };
        let id = LAST_FACE.fetch_add(1, Ordering::Relaxed) + 1;
        self.faces.insert(id, face);
        self.keys.insert(key, id);
        Some(id)
    }

    fn source(&mut self, rule: usize) -> Option<Rc<Font>> {
        for url in &self.rules[rule].sources {
            let source = self.sources.entry(url.clone()).or_insert(Source::Idle);
            match source {
                Source::Ready(font) => return Some(font.clone()),
                Source::Loading => return None,
                Source::Broken => {}
                Source::Idle => {
                    *source = Source::Loading;
                    self.asked.push(url.clone());
                    return None;
                }
            }
        }
        None
    }

    fn join(&mut self, face: u32, word: &str) -> Option<char> {
        if let Some(known) = self.faces.get(&face)?.words.get(word) {
            return Some(*known);
        }
        let mut letters = word.chars();
        let (font, first, place) = self.find(face, letters.next()?)?;
        let glyphs = std::iter::once(Some(first)).chain(letters.map(|c| font.index(c)));
        let glyph = font.ligature(&glyphs.collect::<Option<Vec<_>>>()?)?;
        let face = self.faces.get_mut(&face)?;
        if face.joined.len() >= MOST_JOINED {
            return None;
        }
        let joined = char::from_u32(FIRST_JOINED + face.joined.len() as u32)?;
        face.joined.push((font, glyph, place));
        face.words.insert(word.into(), joined);
        Some(joined)
    }

    fn find(&mut self, face: u32, c: char) -> Option<Glyph> {
        if is_joined(c) {
            let at = (u32::from(c) - FIRST_JOINED) as usize;
            return self.faces.get(&face)?.joined.get(at).cloned();
        }
        let count = self.faces.get(&face)?.parts.len();
        for i in 0..count {
            let rule = self.faces.get(&face)?.parts[i].rule;
            let ranges = &self.rules.get(rule)?.ranges;
            let code = u32::from(c);
            if !ranges.is_empty() && !ranges.iter().any(|(a, b)| (*a..=*b).contains(&code)) {
                continue;
            }
            let Some(font) = self.source(rule) else {
                continue;
            };
            if let Some(glyph) = font.index(c) {
                let face = self.faces.get_mut(&face)?;
                let wanted = face.wanted;
                let place = face.parts[i].place.get_or_insert_with(|| font.place(&wanted)).clone();
                return Some((font, glyph, place));
            }
        }
        None
    }

    fn advance(&mut self, face: u32, c: char) -> f32 {
        let known = self.faces.get(&face).map_or(ABSENT, |f| match f.ascii.get(c as usize) {
            Some(known) => *known,
            None => f.others.get(&c).copied().unwrap_or(UNKNOWN),
        });
        if known != UNKNOWN {
            return known;
        }
        let found = self.find(face, c);
        let synthesis = self.faces.get(&face).map_or_else(Synthesis::default, |f| f.synthesis);
        let advance = found.map_or(ABSENT, |(font, glyph, place)| {
            synthesis.advance(font.advance(glyph, &place))
        });
        if let Some(face) = self.faces.get_mut(&face) {
            match face.ascii.get_mut(c as usize) {
                Some(slot) => *slot = advance,
                None => {
                    face.others.insert(c, advance);
                }
            }
        }
        advance
    }

    fn metrics(&mut self, face: u32) -> Option<(f32, f32)> {
        (self.advance(face, 'x') >= 0.0).then(|| self.find(face, 'x').map(|(f, ..)| (f.ascent, f.descent)))?
    }

    fn sketch(&mut self, face: u32, text: &str) {
        for c in text.chars() {
            let is_known = self.sketches.get(&face).is_some_and(|s| s.glyphs.contains_key(&c));
            if is_known || self.advance(face, c) < 0.0 {
                continue;
            }
            if let Some((font, glyph, place)) = self.find(face, c) {
                let sketch = self
                    .sketches
                    .entry(face)
                    .or_insert_with(|| Sketch::new(font.ascent, font.descent));
                let synthesis = self.faces.get(&face).map_or_else(Synthesis::default, |f| f.synthesis);
                sketch.glyphs.insert(c, synthesis.glyph(font.glyph(glyph, &place)));
                self.fresh.push((face, c));
            }
        }
    }
}

impl Fonts {
    pub fn new(base: &'static Typefaces<'static>) -> Self {
        Self {
            base,
            generation: Cell::new(0),
            web: RefCell::default(),
        }
    }

    pub const fn base(&self) -> &'static Typefaces<'static> {
        self.base
    }

    pub fn set_rules(&self, rules: &[FaceRule]) {
        let mut web = self.web.borrow_mut();
        let is_same = web.rules.len() == rules.len()
            && web
                .rules
                .iter()
                .zip(rules)
                .all(|(a, b)| a.family == b.family && a.sources == b.sources && a.weight == b.weight);
        if !is_same {
            web.rules = rules.to_vec();
            web.keys.clear();
            web.faces.clear();
            self.generation.set(self.generation.get().wrapping_add(1));
        }
    }

    pub fn choose(&self, style: &Style) -> u32 {
        let mut web = self.web.borrow_mut();
        if web.rules.is_empty() {
            return 0;
        }
        for family in style.families.iter() {
            if let Some(face) = web.face(*family, style) {
                return face;
            }
            if SYSTEM.contains(&family.as_str()) {
                return 0;
            }
        }
        0
    }

    pub fn ligated(&self, face: u32, text: &str) -> Option<String> {
        if face == 0 || !text.split_ascii_whitespace().any(may_be_joined) {
            return None;
        }
        let mut web = self.web.borrow_mut();
        let mut out = String::with_capacity(text.len());
        let mut is_changed = false;
        for piece in text.split_inclusive(|c: char| c.is_ascii_whitespace()) {
            let word = piece.trim_end_matches(|c: char| c.is_ascii_whitespace());
            match Some(word).filter(|w| may_be_joined(w)).and_then(|w| web.join(face, w)) {
                Some(joined) => {
                    out.push(joined);
                    out.push_str(&piece[word.len()..]);
                    is_changed = true;
                }
                None => out.push_str(piece),
            }
        }
        is_changed.then_some(out)
    }

    pub fn take_asked(&self) -> Vec<Rc<str>> {
        std::mem::take(&mut self.web.borrow_mut().asked)
    }

    pub fn generation(&self) -> u32 {
        self.generation.get()
    }

    pub fn settle(&self, url: &str, bytes: Option<&[u8]>) {
        self.generation.set(self.generation.get().wrapping_add(1));
        let mut web = self.web.borrow_mut();
        let source = match bytes.and_then(Font::parse) {
            Some(font) => Source::Ready(Rc::new(font)),
            None => Source::Broken,
        };
        web.sources.insert(url.into(), source);
        for face in web.faces.values_mut() {
            face.ascii = [UNKNOWN; ASCII];
            face.others.clear();
        }
    }

    pub fn width(&self, style: FontStyle, size: f32, spacing: f32, text: &str) -> f32 {
        if style.face == 0 {
            return self.base.width(style, size, spacing, text);
        }
        let mut web = self.web.borrow_mut();
        let each = text.chars().map(|c| {
            let own = web.advance(style.face, c);
            spacing
                + if own >= 0.0 {
                    own * size
                } else {
                    self.base.advance(style, c, size)
                }
        });
        each.sum()
    }

    pub fn ascent(&self, style: FontStyle, size: f32) -> f32 {
        self.metrics(style, size).0
    }

    pub fn descent(&self, style: FontStyle, size: f32) -> f32 {
        self.metrics(style, size).1
    }

    pub fn metrics(&self, style: FontStyle, size: f32) -> (f32, f32) {
        let own = match style.face {
            0 => None,
            face => self.web.borrow_mut().metrics(face),
        };
        match own {
            Some((ascent, descent)) => (ascent * size, descent * size),
            None => {
                let face = self.base.face(style);
                (face.ascent(size), face.descent(size))
            }
        }
    }

    pub fn sketch(&self, style: FontStyle, text: &str) {
        if style.face != 0 {
            self.web.borrow_mut().sketch(style.face, text);
        }
    }

    pub fn draw(&self, target: &mut ImageMut, run: &TextRun) {
        self.sketch(run.style, &run.text);
        self.base.draw(target, &self.web.borrow().sketches, run, 0, 0, 255);
    }

    pub fn take_drawn(&self) -> Vec<Drawn> {
        let mut web = self.web.borrow_mut();
        let fresh = std::mem::take(&mut web.fresh);
        let mut out: Vec<Drawn> = Vec::new();
        for (face, c) in fresh {
            let Some((sketch, glyph)) = web.sketches.get(&face).and_then(|s| Some((s, s.glyphs.get(&c)?))) else {
                continue;
            };
            let at = out.iter().position(|d| d.face == face).unwrap_or_else(|| {
                out.push(Drawn {
                    face,
                    ascent: sketch.ascent,
                    descent: sketch.descent,
                    glyphs: Vec::new(),
                });
                out.len() - 1
            });
            out[at].glyphs.push((c, glyph.clone()));
        }
        out
    }
}
