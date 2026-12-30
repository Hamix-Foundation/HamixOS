use std::rc::Rc;

use hxweb_wire::Url;

use crate::atom::QuickMap;
use crate::css::Medium;
use crate::dom::{Document, NodeId};
use crate::html;
use crate::reels::Reels;
use crate::surfaces::Surfaces;
use crate::svg;

const DATA_LIMIT: usize = 4 << 20;

pub enum Artwork {
    Encoded(Vec<u8>),
    Vector(Box<Document>),
}

pub struct Loaded {
    pub artwork: Artwork,
    pub width: f32,
    pub height: f32,
    pub is_readable: bool,
}

pub enum Slot {
    Waiting,
    Failed,
    Ready(Loaded),
}

pub struct Resources {
    pub base: Url,
    pub reels: Reels,
    pub surfaces: Surfaces,
    images: QuickMap<Rc<str>, Slot>,
    cors_tried: std::collections::HashSet<Rc<str>>,
}

pub fn decode_data_url(url: &str) -> Option<(String, Vec<u8>)> {
    let (kind, body) = url.strip_prefix("data:")?.split_once(',')?;
    if body.len() > DATA_LIMIT {
        return None;
    }
    let bytes = percent_bytes(body);
    Some(match kind.strip_suffix(";base64") {
        Some(kind) => (kind.into(), decode_base64(&bytes)?),
        None => (kind.into(), bytes),
    })
}

fn percent_bytes(text: &str) -> Vec<u8> {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let digits = text.get(i + 1..i + 3).filter(|_| bytes[i] == b'%');
        match digits.and_then(|d| u8::from_str_radix(d, 16).ok()) {
            Some(byte) => {
                out.push(byte);
                i += 3;
            }
            None => {
                out.push(bytes[i]);
                i += 1;
            }
        }
    }
    out
}

pub fn decode_base64(bytes: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(bytes.len() / 4 * 3);
    let (mut buffer, mut bits) = (0u32, 0);
    for byte in bytes {
        let value = match byte {
            b'A'..=b'Z' => byte - b'A',
            b'a'..=b'z' => byte - b'a' + 26,
            b'0'..=b'9' => byte - b'0' + 52,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            b'=' | b' ' | b'\n' | b'\r' | b'\t' => continue,
            _ => return None,
        };
        buffer = buffer << 6 | u32::from(value);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((buffer >> bits) as u8);
            buffer &= (1 << bits) - 1;
        }
    }
    Some(out)
}

pub fn load(bytes: Vec<u8>, is_readable: bool) -> Slot {
    if let Ok((width, height)) = hxweb_image::size(&bytes) {
        return Slot::Ready(Loaded {
            artwork: Artwork::Encoded(bytes),
            width: width as f32,
            height: height as f32,
            is_readable,
        });
    }
    let start = String::from_utf8_lossy(&bytes[..bytes.len().min(4096)]);
    if !start.contains("<svg") {
        return Slot::Failed;
    }
    let document = html::parse(&String::from_utf8_lossy(&bytes), false);
    let Some(element) = document.find(crate::dom::ROOT, "svg").and_then(|r| document.element(r)) else {
        return Slot::Failed;
    };
    let (width, height) = svg::natural_size(element);
    Slot::Ready(Loaded {
        width: width.unwrap_or(300.0),
        height: height.unwrap_or(150.0),
        is_readable,
        artwork: Artwork::Vector(Box::new(document)),
    })
}

impl Resources {
    pub fn new(base: Url) -> Self {
        Self {
            base,
            reels: Reels::default(),
            surfaces: Surfaces::default(),
            images: QuickMap::default(),
            cors_tried: Default::default(),
        }
    }

    pub fn resolve(&self, url: &str) -> Rc<str> {
        let url = url.trim();
        if url.starts_with("data:") {
            return url.into();
        }
        self.base
            .join(url)
            .map_or_else(|| Rc::from(""), |u| u.to_string().into())
    }

    pub fn get(&self, url: &str) -> Option<&Loaded> {
        match self.images.get(url) {
            Some(Slot::Ready(loaded)) => Some(loaded),
            _ => None,
        }
    }

    pub fn size(&self, url: &str) -> Option<(f32, f32)> {
        self.get(url).map(|l| (l.width, l.height))
    }

    pub fn has_failed(&self, url: &str) -> bool {
        url.is_empty() || matches!(self.images.get(url), Some(Slot::Failed))
    }

    pub fn want(&mut self, url: &Rc<str>, needs_cors: bool) -> bool {
        if url.is_empty() {
            return false;
        }
        match self.images.get(url) {
            Some(Slot::Ready(loaded)) if needs_cors && !loaded.is_readable => {
                return self.cors_tried.insert(url.clone());
            }
            Some(_) => return false,
            None => {}
        }
        if url.starts_with("data:") {
            let slot = decode_data_url(url).map_or(Slot::Failed, |(_, bytes)| load(bytes, true));
            self.images.insert(url.clone(), slot);
            return false;
        }
        self.images.insert(url.clone(), Slot::Waiting);
        true
    }

    pub fn settle(&mut self, url: &str, slot: Slot) {
        self.images.insert(url.into(), slot);
    }
}

fn supported(kind: &str) -> bool {
    matches!(
        kind.trim().to_ascii_lowercase().as_str(),
        "" | "image/png" | "image/jpeg" | "image/jpg" | "image/gif" | "image/svg+xml" | "image/x-icon"
    )
}

fn from_srcset(set: &str, sizes: Option<&str>, medium: &Medium) -> Option<String> {
    let mut choices: Vec<(f32, String)> = Vec::new();
    let mut rest = set.trim_start();
    while !rest.is_empty() {
        let end = rest.find(|c: char| c.is_ascii_whitespace()).unwrap_or(rest.len());
        let url = rest[..end].trim_end_matches(',');
        let ends_here = rest[..end].ends_with(',');
        rest = rest[end..].trim_start();
        let mut density = 1.0;
        if !ends_here {
            let end = rest.find(',').unwrap_or(rest.len());
            let descriptor = rest[..end].trim();
            rest = rest[end..].trim_start_matches(',').trim_start();
            if let Some(x) = descriptor.strip_suffix('x') {
                density = x.parse().unwrap_or(1.0);
            } else if let Some(w) = descriptor.split(' ').next().and_then(|d| d.strip_suffix('w')) {
                let last = sizes.and_then(|s| s.rsplit([',', ' ']).next()).unwrap_or("100vw");
                let shown = match (last.strip_suffix("px"), last.strip_suffix("vw")) {
                    (Some(px), _) => px.parse().unwrap_or(medium.width),
                    (_, Some(vw)) => vw.parse::<f32>().map_or(medium.width, |v| v * medium.width / 100.0),
                    _ => medium.width,
                };
                density = w.parse::<f32>().unwrap_or(1.0) / shown.max(1.0);
            }
        }
        if !url.is_empty() {
            choices.push((density, url.into()));
        }
    }
    choices.sort_by(|a, b| a.0.total_cmp(&b.0));
    let enough = choices.iter().find(|c| c.0 >= 0.95).or(choices.last());
    enough.map(|c| c.1.clone())
}

pub fn chosen_source(document: &Document, node: NodeId, medium: &Medium) -> Option<String> {
    let parent = document.parent(node).filter(|p| document.is(*p, "picture"));
    for source in parent.iter().flat_map(|p| document.child_elements(*p)) {
        let Some(element) = document.element(source).filter(|e| e.tag == "source") else {
            continue;
        };
        let applies = element
            .get("media")
            .is_none_or(|m| crate::css::media_matches(m, medium));
        if !applies || !supported(element.get("type").unwrap_or("")) {
            continue;
        }
        if let Some(url) = element
            .get("srcset")
            .and_then(|s| from_srcset(s, element.get("sizes"), medium))
        {
            return Some(url);
        }
    }
    let element = document.element(node)?;
    let plain = element.get("src").filter(|s| !s.trim().is_empty());
    let set = element.get("srcset").filter(|s| s.contains('w') || plain.is_none());
    let from_set = set.and_then(|s| from_srcset(s, element.get("sizes"), medium));
    from_set.or(plain.map(String::from))
}
