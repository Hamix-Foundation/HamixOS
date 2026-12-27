use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use hximage::Bitmap;

use crate::css::Rgba;
use crate::dom::{Document, NodeId, ROOT};
use crate::layout::Fonts;
use crate::resources::{Artwork, Resources};
use crate::svg;

const MAX_EDGE: u32 = 4096;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum PictureSource {
    Url(Rc<str>),
    Inline {
        node: NodeId,
        digest: u64,
        color: Rgba,
        fill: Option<Rgba>,
    },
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
    known: HashMap<PictureKey, u32>,
    used: HashSet<u32>,
    fresh: Vec<(u32, PictureKey)>,
    last: u32,
}

impl Pictures {
    pub fn request(&mut self, key: PictureKey) -> Option<u32> {
        if key.width == 0 || key.height == 0 || key.width > MAX_EDGE || key.height > MAX_EDGE {
            return None;
        }
        let id = match self.known.get(&key) {
            Some(id) => *id,
            None => {
                self.last += 1;
                self.fresh.push((self.last, key.clone()));
                self.known.insert(key, self.last);
                self.last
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

pub fn render(key: &PictureKey, document: &Document, resources: &Resources, fonts: &Fonts) -> Option<Bitmap> {
    let size = (key.width, key.height);
    let bitmap = match &key.source {
        PictureSource::Inline { node, color, fill, .. } => svg::render(document, *node, size, *color, *fill, fonts),
        PictureSource::Url(url) => match &resources.get(url)?.artwork {
            Artwork::Encoded(bytes) => {
                let full = hximage::decode(bytes).ok()?;
                match (full.width, full.height) == size {
                    true => Some(full),
                    false => full.resized(key.width, key.height).ok(),
                }
            }
            Artwork::Vector(document) => {
                let root = document.find(ROOT, "svg")?;
                svg::render(document, root, size, Rgba::BLACK, None, fonts)
            }
        },
    }?;
    Some(match key.tint {
        Some(tint) => tinted(bitmap, tint),
        None => bitmap,
    })
}
