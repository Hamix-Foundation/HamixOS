use alloc::string::String;
use alloc::vec::Vec;

use hxweb_wire::{Command, Report};
use nook_scene::{Bitmap, Item, Layer, Offsets, Picture, Rect, Scene};
use nook_ui::NodeId;

use crate::address::START;
use crate::engine::Engine;

const MAX_HISTORY: usize = 200;
const MAX_PIXELS: usize = 24 << 20;
const MAX_FAILURES: u32 = 2;

struct Visit {
    url: String,
    top: i32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Life {
    Awake,
    Asleep,
    Failed,
}

pub struct Tab {
    pub node: NodeId,
    pub label: NodeId,
    pub close: NodeId,
    engine: Option<Engine>,
    pub life: Life,
    failures: u32,
    pub seen: u64,
    pub scene: Scene,
    pub pictures: Picture,
    pub offsets: Offsets,
    pub url: String,
    pub title: String,
    pub top: i32,
    pub goal: i32,
    pub loading: bool,
    pub progress: (u32, u32),
    pub link: Option<String>,
    pub over_text: bool,
    pub editing: bool,
    visits: Vec<Visit>,
    at: usize,
    travelling: Option<usize>,
    reloading: bool,
    restore: Option<i32>,
    is_fresh: bool,
}

#[derive(Default)]
pub struct Changes {
    pub scene: bool,
    pub hint: bool,
    pub chrome: bool,
    pub open: Vec<String>,
    pub committed: bool,
    pub finished: bool,
}

impl Tab {
    pub fn new((node, label, close): (NodeId, NodeId, NodeId), engine: Engine) -> Self {
        Self {
            node,
            label,
            close,
            engine: Some(engine),
            life: Life::Awake,
            failures: 0,
            seen: 0,
            scene: Scene::default(),
            pictures: Picture::new(),
            offsets: Offsets::new(),
            url: String::from(START),
            title: String::from("New tab"),
            top: 0,
            goal: 0,
            loading: false,
            progress: (0, 0),
            link: None,
            over_text: false,
            editing: false,
            visits: Vec::new(),
            at: 0,
            travelling: None,
            reloading: false,
            restore: None,
            is_fresh: false,
        }
    }

    pub fn wake(&mut self, engine: Engine) {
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

    pub fn send(&self, command: Command) {
        if let Some(engine) = &self.engine {
            engine.send(command);
        }
    }

    pub fn take_reports(&self) -> (Vec<Report>, bool) {
        self.engine.as_ref().map_or_else(Default::default, Engine::take_reports)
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
        self.send_open(String::from(url), false);
    }

    fn send_open(&mut self, url: String, fresh: bool) {
        self.loading = true;
        self.progress = (0, 0);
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
        self.send_open(self.visits[to].url.clone(), false);
    }

    fn commit(&mut self, url: String, same_document: bool) {
        if let Some(visit) = self.visits.get_mut(self.at) {
            visit.top = self.top;
        }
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
        }
    }

    fn stored_pixels(&self) -> usize {
        self.pictures.values().map(|b| b.pixels.len()).sum()
    }

    pub fn apply(&mut self, reports: Vec<Report>, height: u32) -> Changes {
        let mut changes = Changes::default();
        for report in reports {
            match report {
                Report::Started(_) => {
                    self.loading = true;
                    changes.chrome = true;
                }
                Report::Committed { url, same_document } => {
                    self.commit(url, same_document);
                    self.is_fresh |= !same_document;
                    changes.chrome = true;
                    changes.committed = true;
                }
                Report::Renamed(url) => {
                    if let Some(visit) = self.visits.get_mut(self.at) {
                        visit.url.clone_from(&url);
                    }
                    self.url = url;
                    changes.chrome = true;
                }
                Report::Title(title) => {
                    self.title = title;
                    changes.chrome = true;
                }
                Report::Scene(scene) => {
                    self.scene = scene;
                    changes.scene = true;
                    if core::mem::take(&mut self.is_fresh) || self.restore.is_some() {
                        let limit = self.limit(height);
                        self.top = self.restore.map_or(0, |r| r.min(limit));
                        if self.restore.is_some_and(|r| r <= limit) || !self.loading {
                            self.restore = None;
                        }
                        self.goal = self.top;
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
                    }
                    changes.scene = true;
                }
                Report::Forget(image) => {
                    self.pictures.remove(&image);
                }
                Report::Hover { link, text } => {
                    self.link = link;
                    self.over_text = text;
                    changes.hint = true;
                }
                Report::Progress { done, total } => {
                    self.progress = (done, total);
                    changes.chrome = true;
                }
                Report::Finished => {
                    self.loading = false;
                    self.restore = None;
                    changes.chrome = true;
                    changes.finished = true;
                }
                Report::ScrollTo(top) => {
                    self.top = top.clamp(0, self.limit(height).max(0));
                    self.goal = self.top;
                    changes.scene = true;
                }
                Report::Editing(editing) => self.editing = editing,
                Report::OpenTab(url) => changes.open.push(url),
                Report::Log(text) => hxrt::println!("nook-browser: page: {text}"),
            }
        }
        let limit = self.limit(height);
        if self.top > limit {
            (self.top, self.goal) = (limit, limit);
        }
        changes
    }

    pub fn scroller_at(&self, x: i32, y: i32) -> Option<(u32, i32)> {
        let mut spots = Vec::new();
        let (mut shift, mut found) = ((0, self.top), None);
        for item in &self.scene.items {
            match item {
                Item::PushLayer(layer) => {
                    spots.push(shift);
                    match layer {
                        Layer::Fixed => shift = (0, 0),
                        Layer::Sticky { top, from, limit } => {
                            shift.1 -= shift.1.saturating_add(*top).saturating_sub(*from).clamp(0, *limit);
                        }
                        Layer::Scroller { id, area, content } => {
                            let room = content.saturating_sub(area.height) as i32;
                            if room > 0 && area.contains(x + shift.0, y + shift.1) {
                                found = Some((*id, room));
                            }
                            shift.1 += self.offsets.get(id).copied().unwrap_or(0).clamp(0, room.max(0));
                        }
                    }
                }
                push if push.is_push() => spots.push(shift),
                Item::Pop => shift = spots.pop().unwrap_or(shift),
                _ => {}
            }
        }
        found
    }

    pub fn moves_with_view(&self) -> bool {
        let is_still = |i: &Item| matches!(i, Item::PushLayer(Layer::Fixed | Layer::Sticky { .. }));
        !self.scene.items.iter().any(is_still)
    }

    pub fn thumb(&self, view: Rect, width: u32, least: u32) -> Option<Rect> {
        let limit = self.limit(view.height);
        if limit <= 0 {
            return None;
        }
        let shown = u64::from(view.height) * u64::from(view.height) / u64::from(self.scene.height);
        let length = (shown as u32).max(least).min(view.height);
        let travel = u64::from(view.height - length) * self.top.max(0) as u64 / limit as u64;
        Some(Rect::new(
            view.right() as i32 - width as i32,
            view.y + travel as i32,
            width,
            length,
        ))
    }
}
