use alloc::string::String;
use alloc::vec::Vec;

use core::cell::Cell;
use hxweb_scene::{
    Bitmap, Item, Layer, Offsets, Picture, Rect, Scene, Sketch, Sketches, View, changes, picture_places, sticky_shift,
    whole,
};
use hxweb_wire::{Allowed, Command, Key, Notice, Order, Pointer, Report};

use crate::address::START;
use crate::files::safe_name;

const MAX_HISTORY: usize = 200;
const MAX_PIXELS: usize = 24 << 20;
const MAX_FAILURES: u32 = 2;
const MAX_MARKS: usize = 24;
const FARTHEST: u32 = 1 << 20;

struct Visit {
    url: String,
    top: i32,
    answer: Option<u32>,
}

pub trait Link {
    fn send(&self, command: Command);
    fn take_reports(&self) -> (Vec<Report>, bool);
    fn play(&self, order: Order);
    fn take_notices(&self) -> Vec<Notice>;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Life {
    Awake,
    Asleep,
    Failed,
}

pub struct Tab<L> {
    pub engine: Option<L>,
    pub life: Life,
    failures: u32,
    pub seen: u64,
    pub scene: Scene,
    pub has_failed: bool,
    pub drawn: u64,
    pub pictures: Picture,
    pub pictured: u64,
    may_ask: Cell<bool>,
    may_copy: Cell<bool>,
    may_pop: Cell<bool>,
    pub offsets: Offsets,
    pub sketches: Sketches,
    marks: Option<Vec<Rect>>,
    pub url: String,
    pub title: String,
    pub top: i32,
    pub goal: i32,
    holds_wheel: bool,
    pub loading: bool,
    pub progress: (u32, u32),
    pub link: Option<String>,
    pub over_text: bool,
    pub editing: bool,
    pub allowed: Allowed,
    copying: bool,
    visits: Vec<Visit>,
    at: usize,
    travelling: Option<usize>,
    reloading: bool,
    restore: Option<i32>,
    is_fresh: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Pick {
    pub multiple: bool,
    pub folder: bool,
}

pub struct Save {
    pub name: String,
    pub bytes: Vec<u8>,
}

#[derive(Default)]
pub struct Changes {
    pub scene: bool,
    pub hint: bool,
    pub chrome: bool,
    pub open: Vec<String>,
    pub log: Vec<String>,
    pub copied: Option<String>,
    pub menu: bool,
    pub pick: Option<Pick>,
    pub save: Option<Save>,
    pub committed: bool,
    pub finished: bool,
}

impl<L: Link> Tab<L> {
    pub fn new(engine: L) -> Self {
        Self {
            engine: Some(engine),
            life: Life::Awake,
            failures: 0,
            seen: 0,
            scene: Scene::default(),
            has_failed: false,
            drawn: 0,
            pictures: Picture::new(),
            pictured: 0,
            may_ask: Cell::new(false),
            may_copy: Cell::new(false),
            may_pop: Cell::new(false),
            offsets: Offsets::new(),
            sketches: Sketches::new(),
            marks: None,
            url: String::from(START),
            title: String::from("New tab"),
            top: 0,
            goal: 0,
            holds_wheel: false,
            loading: false,
            progress: (0, 0),
            link: None,
            over_text: false,
            editing: false,
            allowed: Allowed::default(),
            copying: false,
            visits: Vec::new(),
            at: 0,
            travelling: None,
            reloading: false,
            restore: None,
            is_fresh: false,
        }
    }

    pub fn wake(&mut self, engine: L) {
        self.engine = Some(engine);
        self.life = Life::Awake;
    }

    pub fn show_again(&mut self) {
        self.travelling = None;
        self.reloading = !self.visits.is_empty();
        self.restore = Some(self.top);
        self.send_open(self.url.clone(), false);
    }

    pub fn sleep(&mut self) {
        self.engine = None;
        self.life = Life::Asleep;
        self.loading = false;
        self.editing = false;
        self.pictures.clear();
        self.pictured += 1;
    }

    pub fn fail(&mut self) {
        self.sleep();
        self.failures += 1;
        if self.failures > MAX_FAILURES {
            self.life = Life::Failed;
            self.link = Some(String::from(
                "This page stopped working. Press Ctrl+R to load it again.",
            ));
        }
    }

    pub fn copy(&mut self, cut: bool) {
        self.copying = true;
        self.send(Command::Copy { cut });
    }

    pub fn send(&self, command: Command) {
        let is_gesture = matches!(
            command,
            Command::Pointer {
                action: Pointer::Press,
                ..
            } | Command::Key {
                key: Key::Enter | Key::Char(' '),
                ..
            }
        );
        if is_gesture {
            self.may_ask.set(true);
            self.may_copy.set(true);
            self.may_pop.set(true);
        }
        if let Some(engine) = &self.engine {
            engine.send(command);
        }
    }

    pub fn tell_scroll(&self) {
        self.send(Command::Scrolled {
            top: self.top,
            offsets: self.offsets.iter().map(|(id, offset)| (*id, *offset)).collect(),
        });
    }

    pub fn wheel(&mut self, (x, y): (i32, i32), delta: i32, height: u32) {
        let scrolled = !self.holds_wheel;
        self.send(Command::Wheel { x, y, delta, scrolled });
        if scrolled {
            self.scroll_at((x, y), delta, height);
        }
    }

    pub fn takes_wheel(&self, (x, y): (i32, i32)) -> bool {
        self.holds_wheel || self.scroller_at(x, y).is_some()
    }

    pub fn roll(&mut self, (x, y): (i32, i32), moved: i32) {
        self.send(Command::Wheel {
            x,
            y,
            delta: moved,
            scrolled: true,
        });
        self.top = self.top.saturating_add(moved);
        self.goal = self.top;
        self.tell_scroll();
    }

    fn scroll_at(&mut self, (x, y): (i32, i32), delta: i32, height: u32) {
        if let Some((id, limit)) = self.scroller_at(x, y) {
            let offset = self.offsets.get(&id).copied().unwrap_or(0);
            let next = offset.saturating_add(delta).clamp(0, limit);
            if next != offset {
                self.offsets.insert(id, next);
                self.marks = None;
                return self.tell_scroll();
            }
        }
        self.goal = self.goal.saturating_add(delta).clamp(0, self.limit(height).max(0));
    }

    pub fn take_reports(&self) -> (Vec<Report>, bool) {
        self.engine.as_ref().map_or_else(Default::default, Link::take_reports)
    }

    pub fn is_shown(&self) -> bool {
        self.scene.height > 0
    }

    pub fn limit(&self, height: u32) -> i32 {
        self.scene.height.saturating_sub(height) as i32
    }

    pub fn open(&mut self, url: &str) {
        self.failures = 0;
        self.travelling = None;
        self.reloading = false;
        self.may_ask.set(true);
        self.send_open(String::from(url), false);
    }

    fn prepare(&mut self) {
        self.loading = true;
        self.progress = (0, 0);
        self.send(Command::Allow(self.allowed));
    }

    fn send_open(&mut self, url: String, fresh: bool) {
        self.prepare();
        self.send(Command::Open { url, fresh });
    }

    pub fn reload(&mut self) {
        self.failures = 0;
        self.reloading = true;
        self.restore = Some(self.top);
        self.send_open(self.url.clone(), true);
    }

    pub fn stop(&mut self) {
        self.travelling = None;
        self.send(Command::Stop);
    }

    pub fn can_travel(&self, forward: bool) -> bool {
        match forward {
            true => self.at + 1 < self.visits.len(),
            false => self.at > 0,
        }
    }

    pub fn travel(&mut self, forward: bool) {
        if !self.can_travel(forward) {
            return;
        }
        self.failures = 0;
        let to = if forward { self.at + 1 } else { self.at - 1 };
        self.travelling = Some(to);
        self.restore = Some(self.visits[to].top);
        let url = self.visits[to].url.clone();
        match self.visits[to].answer {
            Some(answer) => {
                self.prepare();
                self.send(Command::Recall { answer, url });
            }
            None => self.send_open(url, false),
        }
    }

    fn commit(&mut self, url: String, same_document: bool) {
        if let Some(visit) = self.visits.get_mut(self.at) {
            visit.top = self.top;
        }
        let answer = self
            .visits
            .get(self.at)
            .and_then(|v| v.answer)
            .filter(|_| same_document);
        match self.travelling.take() {
            Some(at) if at < self.visits.len() => {
                self.at = at;
                self.visits[at].url.clone_from(&url);
            }
            _ if self.reloading => {}
            _ => {
                self.restore = None;
                self.visits.truncate(self.at + 1);
                self.visits.push(Visit {
                    url: url.clone(),
                    top: 0,
                    answer,
                });
                if self.visits.len() > MAX_HISTORY {
                    self.visits.remove(0);
                }
                self.at = self.visits.len() - 1;
            }
        }
        self.reloading = false;
        self.url = url;
        if !same_document {
            self.link = None;
            self.over_text = false;
            self.offsets.clear();
            self.holds_wheel = false;
            self.sketches.clear();
            self.marks = None;
        }
    }

    pub const fn take_marks(&mut self) -> Option<Vec<Rect>> {
        self.marks.replace(Vec::new())
    }

    fn mark(&mut self, place: Rect) {
        if let Some(marks) = &mut self.marks {
            marks.push(place.offset(0, self.top));
            if marks.len() > MAX_MARKS {
                self.marks = None;
            }
        }
    }

    fn mark_changes(&mut self, scene: &Scene, height: u32) {
        let view = View {
            area: Rect::sized(scene.width, height),
            scroll: self.top,
        };
        match changes(&self.scene, scene, view, &self.offsets) {
            Some(damage) => damage.rects().iter().for_each(|r| self.mark(*r)),
            None => self.marks = None,
        }
    }

    fn mark_picture(&mut self, image: u32) {
        for place in self.places_of(&[image]) {
            self.mark(place);
        }
    }

    fn stored_pixels(&self) -> usize {
        self.pictures.values().map(|b| b.pixels.len()).sum()
    }

    pub fn apply(&mut self, reports: Vec<Report>, height: u32) -> Changes {
        let mut news = Changes::default();
        let mut has_scrolled = false;
        for report in reports {
            match report {
                Report::Started(_) => {
                    self.loading = true;
                    news.chrome = true;
                }
                Report::Failed => {
                    self.has_failed = true;
                    news.chrome = true;
                }
                Report::Committed { url, same_document } => {
                    self.has_failed &= same_document;
                    self.commit(url, same_document);
                    self.is_fresh |= !same_document;
                    news.chrome = true;
                    news.committed = true;
                }
                Report::Kept(answer) => {
                    if let Some(visit) = self.visits.get_mut(self.at) {
                        visit.answer = Some(answer);
                    }
                }
                Report::Renamed(url) => {
                    if let Some(visit) = self.visits.get_mut(self.at) {
                        visit.url.clone_from(&url);
                    }
                    self.url = url;
                    news.chrome = true;
                }
                Report::Title(title) => {
                    self.title = title;
                    news.chrome = true;
                }
                Report::Scene(scene) => {
                    if self.marks.is_some() {
                        self.mark_changes(&scene, height);
                    }
                    self.scene = scene;
                    self.drawn += 1;
                    news.scene = true;
                    let is_fresh = core::mem::take(&mut self.is_fresh);
                    if is_fresh || self.restore.is_some() {
                        let limit = self.limit(height);
                        self.top = self.restore.map_or(0, |r| r.min(limit));
                        if self.restore.is_some_and(|r| r <= limit) || !self.loading {
                            self.restore = None;
                        }
                        self.goal = self.top;
                        has_scrolled |= !is_fresh || self.top != 0;
                    }
                }
                Report::Bitmap {
                    image,
                    width,
                    height,
                    opaque,
                    pixels,
                } => {
                    if self.stored_pixels() + pixels.len() <= MAX_PIXELS {
                        let bitmap = Bitmap {
                            width,
                            height,
                            opaque,
                            pixels,
                        };
                        self.pictures.insert(image, bitmap);
                        self.pictured += 1;
                        self.mark_picture(image);
                    }
                    self.send(Command::Film(Notice::Painted { film: image }));
                    news.scene = true;
                }
                Report::Drawn(drawn) => {
                    if !self.sketches.contains_key(&drawn.face) {
                        self.marks = None;
                    }
                    let fresh = || Sketch::new(drawn.ascent, drawn.descent);
                    let sketch = self.sketches.entry(drawn.face).or_insert_with(fresh);
                    sketch.glyphs.extend(drawn.glyphs);
                }
                Report::Forget(image) => {
                    self.pictures.remove(&image);
                    self.pictured += 1;
                }
                Report::Hover { link, text } => {
                    self.link = link;
                    self.over_text = text;
                    news.hint = true;
                }
                Report::Menu => news.menu = true,
                Report::Pick { multiple, folder } => {
                    if self.may_ask.take() {
                        news.pick = Some(Pick { multiple, folder });
                    }
                }
                Report::Save { name, bytes } if self.may_ask.take() => {
                    news.save = Some(Save {
                        name: safe_name(&name),
                        bytes,
                    });
                }
                Report::Save { .. } => {
                    news.log.push(String::from("a download without a click was dropped"));
                }
                Report::Progress { done, total } => {
                    self.progress = (done, total);
                    news.chrome = true;
                }
                Report::Finished => {
                    self.loading = false;
                    self.restore = None;
                    news.chrome = true;
                    news.finished = true;
                }
                Report::HoldsWheel(holds) => self.holds_wheel = holds,
                Report::Unwheeled { x, y, delta } => {
                    self.scroll_at((x, y), delta, height);
                    news.scene = true;
                }
                Report::ScrollPart(id, offset) => {
                    self.offsets.insert(id, offset);
                    self.marks = None;
                    news.scene = true;
                }
                Report::ScrollTo(top) => {
                    has_scrolled = true;
                    self.top = top.clamp(0, self.limit(height).max(0));
                    self.goal = self.top;
                    news.scene = true;
                }
                Report::Editing(editing) => self.editing = editing,
                Report::Copied(text) => {
                    let is_asked = core::mem::take(&mut self.copying);
                    if is_asked || self.may_copy.take() {
                        news.copied = Some(text);
                    }
                }
                Report::OpenTab(url) if self.may_pop.take() => news.open.push(url),
                Report::OpenTab(_) => news.log.push(String::from("a tab without a click was not opened")),
                Report::Log(text) => news.log.push(text),
                Report::Film(order) => {
                    if let Order::Close { film } = order {
                        self.pictures.remove(&film);
                        self.pictured += 1;
                    }
                    if let Some(engine) = &self.engine {
                        engine.play(order);
                    }
                }
            }
        }
        let limit = self.limit(height);
        if self.top > limit {
            has_scrolled = true;
            (self.top, self.goal) = (limit, limit);
        }
        if has_scrolled {
            self.tell_scroll();
        }
        news
    }

    pub fn show_films(&mut self) -> Vec<u32> {
        let mut shown = Vec::new();
        for notice in self.engine.as_ref().map(Link::take_notices).unwrap_or_default() {
            match notice {
                Notice::Frame {
                    film,
                    width,
                    height,
                    opaque,
                    pixels,
                } => {
                    let bitmap = Bitmap {
                        width,
                        height,
                        opaque,
                        pixels,
                    };
                    self.pictures.insert(film, bitmap);
                    self.pictured += 1;
                    shown.push(film);
                }
                other => self.send(Command::Film(other)),
            }
        }
        shown
    }

    pub fn places_of(&self, pictures: &[u32]) -> Vec<Rect> {
        let view = View {
            area: Rect::sized(self.scene.width, FARTHEST),
            scroll: self.top,
        };
        picture_places(&self.scene, pictures, view, &self.offsets)
            .rects()
            .to_vec()
    }

    pub fn scroller_at(&self, x: i32, y: i32) -> Option<(u32, i32)> {
        let mut found = None;
        self.walk(|item, shift| {
            if let Item::PushLayer(Layer::Scroller { id, area, content } | Layer::Frame { id, area, content }) = item {
                let room = content.saturating_sub(area.height) as i32;
                if room > 0 && area.contains(x + shift.0, y + shift.1) {
                    found = Some((*id, room));
                }
            }
        });
        found
    }

    pub(crate) fn walk(&self, mut visit: impl FnMut(&Item, (i32, i32))) {
        let mut spots = Vec::new();
        let (mut shift, mut window) = ((0, self.top), (0, 0));
        for item in &self.scene.items {
            visit(item, shift);
            match item {
                Item::PushLayer(layer) => {
                    spots.push((shift, window));
                    match layer {
                        Layer::Fixed => shift = window,
                        Layer::Sticky { top, from, least, most } => {
                            shift.1 -= sticky_shift(shift.1 - window.1, *top, *from, (*least, *most));
                        }
                        Layer::Scroller { id, area, content } => {
                            let room = content.saturating_sub(area.height) as i32;
                            shift.1 += self.offsets.get(id).copied().unwrap_or(0).clamp(0, room.max(0));
                        }
                        Layer::Frame { id, area, content } => {
                            let room = content.saturating_sub(area.height) as i32;
                            window = (shift.0 - area.x, shift.1 - area.y);
                            shift = window;
                            shift.1 += self.offsets.get(id).copied().unwrap_or(0).clamp(0, room.max(0));
                        }
                    }
                }
                Item::PushGroup(group) if group.matrix.is_shift() => {
                    spots.push((shift, window));
                    let [.., x, y] = group.matrix.0;
                    shift = (shift.0 - whole(x), shift.1 - whole(y));
                }
                push if push.is_push() => spots.push((shift, window)),
                Item::Pop => (shift, window) = spots.pop().unwrap_or((shift, window)),
                _ => {}
            }
        }
    }

    pub fn thumb(&self, track: Rect, page: u32, least: u32) -> Option<Rect> {
        let limit = self.limit(page);
        if limit <= 0 {
            return None;
        }
        let shown = u64::from(track.height) * u64::from(page) / u64::from(self.scene.height);
        let length = (shown as u32).max(least).min(track.height);
        let travel = u64::from(track.height - length) * self.top.max(0) as u64 / limit as u64;
        Some(Rect::new(track.x, track.y + travel as i32, track.width, length))
    }
}
