use std::cell::{OnceCell, RefCell};
use std::collections::{BTreeMap, HashMap};
use std::hash::{Hash, Hasher};
use std::rc::Rc;
use std::sync::atomic::{AtomicU32, Ordering};

use hximage::Bitmap;
use hxweb_wire::{Destination, Reply, Request, Response, Url};
use nook_scene::Scene;

use crate::atom::Atom;
use crate::controls::{self, ControlKind};
use crate::css::{
    Cascade, ContentPart, ElementState, Image, Medium, Scopes, Sheet, Size, StyleStore, Stylesheet, css_text,
    media_matches, parse_stylesheet,
};
use crate::dom::{Document, Element, NodeId, ROOT};
use crate::html;
use crate::layout::{
    Bounds, Fonts, Frame, FrameId, Kind, Layouter, Marker, PartKind, Replaced, Source, Styles, build, font_style,
};
use crate::paint::{Canvas, Focus, Painted};
use crate::pictures::{self, Pictures};
use crate::resources::{self, Resources, Slot};
use crate::script::{Machine, Web};

const DEFAULT_SHEET: &str = include_str!("data/default.css");
const MAX_IMPORTS: usize = 64;
const MAX_PARSED: usize = 1000;
const MAX_IMAGES: usize = 3000;

pub struct Style {
    pub node: NodeId,
    pub root: NodeId,
    pub media: String,
    pub base: Url,
    pub source: Url,
    pub text: String,
    pub sheet: Option<Rc<Stylesheet>>,
    pub imports: Vec<Style>,
}

enum Wanted {
    Sheet(NodeId, Vec<usize>),
    Image(Rc<str>),
    Script(NodeId),
    Data,
}

struct SheetList {
    is_whole: bool,
    sheets: Vec<Rc<Stylesheet>>,
}

impl SheetList {
    fn addresses(&self) -> impl Iterator<Item = usize> + '_ {
        self.sheets.iter().map(|s| Rc::as_ptr(s).addr())
    }
}

impl PartialEq for SheetList {
    fn eq(&self, other: &Self) -> bool {
        self.is_whole == other.is_whole && self.addresses().eq(other.addresses())
    }
}

impl Eq for SheetList {}

impl Hash for SheetList {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.is_whole.hash(state);
        self.addresses().for_each(|a| a.hash(state));
    }
}

pub type Storage = Rc<RefCell<HashMap<String, BTreeMap<String, String>>>>;

pub struct Page {
    pub url: Url,
    pub document: Document,
    pub resources: Resources,
    pub state: ElementState,
    pub focus: Option<Focus>,
    pub medium: Medium,
    pub painted: Painted,
    pub frames: Vec<Frame>,
    pub styles: Styles,
    pub done: u32,
    pub total: u32,
    fonts: &'static Fonts,
    sheets: Vec<Style>,
    default: Rc<Stylesheet>,
    cascade: Option<Rc<Scopes>>,
    built: HashMap<SheetList, Rc<Cascade>>,
    adopted: HashMap<NodeId, Vec<u32>>,
    constructed: Vec<Rc<Stylesheet>>,
    parsed: HashMap<String, Rc<Stylesheet>>,
    pictures: Pictures,
    wanted: HashMap<u32, Wanted>,
    queue: Vec<Request>,
    sheet_version: u64,
    store: StyleStore,
    laid_version: u64,
    is_measured: bool,
    places: OnceCell<HashMap<NodeId, Bounds>>,
    pub storage: Storage,
    pub web: Option<Box<Web>>,
    pub machine: Option<Box<Machine>>,
}

static LAST_REQUEST: AtomicU32 = AtomicU32::new(0);

pub fn next_request() -> u32 {
    LAST_REQUEST.fetch_add(1, Ordering::Relaxed) + 1
}

pub struct Frameful {
    pub scene: Scene,
    pub bitmaps: Vec<(u32, Bitmap)>,
    pub forget: Vec<u32>,
}

fn base_of(document: &Document, url: &Url) -> Url {
    let base = document.find(ROOT, "base").and_then(|b| document.attribute(b, "href"));
    base.and_then(|b| url.join(b)).unwrap_or_else(|| url.clone())
}

impl Page {
    pub fn new(url: Url, html: &str, medium: Medium, fonts: &'static Fonts, scripting: bool) -> Self {
        let document = html::parse(html, scripting);
        let base = base_of(&document, &url);
        let mut page = Self {
            url,
            document,
            resources: Resources::new(base),
            state: ElementState::default(),
            focus: None,
            medium,
            painted: Painted::default(),
            frames: Vec::new(),
            styles: Styles::default(),
            done: 0,
            total: 0,
            fonts,
            sheets: Vec::new(),
            default: Rc::new(parse_stylesheet(DEFAULT_SHEET, &|_| None)),
            cascade: None,
            built: HashMap::new(),
            adopted: HashMap::new(),
            constructed: Vec::new(),
            parsed: HashMap::new(),
            pictures: Pictures::default(),
            wanted: HashMap::new(),
            queue: Vec::new(),
            sheet_version: u64::MAX,
            store: StyleStore::default(),
            laid_version: u64::MAX,
            is_measured: false,
            places: OnceCell::new(),
            storage: Storage::default(),
            web: None,
            machine: None,
        };
        page.refresh_sheets();
        page
    }

    pub fn from_response(
        response: &Response,
        medium: Medium,
        fonts: &'static Fonts,
        storage: Option<Storage>,
    ) -> Option<Self> {
        let url = Url::parse(&response.url)?;
        let kind = response.header("content-type").unwrap_or("text/html");
        let text = html::decode(&response.body, Some(kind));
        let essence = kind.split(';').next().unwrap_or("").trim().to_ascii_lowercase();
        let is_markup = essence.contains("html") || essence.contains("xml") || essence.is_empty();
        if essence.starts_with("image/") {
            let markup = format!("<body style=\"margin:0;text-align:center;background:#222\"><img src=\"{url}\">");
            return Some(Self::new(url, &markup, medium, fonts, false));
        }
        if is_markup {
            let mut page = Self::new(url, &text, medium, fonts, storage.is_some());
            if let Some(storage) = storage {
                page.storage = storage;
                page.begin_scripts(response);
            }
            return Some(page);
        }
        let mut page = Self::new(
            url,
            "<body><pre style=\"white-space:pre-wrap\"></pre>",
            medium,
            fonts,
            false,
        );
        let pre = page.document.find(ROOT, "pre")?;
        page.document.append_text(pre, &text);
        Some(page)
    }

    fn ask(&mut self, destination: Destination, url: &str, wanted: Wanted) {
        let id = next_request();
        self.total += 1;
        self.wanted.insert(id, wanted);
        self.queue
            .push(Request::get(id, destination, url.into(), Some(self.url.to_string())));
    }

    pub fn ask_script(&mut self, url: &str, node: NodeId) {
        self.ask(Destination::Script, url, Wanted::Script(node));
    }

    pub fn ask_data(&mut self, url: &str, method: String, headers: Vec<(String, String)>, body: Vec<u8>) -> u32 {
        let id = next_request();
        let mut request = Request::get(id, Destination::Data, url.into(), Some(self.url.to_string()));
        request.method = method;
        request.headers = headers;
        request.body = body;
        self.wanted.insert(id, Wanted::Data);
        self.queue.push(request);
        id
    }

    pub fn ask_module(&mut self, url: &str) -> u32 {
        let id = next_request();
        self.wanted.insert(id, Wanted::Data);
        self.queue.push(Request::get(
            id,
            Destination::Script,
            url.into(),
            Some(self.url.to_string()),
        ));
        id
    }

    pub fn take_requests(&mut self) -> Vec<Request> {
        std::mem::take(&mut self.queue)
    }

    pub fn is_waiting_for_styles(&self) -> bool {
        self.wanted.values().any(|w| matches!(w, Wanted::Sheet(..)))
    }

    pub fn is_loading(&self) -> bool {
        self.wanted.values().any(|w| !matches!(w, Wanted::Data))
    }

    pub fn is_content(&self, id: u32) -> bool {
        self.wanted.get(&id).is_some_and(|w| !matches!(w, Wanted::Data))
    }

    pub fn owns(&self, id: u32) -> bool {
        self.wanted.contains_key(&id)
    }

    pub fn invalidate_styles(&mut self) {
        self.cascade = None;
    }

    pub fn refresh_sheets(&mut self) {
        if self.sheet_version == self.document.version {
            return;
        }
        self.sheet_version = self.document.version;
        let mut found: Vec<(NodeId, NodeId, String, Option<String>, String)> = Vec::new();
        let mut hints = Vec::new();
        let mut places: Vec<(NodeId, NodeId)> = self.document.descendants(ROOT).map(|n| (ROOT, n)).collect();
        for root in self.document.shadow_roots() {
            places.extend(self.document.descendants(root).map(|n| (root, n)));
        }
        for (root, node) in places {
            let Some(element) = self.document.element(node).filter(|e| !e.foreign) else {
                continue;
            };
            let media = element.get("media").unwrap_or("").to_string();
            match element.tag.as_str() {
                "style" => found.push((root, node, media, None, self.document.text_content(node))),
                "link" => {
                    let rel = element.get("rel").unwrap_or("").to_ascii_lowercase();
                    let is_sheet = rel.split_ascii_whitespace().any(|r| r == "stylesheet");
                    let is_hint = |r| matches!(r, "preload" | "modulepreload" | "prefetch");
                    if let Some(href) = element
                        .get("href")
                        .filter(|_| rel.split_ascii_whitespace().any(is_hint))
                    {
                        hints.push((node, href.to_string()));
                    }
                    let alternate = rel.split_ascii_whitespace().any(|r| r == "alternate");
                    if let Some(href) = element
                        .get("href")
                        .filter(|_| is_sheet && !alternate && !element.has("disabled"))
                    {
                        found.push((root, node, media, Some(href.into()), String::new()));
                    }
                }
                _ => {}
            }
        }
        for (node, href) in hints {
            self.hint_seen(node, &href);
        }
        let mut old = std::mem::take(&mut self.sheets);
        let mut changed = old.len() != found.len();
        for (root, node, media, href, text) in found {
            let base = match &href {
                Some(href) => match self.resources.base.join(href) {
                    Some(url) => url,
                    None => continue,
                },
                None => self.resources.base.clone(),
            };
            let is_same = |s: &Style| s.node == node && s.source == base && s.media == media && s.text == text;
            if let Some(known) = old.iter().position(is_same) {
                changed |= known != 0;
                self.sheets.push(old.remove(known));
                continue;
            }
            changed = true;
            self.sheets.push(Style {
                node,
                root,
                media,
                base: base.clone(),
                source: base.clone(),
                text: text.clone(),
                sheet: None,
                imports: Vec::new(),
            });
            match href {
                Some(_) => self.ask(Destination::Style, &base.to_string(), Wanted::Sheet(node, Vec::new())),
                None => self.fill_sheet(node, &[], &text),
            }
        }
        if changed {
            self.cascade = None;
        }
    }

    fn sheet_at(&mut self, node: NodeId, path: &[usize]) -> Option<&mut Style> {
        let mut at = self.sheets.iter_mut().find(|s| s.node == node)?;
        for index in path {
            at = at.imports.get_mut(*index)?;
        }
        Some(at)
    }

    fn fill_sheet(&mut self, node: NodeId, path: &[usize], text: &str) {
        let medium = self.medium;
        let Some(style) = self.sheet_at(node, path) else {
            return;
        };
        let base = style.base.clone();
        let absolute = |url: &str| match url.starts_with("data:") || url.starts_with('#') {
            true => None,
            false => base.join(url).map(|u| u.to_string()),
        };
        let is_shared = style.root != ROOT && path.is_empty();
        let known = self.parsed.get(text).filter(|_| is_shared).cloned();
        let parsed = known.unwrap_or_else(|| Rc::new(parse_stylesheet(text, &absolute)));
        if is_shared && self.parsed.len() < MAX_PARSED {
            self.parsed.insert(text.into(), parsed.clone());
        }
        let Some(style) = self.sheet_at(node, path) else {
            return;
        };
        style.sheet = Some(parsed.clone());
        self.cascade = None;
        if path.len() > 4 {
            return;
        }
        for import in parsed.imports.iter().take(MAX_IMPORTS).filter(|i| i.applies(&medium)) {
            let Some(url) = base.join(&import.url) else {
                continue;
            };
            let Some(style) = self.sheet_at(node, path) else {
                return;
            };
            style.imports.push(Style {
                node,
                root: style.root,
                media: String::new(),
                base: url.clone(),
                source: url.clone(),
                text: String::new(),
                sheet: None,
                imports: Vec::new(),
            });
            let mut inner = path.to_vec();
            inner.push(style.imports.len() - 1);
            self.ask(Destination::Style, &url.to_string(), Wanted::Sheet(node, inner));
        }
    }

    pub fn accept(&mut self, reply: Reply) -> bool {
        let Some(wanted) = self.wanted.remove(&reply.id) else {
            return false;
        };
        self.is_measured = false;
        if matches!(wanted, Wanted::Data) {
            self.call_arrived(reply.id, reply.outcome);
            return false;
        }
        self.done += 1;
        let response: Option<Response> = match reply.outcome {
            Ok(response) if (200..300).contains(&response.status) => Some(response),
            Ok(_) | Err(_) => None,
        };
        match (wanted, response) {
            (Wanted::Sheet(node, path), Some(response)) => {
                let is_style = response.header("content-type").is_none_or(|k| k.contains("css"));
                if let (Some(url), Some(style)) = (Url::parse(&response.url), self.sheet_at(node, &path)) {
                    style.base = url;
                }
                if is_style || self.document.quirks {
                    let text = html::decode(&response.body, response.header("content-type")).into_owned();
                    self.fill_sheet(node, &path, &text);
                }
                if path.is_empty() {
                    self.link_settled(node, is_style);
                }
            }
            (Wanted::Sheet(node, path), None) => {
                if path.is_empty() {
                    self.link_settled(node, false);
                }
            }
            (Wanted::Data, _) => {}
            (Wanted::Script(node), response) => {
                self.script_arrived(node, response);
                return false;
            }
            (Wanted::Image(url), response) => {
                self.resources
                    .settle(&url, response.map_or(Slot::Failed, |r| resources::load(r.body)));
                let is_resized = self.is_resized_by(&url);
                self.image_settled(&url);
                return is_resized;
            }
        }
        true
    }

    fn is_resized_by(&self, url: &Rc<str>) -> bool {
        let failed = self.resources.has_failed(url);
        self.frames.iter().any(|f| match &f.kind {
            Kind::Replaced(Replaced {
                source: Source::Image(source),
                ..
            }) => {
                let is_fixed = matches!((f.style.width, f.style.height), (Size::Fixed(_), Size::Fixed(_)));
                source == url && (failed || !is_fixed)
            }
            _ => false,
        })
    }

    pub fn stop(&mut self) {
        self.wanted.clear();
        self.queue.clear();
    }

    pub fn caret_at(&self, control: NodeId, x: f32, y: f32) -> usize {
        let Some(frame) = self.frames.iter().find(|f| f.node == Some(control) && !f.anonymous) else {
            return 0;
        };
        let value = controls::value(&self.document, control);
        let below = |l: &&crate::layout::Line| y < l.y + l.height;
        let Some(line) = frame.lines.iter().find(below).or(frame.lines.last()) else {
            return 0;
        };
        let Some((part, start, end)) = line.parts.iter().find_map(|p| match p.kind {
            PartKind::Run { start, end, .. } => Some((p, start as usize, end as usize)),
            _ => None,
        }) else {
            return 0;
        };
        let style = &self.frames[part.owner.0 as usize].style;
        let text = frame.text();
        let (mut at, mut count) = (part.x, 0);
        for c in text.get(start..end).unwrap_or("").chars() {
            let advance = self.fonts.width(
                font_style(style),
                style.font_size,
                style.letter_spacing,
                c.encode_utf8(&mut [0; 4]),
            );
            if at + advance / 2.0 > x {
                break;
            }
            at += advance;
            count += 1;
        }
        let before = text.get(..start).unwrap_or("").chars().count() + count;
        let mut left = before;
        let newline_free = value.chars().position(|c| {
            let is_here = left == 0 && c != '\n';
            left -= usize::from(c != '\n' && left > 0);
            is_here
        });
        newline_free.unwrap_or(value.chars().count())
    }

    pub fn resize(&mut self, medium: Medium) {
        if self.medium != medium {
            self.medium = medium;
            self.is_measured = false;
            self.cascade = None;
            self.built.clear();
        }
    }

    pub fn construct_sheet(&mut self, known: Option<u32>, text: &str) -> u32 {
        let base = self.resources.base.clone();
        let absolute = |url: &str| match url.starts_with("data:") || url.starts_with('#') {
            true => None,
            false => base.join(url).map(|u| u.to_string()),
        };
        let sheet = match self.parsed.get(text) {
            Some(sheet) => sheet.clone(),
            None => Rc::new(parse_stylesheet(text, &absolute)),
        };
        if self.parsed.len() < MAX_PARSED {
            self.parsed.insert(text.into(), sheet.clone());
        }
        self.is_measured = false;
        match known.filter(|k| (*k as usize) < self.constructed.len()) {
            Some(known) => {
                self.constructed[known as usize] = sheet;
                self.cascade = None;
                self.document.restyle();
                known
            }
            None => {
                self.constructed.push(sheet);
                self.constructed.len() as u32 - 1
            }
        }
    }

    pub fn adopt_sheets(&mut self, root: NodeId, sheets: Vec<u32>) {
        self.adopted.insert(root, sheets);
        self.cascade = None;
        self.document.restyle();
    }

    fn cascade(&mut self) -> Rc<Scopes> {
        if let Some(cascade) = &self.cascade {
            return cascade.clone();
        }
        fn add(sheets: &mut Vec<Rc<Stylesheet>>, style: &Style, medium: &Medium) {
            if !style.media.is_empty() && !media_matches(&style.media, medium) {
                return;
            }
            style.imports.iter().for_each(|i| add(sheets, i, medium));
            sheets.extend(style.sheet.clone());
        }
        let mut groups: BTreeMap<NodeId, Vec<Rc<Stylesheet>>> = BTreeMap::new();
        for style in &self.sheets {
            add(groups.entry(style.root).or_default(), style, &self.medium);
        }
        for (root, sheets) in &self.adopted {
            if self.document.is_connected(*root) {
                let sheets = sheets.iter().filter_map(|s| self.constructed.get(*s as usize).cloned());
                groups.entry(*root).or_default().extend(sheets);
            }
        }
        let mut old = std::mem::take(&mut self.built);
        let mut built = |is_whole, sheets| {
            let list = SheetList { is_whole, sheets };
            if let Some(known) = self.built.get(&list) {
                return known.clone();
            }
            let (list, cascade) = old.remove_entry(&list).unwrap_or_else(|| {
                let mut cascade = Cascade::new(self.medium);
                if is_whole {
                    cascade.add(&self.default, Sheet::Browser);
                }
                list.sheets.iter().for_each(|s| cascade.add(s, Sheet::Page));
                (list, Rc::new(cascade))
            });
            self.built.insert(list, cascade.clone());
            cascade
        };
        let document = built(true, groups.remove(&ROOT).unwrap_or_default());
        let browser = built(true, Vec::new());
        let shadows = groups
            .into_iter()
            .map(|(root, sheets)| (root, built(false, sheets)))
            .collect();
        let scopes = Rc::new(Scopes {
            document,
            browser,
            shadows,
        });
        self.cascade = Some(scopes.clone());
        scopes
    }

    pub fn hover_changes(&mut self, state: ElementState) -> bool {
        let before = std::mem::replace(&mut self.state, state);
        let reacts = before != state && self.cascade().reacts_to(&self.document, &before, &state);
        self.is_measured &= !reacts;
        reacts
    }

    fn want_images(&mut self) {
        let mut urls: Vec<Rc<str>> = Vec::new();
        for frame in &self.frames {
            let style = &frame.style;
            for image in style.background_image.iter() {
                if let Image::Url(url) = image {
                    urls.push(self.resources.resolve(url));
                }
            }
            urls.extend(style.mask_image.as_ref().map(|m| self.resources.resolve(m)));
            if let Kind::Replaced(replaced) = &frame.kind
                && let Source::Image(url) = &replaced.source
            {
                urls.push(url.clone());
            }
            if let Some(Marker::Image(url)) = &frame.marker {
                urls.push(url.clone());
            }
            if let Some(content) = &style.content {
                for part in content.iter() {
                    if let ContentPart::Image(url) = part {
                        urls.push(self.resources.resolve(url));
                    }
                }
            }
        }
        let mut count = self.total as usize;
        for url in urls {
            if count < MAX_IMAGES && self.resources.want(&url) {
                count += 1;
                self.ask(Destination::Image, &url.clone(), Wanted::Image(url));
            }
        }
    }

    #[cfg(test)]
    pub fn forget_styles(&mut self) {
        self.store = StyleStore::default();
        self.lay_out();
    }

    fn lay_out(&mut self) {
        let cascade = self.cascade();
        let viewport = (self.medium.width, self.medium.height);
        let changes = self.document.take_changes();
        self.store.prepare(&cascade, &self.document, &changes, self.state);
        let mut matcher = crate::css::Matcher::new(&cascade, &self.document, self.state, &mut self.store);
        let tree = build(&self.document, &mut matcher, &self.resources);
        let mut layouter = Layouter::new(tree.frames, self.fonts, &self.document, viewport);
        layouter.run(tree.root);
        self.frames = layouter.frames;
        self.styles = tree.styles;
        self.store.forget_hidden(&self.styles);
        self.places = OnceCell::new();
        self.laid_version = self.document.version;
    }

    pub fn is_stale(&self) -> bool {
        self.laid_version != self.document.version
    }

    pub fn measure(&mut self) {
        self.refresh_sheets();
        self.lay_out();
        self.is_measured = true;
    }

    pub fn update(&mut self) {
        let is_ready = std::mem::take(&mut self.is_measured) && !self.is_stale() && self.cascade.is_some();
        if !is_ready {
            self.refresh_sheets();
            self.lay_out();
        }
        self.want_images();
        let instant = self.frames.iter().any(|f| match &f.kind {
            Kind::Replaced(r) => match &r.source {
                Source::Image(url) => {
                    url.starts_with("data:") && r.width.is_none() && self.resources.size(url).is_some()
                }
                _ => false,
            },
            _ => false,
        });
        if instant {
            self.lay_out();
        }
        self.repaint();
    }

    pub fn repaint(&mut self) {
        let canvas = Canvas::new(
            &self.document,
            &self.frames,
            self.fonts,
            &self.resources,
            &mut self.pictures,
            self.focus,
            FrameId(0),
        );
        self.painted = canvas.run(self.medium.width, self.medium.height);
    }

    pub fn show(&mut self) -> Frameful {
        let mut bitmaps = Vec::new();
        for (id, key) in self.pictures.take_fresh() {
            if let Some(bitmap) = pictures::render(&key, &self.document, &self.resources, self.fonts) {
                bitmaps.push((id, bitmap));
            }
        }
        Frameful {
            scene: std::mem::take(&mut self.painted.scene),
            bitmaps,
            forget: self.pictures.take_unused(),
        }
    }

    pub fn bounds(&self, node: NodeId) -> Option<Bounds> {
        let places = self.places.get_or_init(|| {
            let mut places: HashMap<NodeId, Bounds> = HashMap::new();
            for frame in self.frames.iter().filter(|f| !f.anonymous) {
                let Some(node) = frame.node else {
                    continue;
                };
                let bounds = frame.bounds();
                places
                    .entry(node)
                    .and_modify(|b| *b = b.union(&bounds))
                    .or_insert(bounds);
            }
            places
        });
        places.get(&node).copied()
    }

    pub fn extent(&self) -> (f32, f32) {
        let (width, height) = (self.medium.width, self.medium.height);
        let root = self.document.root_element().and_then(|r| self.bounds(r));
        let body = self.document.body().and_then(|b| self.bounds(b));
        let bottom = root.into_iter().chain(body).map(|b| b.bottom()).fold(height, f32::max);
        (width, bottom)
    }

    pub fn variable(&self, node: NodeId, name: &str) -> String {
        let tokens = self
            .styles
            .get(&node)
            .and_then(|s| s.variables.get(&Atom::new(name)).cloned());
        tokens.map_or_else(String::new, |t| css_text(&t))
    }

    pub fn set_checked(&mut self, node: NodeId, checked: bool) {
        let is_radio = |e: &Element| controls::kind_of(e) == Some(ControlKind::Radio);
        if checked && self.document.element(node).is_some_and(is_radio) {
            let name = self.document.attribute(node, "name").map(String::from);
            let form = controls::form_of(&self.document, node);
            let is_peer = |n: &NodeId| {
                self.document
                    .element(*n)
                    .is_some_and(|e| is_radio(e) && e.get("name") == name.as_deref())
                    && controls::form_of(&self.document, *n) == form
            };
            let peers: Vec<NodeId> = self.document.descendants(ROOT).filter(is_peer).collect();
            for peer in peers {
                if let Some(element) = self.document.element_mut(peer) {
                    element.control.checked = Some(false);
                }
            }
        }
        if let Some(element) = self.document.element_mut(node) {
            element.control.checked = Some(checked);
        }
    }

    pub fn image_url(&self, node: NodeId) -> Option<Rc<str>> {
        let source = self.document.attribute(node, "src")?;
        Some(self.resources.resolve(source))
    }

    pub fn picture_of(&self, node: NodeId) -> Option<(f32, f32)> {
        let url = self.image_url(node)?;
        match self.resources.has_failed(&url) {
            true => Some((0.0, 0.0)),
            false => self.resources.size(&url),
        }
    }

    pub fn want_image(&mut self, url: &Rc<str>) {
        if (self.total as usize) < MAX_IMAGES && self.resources.want(url) {
            self.ask(Destination::Image, url, Wanted::Image(url.clone()));
        }
    }

    pub fn link_of(&self, node: NodeId) -> Option<(NodeId, Url)> {
        let anchor = self
            .document
            .flat_ancestors(node)
            .find(|n| matches!(self.document.tag(*n), "a" | "area") && self.document.attribute(*n, "href").is_some())?;
        let href = self.document.attribute(anchor, "href")?;
        Some((anchor, self.resources.base.join(href)?))
    }

    pub fn anchor(&self, fragment: &str) -> Option<f32> {
        if fragment.is_empty() || fragment.eq_ignore_ascii_case("top") {
            return Some(0.0);
        }
        let named = |f: &str| {
            self.document.by_id(f).or_else(|| {
                self.document
                    .descendants(ROOT)
                    .find(|n| self.document.is(*n, "a") && self.document.attribute(*n, "name") == Some(f))
            })
        };
        let node = named(fragment).or_else(|| named(&hxweb_wire::decode_percent(fragment)))?;
        self.document.ancestors(node).find_map(|n| self.bounds(n)).map(|b| b.y)
    }

    pub fn autofocus(&self) -> Option<NodeId> {
        let wants = |n: &NodeId| {
            self.document
                .element(*n)
                .is_some_and(|e| e.has("autofocus") && controls::is_editable(e))
        };
        self.document.descendants(ROOT).find(wants)
    }

    pub fn title(&self) -> String {
        self.document.title().unwrap_or_else(|| self.url.to_string())
    }

    pub fn is_control(&self, node: NodeId) -> Option<NodeId> {
        self.document.flat_ancestors(node).find(|n| {
            self.document
                .element(*n)
                .is_some_and(|e| controls::kind_of(e).is_some())
        })
    }
}
