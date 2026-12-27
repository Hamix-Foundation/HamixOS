use std::hash::{DefaultHasher, Hash, Hasher};
use std::rc::Rc;

use hxweb_image::Bitmap;

use crate::atom::{QuickMap, QuickSet};
use crate::css::{Rgba, Style, transform_matrix};
use crate::dom::{Document, NodeId, ROOT};
use crate::layout::Fonts;
use crate::page::next_number;
use crate::resources::{Artwork, Resources};
use crate::svg::{self, Looks};

const MAX_EDGE: u32 = 4096;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum PictureSource {
    Url(Rc<str>),
    Inline { node: NodeId, digest: u64 },
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct PictureKey {
    pub source: PictureSource,
    pub width: u32,
    pub height: u32,
    pub tint: Option<Rgba>,
}

#[derive(Default)]
pub struct Pictures {
    known: QuickMap<PictureKey, u32>,
    used: QuickSet<u32>,
    fresh: Vec<(u32, PictureKey)>,
    stamps: QuickMap<NodeId, u64>,
}

fn note_style(style: &Style, hasher: &mut DefaultHasher) {
    let drawing = &style.drawing;
    (style.color, style.display, style.visibility).hash(hasher);
    [style.opacity, style.font_size, style.letter_spacing]
        .iter()
        .for_each(|v| v.to_bits().hash(hasher));
    (style.font_weight, style.face, style.italic).hash(hasher);
    for ink in [&drawing.fill, &drawing.stroke, &drawing.stop] {
        ink.hash(hasher);
    }
    let numbers = [
        drawing.width,
        drawing.fill_opacity,
        drawing.stroke_opacity,
        drawing.dash_offset,
        drawing.stop_opacity,
        drawing.anchor,
    ];
    let numbers = numbers.iter().chain(&drawing.dashes);
    numbers.for_each(|v| v.to_bits().hash(hasher));
    (drawing.cap, drawing.join, drawing.even_odd, drawing.keeps_width).hash(hasher);
    if !style.transform.is_still() {
        let matrix = transform_matrix(&style.transform, (100.0, 100.0));
        matrix.0.iter().for_each(|v| v.to_bits().hash(hasher));
    }
}

impl Pictures {
    pub fn forget_stamps(&mut self) {
        self.stamps.clear();
    }

    pub fn stamp(&mut self, document: &Document, looks: &Looks, root: NodeId) -> u64 {
        if let Some(known) = self.stamps.get(&root) {
            return *known;
        }
        let mut hasher = DefaultHasher::new();
        for node in std::iter::once(root).chain(document.descendants(root)) {
            if let Some(element) = document.element(node) {
                element.tag.hash(&mut hasher);
                for (name, value) in &element.attributes {
                    (name, value).hash(&mut hasher);
                }
                if let Some(style) = looks.styles.get(&node) {
                    note_style(style, &mut hasher);
                }
                let clone = looks.clones.get(&node).filter(|_| element.tag == "use");
                if let Some(clone) = clone {
                    let mut nodes: Vec<_> = clone.iter().collect();
                    nodes.sort_by_key(|(node, _)| **node);
                    nodes.iter().for_each(|(_, style)| note_style(style, &mut hasher));
                }
            } else if let Some(text) = document.text(node) {
                text.hash(&mut hasher);
            }
        }
        let stamp = hasher.finish();
        self.stamps.insert(root, stamp);
        stamp
    }

    pub fn request(&mut self, key: PictureKey) -> Option<u32> {
        if key.width == 0 || key.height == 0 || key.width > MAX_EDGE || key.height > MAX_EDGE {
            return None;
        }
        let id = match self.known.get(&key) {
            Some(id) => *id,
            None => {
                let id = next_number();
                self.fresh.push((id, key.clone()));
                self.known.insert(key, id);
                id
            }
        };
        self.used.insert(id);
        Some(id)
    }

    pub fn take_fresh(&mut self) -> Vec<(u32, PictureKey)> {
        std::mem::take(&mut self.fresh)
    }

    pub fn take_unused(&mut self) -> Vec<u32> {
        let used = std::mem::take(&mut self.used);
        let mut gone = Vec::new();
        self.known.retain(|_, id| {
            let keep = used.contains(id);
            if !keep {
                gone.push(*id);
            }
            keep
        });
        gone
    }
}

fn tinted(mut bitmap: Bitmap, tint: Rgba) -> Bitmap {
    let [r, g, b, a] = tint.parts();
    let color = hxdraw::Color::rgba(r, g, b, a);
    bitmap.pixels.iter_mut().for_each(|p| *p = color.fade(*p >> 24).0);
    bitmap
}

pub fn drawn(document: &Document, size: (u32, u32), fonts: &Fonts) -> Option<Bitmap> {
    let root = document.find(ROOT, "svg")?;
    let looks = svg::dressed(document, root, fonts);
    svg::render(document, root, size, (&looks.styles, &looks.clones), fonts)
}

pub fn render(
    key: &PictureKey,
    document: &Document,
    resources: &Resources,
    looks: &Looks,
    fonts: &Fonts,
) -> Option<Bitmap> {
    let size = (key.width, key.height);
    let bitmap = match &key.source {
        PictureSource::Inline { node, .. } => svg::render(document, *node, size, (&looks.styles, &looks.clones), fonts),
        PictureSource::Url(url) => match &resources.get(url)?.artwork {
            Artwork::Encoded(bytes) => {
                let full = hxweb_image::decode(bytes).ok()?;
                match (full.width, full.height) == size {
                    true => Some(full),
                    false => full.resized(key.width, key.height).ok(),
                }
            }
            Artwork::Vector(document) => drawn(document, size, fonts),
        },
    }?;
    Some(match key.tint {
        Some(tint) => tinted(bitmap, tint),
        None => bitmap,
    })
}
