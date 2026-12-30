use std::cell::{Cell, OnceCell, RefCell};
use std::collections::BTreeMap;
use std::hash::{Hash, Hasher};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

use hxweb_image::Bitmap;
use hxweb_scene::{Matrix, Scene, Typefaces};
use hxweb_wire::{
    Allowed, Credentials, Destination, Drawn, Failure, Hardware, OPAQUE_PAGE, PickedFile, Referrer, Reply, Request,
    Response, Url,
};

use crate::atom::{Atom, QuickMap, QuickSet};
use crate::controls::{self, ControlKind};
use crate::css::{
    Cascade, ContentPart, ElementState, Keyframe, Medium, Position, Scopes, Sheet, Size, StyleStore, Stylesheet,
    css_text, media_matches, parse_stylesheet,
};
use crate::dom::{Change, Document, Element, NodeId, ROOT};
use crate::family::{Family, Kin};
use crate::html;
use crate::layout::{
    Bounds, Fonts, Frame, FrameId, Kind, Layouter, Marker, PartKind, Past, Replaced, Source, build, font_style,
    inherit, repaint_only,
};
use crate::motion::{Fresh, Happening, Motions, Slot as Place, Spot, Timing};
use crate::paint::{Canvas, Focus, Painted, matrix_of};
use crate::pictures::{self, Pictures};
use crate::resources::{self, Artwork, Resources, Slot};
use crate::script::natives::Asked;
use crate::script::policy::{has_acceptable_type, is_script_type, is_style_type, matches_integrity};
use crate::script::{Machine, Web, policy::Policy};
use crate::selection::{Caret, Selection, text_of, word_around};
use crate::svg::Looks;
use crate::tab::Work;

type Room = ((f32, f32), u32);

const DEFAULT_SHEET: &str = include_str!("data/default.css");
const SCRIPTED_SHEET: &str = concat!(
    include_str!("data/default.css"),
    "noscript { display: none !important }"
);
const MAX_IMPORTS: usize = 64;
const MAX_PARSED: usize = 1000;
const MAX_IMAGES: usize = 3000;
const MAX_FONTS: u32 = 200;
const MAX_SPRITES: usize = 64;
const MAX_PASSES: usize = 4;
const MARGIN: f32 = 200.0;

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

pub enum Wanted {
    Sheet(NodeId, Vec<usize>),
    Image(Rc<str>, Option<Credentials>),
    Font(Rc<str>),
    Sprite(Rc<str>),
    Script(NodeId),
    Work(String),
    Film(u32),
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

#[derive(Clone)]
pub struct WorkerJob {
    pub window: u32,
    pub port: u32,
    pub url: Url,
    pub name: String,
}

pub struct BlobData {
    pub kind: String,
    pub bytes: Vec<u8>,
}

#[derive(Clone)]
pub struct Home {
    pub storage: Storage,
    pub window: u32,
    pub kin: Kin,
    pub is_opaque: bool,
    pub blobs: Blobs,
    pub partition: String,
    pub referrer: String,
    pub inherited: Option<Policy>,
    pub able: Rc<Cell<Option<Hardware>>>,
    pub paints: Rc<Cell<bool>>,
    pub is_hidden: Rc<Cell<bool>>,
    pub used: Rc<Cell<bool>>,
    pub urgent: Arc<AtomicBool>,
    pub allowed: Rc<Cell<Allowed>>,
}

impl Home {
    pub fn new() -> Self {
        let window = next_number();
        let mut family = Family::default();
        family.add(window, None, "");
        Self {
            storage: Storage::default(),
            window,
            kin: Rc::new(RefCell::new(family)),
            is_opaque: false,
            blobs: Blobs::default(),
            partition: String::new(),
            referrer: String::new(),
            inherited: None,
            able: Rc::default(),
            paints: Rc::default(),
            is_hidden: Rc::default(),
            used: Rc::default(),
            urgent: Arc::default(),
            allowed: Rc::default(),
        }
    }
}

pub type Blobs = Rc<RefCell<QuickMap<String, BlobData>>>;
pub type Storage = Rc<RefCell<QuickMap<String, BTreeMap<String, String>>>>;

#[derive(Default)]
pub struct Picked {
    pub serial: u32,
    pub files: Vec<PickedFile>,
}

pub struct Page {
    pub picked: QuickMap<NodeId, Picked>,
    pub url: Url,
    pub document: Document,
    pub resources: Resources,
    pub state: ElementState,
    pub focus: Option<Focus>,
    pub selection: Option<Selection>,
    pub allowed: Allowed,
    pub referrer: Option<Referrer>,
    pub medium: Medium,
    pub painted: Painted,
    pub frames: Vec<Frame>,
    pub done: u32,
    pub total: u32,
    pub fonts: Rc<Fonts>,
    motions: Motions,
    clock: Instant,
    sprites: QuickSet<Rc<str>>,
    pub looks: Looks,
    is_unpainted: bool,
    layouts: u32,
    painted_layouts: u32,
    sheets: Vec<Style>,
    default: Rc<Stylesheet>,
    cascade: Option<Rc<Scopes>>,
    laid_for: Option<Room>,
    restless: Vec<NodeId>,
    is_repainted: bool,
    #[cfg(test)]
    pub layouts_reused: u32,
    built: QuickMap<SheetList, Rc<Cascade>>,
    adopted: QuickMap<NodeId, Vec<u32>>,
    constructed: Vec<Rc<Stylesheet>>,
    parsed: QuickMap<String, Rc<Stylesheet>>,
    pictures: Pictures,
    wanted: QuickMap<u32, Wanted>,
    queue: Vec<Request>,
    sheet_version: u64,
    store: StyleStore,
    laid_version: u64,
    is_measured: bool,
    places: OnceCell<Vec<Option<Bounds>>>,
    pub home: Home,
    pub cookies: BTreeMap<String, String>,
    pub new_cookies: Vec<String>,
    pub embeds: QuickMap<NodeId, u32>,
    pub job: Option<WorkerJob>,
    pub imports: QuickMap<String, Option<String>>,
    pub missing: Option<Url>,
    pub early_mail: Vec<(u32, String)>,
    pub web: Option<Box<Web>>,
    pub machine: Option<Box<Machine>>,
}

static LAST_REQUEST: AtomicU32 = AtomicU32::new(0);

pub fn next_number() -> u32 {
    LAST_REQUEST.fetch_add(1, Ordering::Relaxed) + 1
}

pub struct Frameful {
    pub scene: Scene,
    pub bitmaps: Vec<(u32, Bitmap)>,
    pub forget: Vec<u32>,
    pub drawn: Vec<Drawn>,
}

fn referrer_meta(document: &Document) -> Option<Referrer> {
    let metas = document.descendants(ROOT).filter_map(|n| document.element(n));
    metas
        .filter(|e| e.tag == "meta" && e.get("name").is_some_and(|n| n.eq_ignore_ascii_case("referrer")))
        .filter_map(|e| e.get("content").and_then(Referrer::last_named))
        .last()
}

fn base_of(document: &Document, url: &Url) -> Url {
    let base = document.find(ROOT, "base").and_then(|b| document.attribute(b, "href"));
    base.and_then(|b| url.join(b)).unwrap_or_else(|| url.clone())
}

impl Page {
    pub fn new(url: Url, html: &str, medium: Medium, fonts: &'static Typefaces<'static>, scripting: bool) -> Self {
        let document = html::parse(html, scripting);
        let base = base_of(&document, &url);
        let mut page = Self {
            url,
            document,
            resources: Resources::new(base),
            state: ElementState::default(),
            focus: None,
            selection: None,
            allowed: Allowed::default(),
            referrer: None,
            medium,
            painted: Painted::default(),
            frames: Vec::new(),
            done: 0,
            total: 0,
            fonts: Rc::new(Fonts::new(fonts)),
            motions: Motions::default(),
            clock: Instant::now(),
            sprites: QuickSet::default(),
            looks: Looks::default(),
            is_unpainted: false,
            layouts: 0,
            painted_layouts: 0,
            sheets: Vec::new(),
            default: Rc::new(parse_stylesheet(
                if scripting { SCRIPTED_SHEET } else { DEFAULT_SHEET },
                &|_| None,
            )),
            cascade: None,
            laid_for: None,
            restless: Vec::new(),
            is_repainted: false,
            #[cfg(test)]
            layouts_reused: 0,
            picked: QuickMap::default(),
            built: QuickMap::default(),
            adopted: QuickMap::default(),
            constructed: Vec::new(),
            parsed: QuickMap::default(),
            pictures: Pictures::default(),
            wanted: QuickMap::default(),
            queue: Vec::new(),
            sheet_version: u64::MAX,
            store: StyleStore::default(),
            laid_version: u64::MAX,
            is_measured: false,
            places: OnceCell::new(),
            home: Home::new(),
            cookies: BTreeMap::new(),
            new_cookies: Vec::new(),
            embeds: QuickMap::default(),
            job: None,
            imports: QuickMap::default(),
            missing: None,
            early_mail: Vec::new(),
            web: None,
            machine: None,
        };
        page.refresh_sheets();
        page
    }

    pub fn from_response(
        response: &Response,
        medium: Medium,
        fonts: &'static Typefaces<'static>,
        home: Option<Home>,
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
            let mut page = Self::new(url, &text, medium, fonts, home.is_some());
            let told = response.header("referrer-policy").and_then(Referrer::last_named);
            page.referrer = referrer_meta(&page.document).or(told);
            if let Some(home) = home {
                page.home = home;
                page.know_cookies(response.cookies.as_deref());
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

    fn asker(&self) -> String {
        match self.home.is_opaque {
            true => OPAQUE_PAGE.into(),
            false => self.url.to_string(),
        }
    }

    fn ask(&mut self, destination: Destination, url: &str, wanted: Wanted) {
        let id = next_number();
        self.total += 1;
        self.wanted.insert(id, wanted);
        self.queue
            .push(Request::get(id, destination, url.into(), Some(self.url.to_string())));
    }

    pub fn expect(&mut self, id: u32, wanted: Wanted) {
        self.wanted.insert(id, wanted);
    }

    pub fn queue_request(&mut self, request: Request) {
        self.queue.push(request);
    }

    pub fn ask_script(&mut self, url: &str, node: NodeId) {
        self.ask(Destination::Script, url, Wanted::Script(node));
    }

    pub fn ask_data(&mut self, url: &str, asked: Asked) -> u32 {
        let id = next_number();
        let mut request = Request::get(id, Destination::Data, url.into(), Some(self.asker()));
        if self.home.is_opaque {
            request.referrer = Referrer::NoReferrer;
        }
        request.method = asked.method;
        request.headers = asked.headers;
        request.body = asked.body;
        request.fresh = asked.fresh;
        request.credentials = asked.credentials;
        self.wanted.insert(id, Wanted::Data);
        self.queue.push(request);
        id
    }

    pub fn ask_module(&mut self, url: &str) -> u32 {
        let id = next_number();
        self.wanted.insert(id, Wanted::Data);
        self.queue
            .push(Request::get(id, Destination::Script, url.into(), Some(self.asker())));
        id
    }

    pub fn take_requests(&mut self) -> Vec<Request> {
        if let Some(first) = self.queue.first_mut() {
            first.cookies = std::mem::take(&mut self.new_cookies);
        }
        let referrer = self.referrer.unwrap_or_default();
        self.queue.iter_mut().for_each(|r| r.referrer = referrer);
        std::mem::take(&mut self.queue)
    }

    pub fn know_cookies(&mut self, line: Option<&str>) {
        let Some(line) = line.filter(|_| !self.home.is_opaque && self.new_cookies.is_empty()) else {
            return;
        };
        let pairs = line.split("; ").filter_map(|pair| pair.split_once('='));
        self.cookies = pairs.map(|(name, value)| (name.into(), value.into())).collect();
    }

    pub fn set_files(&mut self, input: NodeId, files: Vec<PickedFile>) {
        let shown = files
            .first()
            .map(|f| format!("C:\\fakepath\\{}", f.path.rsplit('/').next().unwrap_or("")));
        let picked = self.picked.entry(input).or_default();
        picked.serial += 1;
        picked.files = files;
        if let Some(element) = self.document.element_mut(input) {
            element.control.value = shown;
        }
    }

    pub fn forget_files(&mut self, input: NodeId) {
        if self.picked.get(&input).is_some_and(|p| !p.files.is_empty()) {
            self.set_files(input, Vec::new());
        }
    }

    pub fn forbids(&self, request: &Request) -> bool {
        let (Some(web), Some(url)) = (&self.web, Url::parse(&request.url)) else {
            return false;
        };
        match request.destination {
            Destination::Image => !web.policy.allows_image(&url, &self.url),
            Destination::Font => !web.policy.allows_font(&url, &self.url),
            _ => false,
        }
    }

    pub fn allows_submission(&self, url: &Url) -> bool {
        self.web.as_ref().is_none_or(|w| w.policy.allows_form(url, &self.url))
    }

    pub fn answer_locally(&self, request: &Request) -> Reply {
        if self.forbids(request) {
            return Reply {
                id: request.id,
                outcome: Err((Failure::Blocked, request.url.clone())),
            };
        }
        let address = request.url.split('#').next().unwrap_or("");
        let blobs = self.home.blobs.borrow();
        let outcome = match blobs.get(address) {
            Some(blob) => Ok(Response {
                status: 200,
                url: request.url.clone(),
                headers: vec![("Content-Type".into(), blob.kind.clone())],
                cookies: None,
                body: blob.bytes.clone(),
            }),
            None => Err((Failure::BadUrl, request.url.clone())),
        };
        Reply {
            id: request.id,
            outcome,
        }
    }

    pub fn ask_work(&mut self, url: &Url) {
        let url = url.to_string();
        self.ask(Destination::Script, &url, Wanted::Work(url.clone()));
    }

    pub fn origin(&self) -> String {
        match self.home.is_opaque {
            true => "null".into(),
            false => self.url.origin().to_string(),
        }
    }

    pub fn content_box(&self, node: NodeId) -> Option<Bounds> {
        let frame = self.frames.iter().find(|f| f.node == Some(node) && !f.anonymous)?;
        Some(frame.content_box())
    }

    pub fn embed(&mut self, node: NodeId) -> Option<u32> {
        if let Some(window) = self.embeds.get(&node) {
            return Some(*window);
        }
        let element = self.document.element(node).filter(|e| e.tag.as_str() == "iframe")?;
        let address = element.get("src").and_then(|s| self.resources.base.join(s.trim()));
        let has_page = element.has("srcdoc") || address.is_some_and(|u| u.is_web());
        if !has_page || !self.document.is_connected(node) {
            return None;
        }
        let window = next_number();
        let name = element.get("name").unwrap_or("");
        let is_added = self.home.kin.borrow_mut().add(window, Some(self.home.window), name);
        is_added.then(|| {
            self.embeds.insert(node, window);
            window
        })
    }

    pub fn is_waiting_for_styles(&self) -> bool {
        self.wanted.values().any(|w| matches!(w, Wanted::Sheet(..)))
    }

    pub fn is_loading(&self) -> bool {
        self.wanted
            .values()
            .any(|w| !matches!(w, Wanted::Data | Wanted::Film(_)))
    }

    pub fn is_content(&self, id: u32) -> bool {
        self.wanted
            .get(&id)
            .is_some_and(|w| !matches!(w, Wanted::Data | Wanted::Film(_)))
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
        found.retain(|_| self.allowed.styles);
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

    fn accepts(&self, wanted: &Wanted, response: &Response) -> bool {
        let (node, has_type) = match wanted {
            Wanted::Script(node) => (Some(*node), has_acceptable_type(response, is_script_type)),
            Wanted::Work(_) => (None, has_acceptable_type(response, is_script_type)),
            Wanted::Sheet(node, path) => (
                path.is_empty().then_some(*node),
                has_acceptable_type(response, is_style_type),
            ),
            _ => return true,
        };
        let element = node.and_then(|n| self.document.element(n));
        let integrity = element.and_then(|e| e.get("integrity"));
        has_type && integrity.is_none_or(|metadata| matches_integrity(metadata, &response.body))
    }

    pub fn accept(&mut self, reply: Reply) -> bool {
        let Some(wanted) = self.wanted.remove(&reply.id) else {
            return false;
        };
        self.is_measured = false;
        if matches!(wanted, Wanted::Data) {
            if let Ok(response) = &reply.outcome {
                self.know_cookies(response.cookies.as_deref());
            }
            self.call_arrived(reply.id, reply.outcome);
            return false;
        }
        let response: Option<Response> = match reply.outcome {
            Ok(response) if (200..300).contains(&response.status) => Some(response),
            Ok(_) | Err(_) => None,
        };
        if let Wanted::Film(film) = wanted {
            self.film_arrived(film, response);
            return false;
        }
        let response = response.filter(|r| self.accepts(&wanted, r));
        self.done += 1;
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
            (Wanted::Data | Wanted::Film(_), _) => {}
            (Wanted::Work(url), response) => {
                let text = response.map(|r| html::decode(&r.body, r.header("content-type")).into_owned());
                self.imports.insert(url, text);
                self.begin_worker();
                return false;
            }
            (Wanted::Font(url), response) => {
                self.fonts.settle(&url, response.as_ref().map(|r| &r.body[..]));
                self.document.restyle();
            }
            (Wanted::Sprite(address), Some(response)) => {
                self.is_repainted = true;
                if let Slot::Ready(loaded) = resources::load(response.body, true)
                    && let Artwork::Vector(sprite) = loaded.artwork
                {
                    self.document.add_sprite(address, &sprite);
                }
            }
            (Wanted::Sprite(_), None) => {}
            (Wanted::Script(node), response) => {
                self.script_arrived(node, response);
                return false;
            }
            (Wanted::Image(url, cors), response) => {
                let slot = response.map_or(Slot::Failed, |r| {
                    let is_readable = self.may_read(&r, cors);
                    resources::load(r.body, is_readable)
                });
                self.resources.settle(&url, slot);
                let is_resized = self.is_resized_by(&url);
                self.image_settled(&url);
                return is_resized;
            }
        }
        true
    }

    fn may_read(&self, response: &Response, cors: Option<Credentials>) -> bool {
        let is_own = Url::parse(&response.url).is_some_and(|u| u.origin() == self.url.origin());
        if is_own && !self.home.is_opaque {
            return true;
        }
        let Some(credentials) = cors else {
            return false;
        };
        let asker = self.asker();
        let origin = Url::parse(&asker).map_or_else(|| "null".into(), |u| u.origin().to_string());
        let allowed = response.header("access-control-allow-origin").map(str::trim);
        match credentials {
            Credentials::Include => {
                let confirmed = response.header("access-control-allow-credentials").map(str::trim);
                allowed == Some(&origin) && confirmed == Some("true")
            }
            Credentials::Omit | Credentials::SameOrigin => allowed.is_some_and(|o| o == "*" || o == origin),
        }
    }

    fn cors_mode(&self, node: Option<NodeId>) -> Option<Credentials> {
        let mode = self.document.attribute(node?, "crossorigin")?;
        Some(match mode.trim().eq_ignore_ascii_case("use-credentials") {
            true => Credentials::Include,
            false => Credentials::SameOrigin,
        })
    }

    fn ask_image(&mut self, url: &Rc<str>, cors: Option<Credentials>) {
        let id = next_number();
        self.total += 1;
        self.wanted.insert(id, Wanted::Image(url.clone(), cors));
        let mut request = Request::get(id, Destination::Image, url.to_string(), Some(self.url.to_string()));
        request.credentials = cors.unwrap_or_default();
        self.queue.push(request);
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

    pub fn caret_near(&self, (x, y): (i32, i32), top: i32, offsets: &dyn Fn(u32) -> i32) -> Option<Caret> {
        let (spot, x) = self.painted.nearest(x as f32, y as f32, top, offsets)?;
        let text = self
            .frames
            .get(spot.frame.0 as usize)?
            .text()
            .get(spot.start..spot.end)?;
        let style = &self.frames.get(spot.owner.0 as usize)?.style;
        let mut pen = spot.area.x;
        let past = text.char_indices().find(|(at, c)| {
            let one = &text[*at..*at + c.len_utf8()];
            let advance = self
                .fonts
                .width(font_style(style), style.font_size, style.letter_spacing, one);
            let is_here = x < pen + advance / 2.0;
            pen += advance;
            is_here
        });
        Some(Caret {
            frame: spot.frame,
            at: spot.start + past.map_or(text.len(), |(at, _)| at),
        })
    }

    pub fn word_at(&self, caret: Caret) -> Option<Selection> {
        let text = self.frames.get(caret.frame.0 as usize)?.text();
        let (start, end) = word_around(text, caret.at);
        Some(Selection {
            anchor: Caret { at: start, ..caret },
            focus: Caret { at: end, ..caret },
        })
    }

    pub fn block_at(&self, caret: Caret) -> Option<Selection> {
        let end = self.frames.get(caret.frame.0 as usize)?.text().len();
        Some(Selection {
            anchor: Caret { at: 0, ..caret },
            focus: Caret { at: end, ..caret },
        })
    }

    pub fn everything(&self) -> Option<Selection> {
        let spots = &self.painted.spots;
        let first = spots.iter().map(|s| (s.frame, s.start)).min()?;
        let last = spots.iter().map(|s| (s.frame, s.end)).max()?;
        let caret = |(frame, at)| Caret { frame, at };
        Some(Selection {
            anchor: caret(first),
            focus: caret(last),
        })
    }

    pub fn selected_text(&self) -> String {
        let selection = self.selection.filter(|s| s.is_within(&self.frames));
        selection.map_or_else(String::new, |s| text_of(s.range(), &self.frames, &self.painted.spots))
    }

    pub fn caret_at(&self, control: NodeId, x: f32, y: f32) -> usize {
        let Some(frame) = self.frames.iter().find(|f| f.node == Some(control) && !f.anonymous) else {
            return 0;
        };
        let value = controls::value(&self.document, control);
        let below = |l: &crate::layout::Line| y < l.y + l.height;
        let Some(line) = frame
            .placed_lines()
            .find(below)
            .or_else(|| frame.placed_lines().next_back())
        else {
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
        let sheets = std::iter::once(&scopes.document).chain(scopes.shadows.values());
        let faces: Vec<_> = sheets.flat_map(|c| c.faces.iter().cloned()).collect();
        self.fonts.set_rules(&faces);
        self.cascade = Some(scopes.clone());
        scopes
    }

    pub fn hover_changes(&mut self, state: ElementState) -> bool {
        let before = std::mem::replace(&mut self.state, state);
        let reacts = before != state && self.cascade().reacts_to(&self.document, &before, &state);
        self.is_measured &= !reacts;
        reacts
    }

    fn want_sprites(&mut self) {
        for address in std::mem::take(&mut self.looks.missing) {
            let url = self.resources.base.join(&address);
            let url = url.filter(|u| u.origin() == self.url.origin() && self.sprites.len() < MAX_SPRITES);
            if let Some(url) = url.filter(|_| !self.sprites.contains(&address)) {
                self.sprites.insert(address.clone());
                self.ask(Destination::Image, &url.to_string(), Wanted::Sprite(address));
            }
        }
    }

    fn want_images(&mut self) {
        self.want_sprites();
        let mut urls: Vec<(Rc<str>, Option<NodeId>)> = Vec::new();
        for frame in &self.frames {
            let style = &frame.style;
            let backings = style.background.urls().chain(style.mask.urls());
            urls.extend(backings.map(|u| (self.resources.resolve(u), None)));
            if let Kind::Replaced(replaced) = &frame.kind
                && let Source::Image(url) = &replaced.source
            {
                urls.push((url.clone(), frame.node));
            }
            if let Some(Marker::Image(url)) = &frame.marker {
                urls.push((url.clone(), None));
            }
            if let Some(content) = &style.content {
                for part in content.iter() {
                    if let ContentPart::Image(url) = part {
                        urls.push((self.resources.resolve(url), None));
                    }
                }
            }
        }
        urls.retain(|u| self.allowed.images || u.0.starts_with("data:"));
        for (url, node) in urls {
            self.want_image(&url, node);
        }
    }

    #[cfg(test)]
    pub fn forget_layout(&mut self) {
        self.laid_for = None;
    }

    #[cfg(test)]
    pub fn forget_styles(&mut self) {
        self.store = StyleStore::default();
        self.lay_out();
    }

    fn lay_out(&mut self) {
        self.motions.begin(self.clock.elapsed().as_secs_f64() * 1000.0);
        let mut changes = self.document.take_changes();
        let mut rebuilt = QuickSet::default();
        for _ in 0..MAX_PASSES {
            rebuilt.extend(self.lay_pass(&changes));
            changes = self.resized_containers();
            let has_faces = self.want_fonts();
            if changes.is_empty() && !has_faces {
                break;
            }
        }
        let styles = &self.looks.styles;
        self.motions
            .end(|node| styles.contains_key(&node) && !rebuilt.contains(&node));
        self.store.forget_hidden(&self.looks.styles);
        self.pictures.forget_stamps();
        self.places = OnceCell::new();
        self.is_unpainted = false;
        self.laid_version = self.document.version;
        self.layouts = self.layouts.wrapping_add(1);
    }

    fn past(&mut self, changes: &[Change], room: Room) -> Option<Past> {
        let is_known = self.laid_for == Some(room) && !std::mem::take(&mut self.is_repainted);
        let disturbed = self.store.disturbed().filter(|_| is_known)?;
        let (frames, looks) = (std::mem::take(&mut self.frames), std::mem::take(&mut self.looks));
        let mut past = Past::new(frames, looks, &self.document);
        if !past.stir_changed(&self.document, changes) {
            (self.frames, self.looks) = (past.frames, past.looks);
            return None;
        }
        past.stir_pictures(&self.document, &self.resources);
        let restless = self.restless.iter().copied();
        let nodes = restless.chain(disturbed).chain(self.motions.moving());
        nodes.for_each(|node| past.stir(&self.document, node));
        Some(past)
    }

    fn lay_pass(&mut self, changes: &[Change]) -> QuickSet<NodeId> {
        let cascade = self.cascade();
        let viewport = (self.medium.width, self.medium.height);
        self.store.prepare(&cascade, &self.document, changes, self.state);
        let room = (viewport, self.fonts.generation());
        let past = self.past(changes, room);
        let mut matcher = crate::css::Matcher::new(&cascade, &self.document, self.state, &mut self.store, &self.fonts);
        let mut tree = build(&self.document, &mut matcher, &self.resources, &mut self.motions, past);
        let room = Some((viewport, self.fonts.generation()));
        if self.frames.is_empty() {
            self.frames = tree.old_frames;
        }
        (self.looks, self.restless) = (tree.looks, tree.restless);
        let rewrites = |c: &Change| matches!(c, Change::All | Change::Text(_) | Change::Children(..));
        if self.laid_for == room && !changes.iter().any(rewrites) && repaint_only(&mut self.frames, &mut tree.frames) {
            #[cfg(test)]
            {
                self.layouts_reused += 1;
            }
            return tree.rebuilt;
        }
        let mut frames = tree.frames;
        if self.laid_for == room {
            inherit(&mut self.frames, &mut frames, &self.document, tree.root);
        }
        let mut layouter = Layouter::new(frames, &self.fonts, &self.document, viewport);
        layouter.run(tree.root);
        self.frames = layouter.frames;
        self.laid_for = room;
        tree.rebuilt
    }

    fn resized_containers(&mut self) -> Vec<Change> {
        let mut changes = Vec::new();
        for frame in self.frames.iter().filter(|f| f.style.is_container && !f.anonymous) {
            let area = frame.content_box();
            let node = frame
                .node
                .filter(|n| self.store.resize_container(*n, (area.width, area.height)));
            changes.extend(node.map(Change::Container));
        }
        changes
    }

    fn want_fonts(&mut self) -> bool {
        let mut has_faces = false;
        for url in self.fonts.take_asked() {
            if url.starts_with("data:") {
                let bytes = resources::decode_data_url(&url).map(|d| d.1);
                self.fonts.settle(&url, bytes.as_deref());
                has_faces = true;
            } else if !self.allowed.fonts {
                self.fonts.settle(&url, None);
                has_faces = true;
            } else if self.total < MAX_FONTS + MAX_IMAGES as u32 {
                self.ask(Destination::Font, &url.clone(), Wanted::Font(url));
            }
        }
        has_faces
    }

    pub fn motion_deadline(&self) -> Option<Instant> {
        let at = self.motions.next()?;
        Some(self.clock + Duration::from_secs_f64((at / 1000.0).max(0.0)))
    }

    pub fn animate(&mut self, spot: Spot, id: u32, frames: Rc<[Keyframe]>, timing: Timing, local: f64) {
        self.motions.now = self.clock.elapsed().as_secs_f64() * 1000.0;
        self.motions.play(spot, id, frames, timing, local);
        self.document.touch();
    }

    pub fn stop_animation(&mut self, id: u32) {
        if self.motions.stop(id) {
            self.document.touch();
        }
    }

    pub fn take_happenings(&mut self) -> Vec<Happening> {
        self.motions.take_happenings()
    }

    pub fn tick(&mut self, top: f32) -> Work {
        let tick = self.motions.tick(self.clock.elapsed().as_secs_f64() * 1000.0);
        let has_children = |f: &Fresh| f.is_drawn && self.document.child_elements(f.spot.0).next().is_some();
        if !tick.laid.is_empty() || tick.painted.iter().any(has_children) {
            self.is_measured = false;
            return Work::Layout;
        }
        if tick.painted.is_empty() {
            return match std::mem::take(&mut self.is_unpainted) {
                true => Work::Paint,
                false => Work::Nothing,
            };
        }
        let is_seen = tick.painted.iter().any(|f| self.is_in_view(f.spot.0, top));
        self.restyle(&tick.painted);
        self.is_unpainted = !is_seen;
        if is_seen { Work::Paint } else { Work::Nothing }
    }

    fn is_in_view(&self, node: NodeId, top: f32) -> bool {
        let is_near = |b: Bounds| b.bottom() > top - MARGIN && b.y < top + self.medium.height + MARGIN;
        let shown = self.document.flat_ancestors(node).find_map(|n| self.bounds(n));
        let floats = |n: NodeId| {
            let style = self.looks.styles.get(&n);
            style.is_some_and(|s| matches!(s.position, Position::Fixed | Position::Sticky))
        };
        shown.is_none_or(is_near) || self.document.flat_ancestors(node).any(floats)
    }

    fn restyle(&mut self, fresh: &[Fresh]) {
        let by_spot: QuickMap<Spot, &Fresh> = fresh.iter().map(|f| (f.spot, f)).collect();
        for frame in &mut self.frames {
            let spot = frame.node.zip(frame.slot);
            if let Some(own) = spot.and_then(|s| by_spot.get(&s)) {
                frame.style = own.style.clone();
            }
        }
        for own in fresh {
            if own.spot.1 == Place::Own {
                self.looks.styles.insert(own.spot.0, own.style.clone());
            }
            if own.old.color != own.style.color || own.old.visibility != own.style.visibility {
                self.tint(own);
            }
        }
        self.places = OnceCell::new();
        self.pictures.forget_stamps();
    }

    fn tint(&mut self, own: &Fresh) {
        self.is_repainted = true;
        let (old, new) = (&own.old, &own.style);
        let mut known: QuickMap<*const crate::css::Style, Rc<crate::css::Style>> = QuickMap::default();
        let mut tinted = |style: &Rc<crate::css::Style>| {
            let is_same = style.color != old.color && style.visibility != old.visibility;
            if is_same || Rc::ptr_eq(style, new) {
                return None;
            }
            let fresh = known.entry(Rc::as_ptr(style)).or_insert_with(|| {
                let mut out = (**style).clone();
                if out.color == old.color {
                    out.color = new.color;
                }
                if out.visibility == old.visibility {
                    out.visibility = new.visibility;
                }
                Rc::new(out)
            });
            Some(fresh.clone())
        };
        let is_own = |f: &Frame| f.node.zip(f.slot) == Some(own.spot);
        let mut inside: Vec<Option<bool>> = vec![None; self.frames.len()];
        let mut chain = Vec::new();
        for start in 0..self.frames.len() {
            let mut at = Some(start);
            let mut found = false;
            while let Some(index) = at {
                if let Some(known) = inside[index] {
                    found = known;
                    break;
                }
                chain.push(index);
                if is_own(&self.frames[index]) {
                    found = true;
                    break;
                }
                at = self.frames[index].parent.map(|p| p.0 as usize);
            }
            chain.drain(..).for_each(|i| inside[i] = Some(found));
        }
        for (frame, _) in self.frames.iter_mut().zip(&inside).filter(|(_, i)| **i == Some(true)) {
            if let Some(style) = tinted(&frame.style) {
                frame.style = style;
            }
        }
        if own.spot.1 != Place::Own {
            return;
        }
        let nodes: Vec<NodeId> = self.document.descendants(own.spot.0).collect();
        for node in nodes {
            if let Some(style) = self.looks.styles.get(&node).and_then(&mut tinted) {
                self.looks.styles.insert(node, style);
            }
        }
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

    pub fn nodes_at(&mut self, x: f32, y: f32) -> Vec<NodeId> {
        if self.painted_layouts != self.layouts {
            self.repaint();
        }
        let Some(web) = &self.web else {
            return Vec::new();
        };
        let is_outside = x < 0.0 || y < 0.0 || x >= self.medium.width || y >= self.medium.height;
        if is_outside {
            return Vec::new();
        }
        let offsets = |id| web.scrolled.get(&NodeId(id)).copied().unwrap_or(0);
        let stack = self.painted.stack_at(x, y, web.top as i32, &offsets);
        stack.map(|(node, ..)| node).collect()
    }

    pub fn repaint(&mut self) {
        self.painted_layouts = self.layouts;
        let canvas = Canvas::new(
            &self.document,
            &self.frames,
            &self.fonts,
            &self.resources,
            &mut self.pictures,
            self.focus,
            FrameId(0),
            &self.looks,
            self.selection.filter(|s| s.is_within(&self.frames)),
            &self.painted,
        );
        self.painted = canvas.run(self.medium.width, self.medium.height);
        for (film, room) in std::mem::take(&mut self.painted.films) {
            self.resources.reels.set_room(film, room);
        }
    }

    pub fn show(&mut self) -> Frameful {
        let fresh = self.pictures.take_fresh();
        let bitmaps = pictures::render_all(&fresh, &self.document, &self.resources, &self.looks, &self.fonts);
        Frameful {
            scene: std::mem::take(&mut self.painted.scene),
            bitmaps,
            drawn: self.fonts.take_drawn(),
            forget: self.pictures.take_unused(),
        }
    }

    fn moved_bounds(&self, frame: &Frame, moves: &[Option<Matrix>]) -> Bounds {
        let own = frame.bounds();
        let mut matrix = matrix_of(frame);
        let mut at = frame.parent;
        while let Some(index) = at.map(|p| p.0 as usize) {
            if let Some(outer) = moves[index] {
                matrix = Some(matrix.map_or(outer, |m| outer.then(m)));
            }
            at = self.frames[index].parent;
        }
        let Some(matrix) = matrix else {
            return own;
        };
        let corners = [
            matrix.apply(own.x, own.y),
            matrix.apply(own.right(), own.y),
            matrix.apply(own.x, own.bottom()),
            matrix.apply(own.right(), own.bottom()),
        ];
        let low = |pick: fn(&(f32, f32)) -> f32| corners.iter().map(pick).fold(f32::MAX, f32::min);
        let high = |pick: fn(&(f32, f32)) -> f32| corners.iter().map(pick).fold(f32::MIN, f32::max);
        let (x, y) = (low(|c| c.0), low(|c| c.1));
        Bounds {
            x,
            y,
            width: high(|c| c.0) - x,
            height: high(|c| c.1) - y,
        }
    }

    pub fn scroll_room(&self, node: NodeId) -> i32 {
        let root_like = [self.document.root_element(), self.document.body()];
        if root_like.contains(&Some(node)) {
            return 0;
        }
        let frame = self.frames.iter().find(|f| f.node == Some(node) && !f.anonymous);
        let extent = frame.and_then(|f| f.scroll_box(&self.frames));
        extent.map_or(0, |(area, content)| (content - area.height).ceil() as i32)
    }

    pub fn snapped(&self, node: NodeId, from: i32, to: i32, onward: bool) -> i32 {
        let frame = self.frames.iter().find(|f| f.node == Some(node) && !f.anonymous);
        frame.map_or(to, |f| f.snapped(&self.frames, from, to, onward))
    }

    pub fn scrolled_above(&self, node: NodeId) -> i32 {
        let Some(web) = self.web.as_ref().filter(|w| !w.scrolled.is_empty()) else {
            return 0;
        };
        let parent = |n: &NodeId| self.document.parent(*n).or_else(|| self.document.host(*n));
        std::iter::successors(parent(&node), parent)
            .filter_map(|n| web.scrolled.get(&n))
            .sum()
    }

    pub fn bounds(&self, node: NodeId) -> Option<Bounds> {
        let places = self.places.get_or_init(|| {
            let mut places: Vec<Option<Bounds>> = Vec::new();
            let moves: Vec<Option<Matrix>> = self.frames.iter().map(matrix_of).collect();
            let has_moves = moves.iter().any(Option::is_some);
            for frame in self.frames.iter().filter(|f| !f.anonymous) {
                let Some(node) = frame.node else {
                    continue;
                };
                let bounds = match has_moves {
                    true => self.moved_bounds(frame, &moves),
                    false => frame.bounds(),
                };
                let at = node.0 as usize;
                if at >= places.len() {
                    places.resize(at + 1, None);
                }
                places[at] = Some(places[at].map_or(bounds, |known| known.union(&bounds)));
            }
            places
        });
        places.get(node.0 as usize).copied().flatten()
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
            .looks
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

    pub fn want_image(&mut self, url: &Rc<str>, node: Option<NodeId>) {
        let cors = self.cors_mode(node);
        let is_foreign = cors.is_some() && Url::parse(url).is_some_and(|u| u.origin() != self.url.origin());
        if (self.total as usize) < MAX_IMAGES && self.resources.want(url, is_foreign) {
            self.ask_image(url, cors);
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

    pub fn is_editable(&self, node: NodeId) -> bool {
        self.document.element(node).is_some_and(controls::is_editable)
    }

    pub fn is_control(&self, node: NodeId) -> Option<NodeId> {
        self.document.flat_ancestors(node).find(|n| {
            self.document
                .element(*n)
                .is_some_and(|e| controls::kind_of(e).is_some())
        })
    }
}
