use std::hash::{DefaultHasher, Hash, Hasher};
use std::num::NonZero;
use std::rc::Rc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;

use hxweb_image::Bitmap;

use crate::atom::{QuickMap, QuickSet};
use crate::css::{Rgba, Style, transform_matrix};
use crate::dom::{Document, NodeId, ROOT};
use crate::layout::Fonts;
use crate::page::next_number;
use crate::resources::{Artwork, Resources};
use crate::svg::is_drawable;
use crate::svg::{self, Looks};

const MAX_DECODERS: usize = 4;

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
        if !is_drawable(key.width, key.height) {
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

struct Encoded<'a> {
    id: u32,
    bytes: &'a [u8],
    size: (u32, u32),
    tint: Option<Rgba>,
}

impl Encoded<'_> {
    fn decode(&self) -> Option<(u32, Bitmap)> {
        let full = hxweb_image::decode(self.bytes).ok()?;
        let bitmap = match (full.width, full.height) == self.size {
            true => full,
            false => full.resized(self.size.0, self.size.1).ok()?,
        };
        Some((self.id, painted(bitmap, self.tint)))
    }
}

fn painted(bitmap: Bitmap, tint: Option<Rgba>) -> Bitmap {
    match tint {
        Some(tint) => tinted(bitmap, tint),
        None => bitmap,
    }
}

fn decode_together(jobs: &[Encoded]) -> Vec<(u32, Bitmap)> {
    let next = AtomicUsize::new(0);
    let work = || {
        let mut done = Vec::new();
        while let Some(job) = jobs.get(next.fetch_add(1, Ordering::Relaxed)) {
            done.extend(job.decode());
        }
        done
    };
    let cores = thread::available_parallelism().map_or(1, NonZero::get);
    let helpers = cores.min(MAX_DECODERS).min(jobs.len()).saturating_sub(1);
    thread::scope(|scope| {
        let started: Vec<_> = (0..helpers)
            .filter_map(|_| thread::Builder::new().spawn_scoped(scope, work).ok())
            .collect();
        let mut done = work();
        done.extend(started.into_iter().filter_map(|t| t.join().ok()).flatten());
        done
    })
}

pub fn render_all(
    keys: &[(u32, PictureKey)],
    document: &Document,
    resources: &Resources,
    looks: &Looks,
    fonts: &Fonts,
) -> Vec<(u32, Bitmap)> {
    let mut encoded = Vec::new();
    let mut bitmaps = Vec::new();
    for (id, key) in keys {
        let size = (key.width, key.height);
        let bitmap = match &key.source {
            PictureSource::Inline { node, .. } => {
                svg::render(document, *node, size, (&looks.styles, &looks.clones), fonts)
            }
            PictureSource::Url(url) => match resources.get(url).map(|resource| &resource.artwork) {
                Some(Artwork::Encoded(bytes)) => {
                    encoded.push(Encoded {
                        id: *id,
                        bytes,
                        size,
                        tint: key.tint,
                    });
                    continue;
                }
                Some(Artwork::Vector(vector)) => drawn(vector, size, fonts),
                None => None,
            },
        };
        bitmaps.extend(bitmap.map(|bitmap| (*id, painted(bitmap, key.tint))));
    }
    bitmaps.extend(decode_together(&encoded));
    bitmaps
}

#[cfg(test)]
mod tests {
    use super::*;

    const DOT: &[u8] = b"GIF89a\x01\0\x01\0\x80\0\0\xff\0\0\0\0\0,\0\0\0\0\x01\0\x01\0\0\x02\x02D\x01\0;";

    #[test]
    fn every_picture_decoded_on_the_side_comes_back() {
        let jobs: Vec<_> = (1..=9)
            .map(|id| Encoded {
                id,
                bytes: if id == 5 { &DOT[..4] } else { DOT },
                size: (id, 2),
                tint: None,
            })
            .collect();
        let mut done: Vec<_> = decode_together(&jobs)
            .into_iter()
            .map(|(id, bitmap)| (id, bitmap.width))
            .collect();
        done.sort_unstable();
        let expected: Vec<_> = (1..=9).filter(|id| *id != 5).map(|id| (id, id)).collect();
        assert_eq!(done, expected);
    }
}
