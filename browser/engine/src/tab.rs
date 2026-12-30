use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};

use hxweb_js::Value;
use hxweb_scene::{Scene, Typefaces};
use hxweb_wire::{
    Command, Destination, Failure, Key, Modifiers, PickedFile, Pointer, Referrer, Reply, Report, Request, Response, Url,
};

use crate::atom::QuickMap;
use crate::controls::{self, ControlKind};
use crate::css::{ElementState, Medium};
use crate::dom::{Document, NodeId, ROOT};
use crate::edit::{self, Edited};
use crate::embeds::Embed;
use crate::family::Letter;
use crate::forms::submission;
use crate::motion::{Happening, Slot};
use crate::page::{Home, Page, WorkerJob, next_number};
use crate::paint::Focus;
use crate::resources::decode_data_url;
use crate::script::Effect;
use crate::script::policy::Policy;
use crate::selection::{Caret, Drag, Marking, Selection, word_around};

const STYLE_PATIENCE: Duration = Duration::from_secs(4);
const FIRST_PAUSE: Duration = Duration::from_millis(12);
const SLOWEST: Duration = Duration::from_millis(250);
pub const FRAME: Duration = Duration::from_micros(16_667);
const LOADING_PAUSE: Duration = Duration::from_millis(120);
const MAX_COPIED: usize = 16 << 20;
const USED_TIME: Duration = Duration::from_secs(5);
const MAX_REFRESH: f32 = 3600.0;
const MAX_TEXT: usize = 1 << 20;
const START_SCHEME: &str = "about";
const START_PAGE: &str = include_str!("data/start.html");

const MAX_ANSWERS: usize = 8;
const ANSWERS_ROOM: usize = 4 << 20;

struct Navigation {
    id: u32,
    url: Url,
    is_sent: bool,
}

struct Answer {
    id: u32,
    response: Response,
}

struct Download {
    id: u32,
    name: String,
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Work {
    Nothing,
    Compose,
    Paint,
    Layout,
}

#[derive(Clone, Default)]
pub struct Role {
    pub salt: u32,
    pub ancestors: Vec<Url>,
    pub is_worker: bool,
    pub has_scripts: bool,
    pub has_popups: bool,
    pub has_forms: bool,
}

pub struct Tab {
    is_answering: bool,
    pub(crate) role: Role,
    pub(crate) home: Home,
    pub(crate) embeds: Vec<Embed>,
    pub(crate) synced: u64,
    pub(crate) scene: Scene,
    pub(crate) within: Option<u32>,
    pub(crate) held: Option<u32>,
    pub(crate) typing_in: Option<u32>,
    used: Option<Instant>,
    popup_for: Option<Instant>,
    pub(crate) fonts: &'static Typefaces<'static>,
    pub(crate) medium: Medium,
    pub(crate) page: Option<Page>,
    navigation: Option<Navigation>,
    answers: Vec<Answer>,
    refresh: Option<(Instant, Url)>,
    pub(crate) reports: Vec<Report>,
    requests: Vec<Request>,
    pub(crate) top: i32,
    offsets: QuickMap<u32, i32>,
    pub(crate) pointer: Option<(i32, i32)>,
    is_held: bool,
    marking: Marking,
    work: Work,
    due: Instant,
    committed: Instant,
    loading: bool,
    shown: bool,
    pub(crate) choosing: Option<NodeId>,
    downloads: Vec<Download>,
    link: Option<String>,
    over_text: bool,
    rest: Instant,
    pace: Instant,
    title: String,
    typed: Option<(NodeId, String)>,
}

fn escaped(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('"', "&quot;")
}

fn explain(failure: Failure) -> &'static str {
    match failure {
        Failure::BadUrl => "This address is not valid.",
        Failure::Blocked => "The request was blocked for safety.",
        Failure::NoSuchHost => "This site cannot be found. Check the address and the network.",
        Failure::Unreachable => "The site does not answer.",
        Failure::Insecure => "The connection is not secure: the identity of the site could not be confirmed.",
        Failure::BadReply => "The site sent an answer that cannot be understood.",
        Failure::TooLarge => "The answer is too large.",
        Failure::Redirects => "The site redirects too many times.",
    }
}

fn failure_page(url: &str, failure: Failure, detail: &str) -> String {
    format!(
        "<!DOCTYPE html><title>Page not opened</title><style>body{{font-family:sans-serif;max-width:34rem;\
         margin:15vh auto;color:#333;background:#f7f7f7}}h1{{font-size:1.4rem}}small{{color:#777}}\
         @media(prefers-color-scheme:dark){{body{{color:#e2e2de;background:#1e1e1e}}}}</style>\
         <h1>Page not opened</h1><p>{}<p><b>{}</b><p><small>{}</small>",
        explain(failure),
        escaped(url),
        escaped(detail)
    )
}

fn searchable(mut url: Url) -> Url {
    let is_search = matches!(url.host.as_str(), "duckduckgo.com" | "www.duckduckgo.com")
        && matches!(url.path.as_str(), "/" | "")
        && url
            .query
            .as_ref()
            .is_some_and(|q| q.split('&').any(|p| p.starts_with("q=")));
    if is_search {
        url.host = "html.duckduckgo.com".into();
        url.path = "/html/".into();
    }
    url
}

impl Tab {
    pub fn new(fonts: &'static Typefaces<'static>, now: Instant) -> Self {
        Self {
            is_answering: false,
            role: Role {
                has_scripts: true,
                has_popups: true,
                has_forms: true,
                ..Role::default()
            },
            home: Home::new(),
            embeds: Vec::new(),
            synced: u64::MAX,
            scene: Scene::default(),
            within: None,
            held: None,
            typing_in: None,
            used: None,
            popup_for: None,
            fonts,
            medium: Medium {
                width: 1024.0,
                height: 700.0,
                dark: false,
            },
            page: None,
            navigation: None,
            answers: Vec::new(),
            refresh: None,
            reports: Vec::new(),
            requests: Vec::new(),
            top: 0,
            offsets: QuickMap::default(),
            pointer: None,
            is_held: false,
            marking: Marking::default(),
            work: Work::Nothing,
            due: now,
            committed: now,
            loading: false,
            shown: false,
            choosing: None,
            downloads: Vec::new(),
            link: None,
            over_text: false,
            rest: now,
            pace: now,
            title: String::new(),
            typed: None,
        }
    }

    pub fn page(&self) -> Option<&Page> {
        self.page.as_ref()
    }

    pub fn take_reports(&mut self) -> Vec<Report> {
        std::mem::take(&mut self.reports)
    }

    pub fn take_requests(&mut self) -> Vec<Request> {
        if let Some(page) = &mut self.page {
            self.requests.extend(page.take_requests());
        }
        let page = self.page.as_ref();
        let is_local = |r: &Request| r.url.starts_with("blob:") || page.is_some_and(|p| p.forbids(r));
        let (local, rest) = std::mem::take(&mut self.requests).into_iter().partition(is_local);
        self.requests = rest;
        let local: Vec<Request> = local;
        for request in local {
            if let Some(reply) = self.page.as_ref().map(|p| p.answer_locally(&request)) {
                self.take_reply(reply);
            }
        }
        let mut requests = std::mem::take(&mut self.requests);
        requests.extend(self.embeds.iter_mut().flat_map(|e| e.tab.take_requests()));
        if let Some(top) = self.role.ancestors.last() {
            requests.iter_mut().for_each(|r| r.top = Some(top.to_string()));
        }
        requests
    }

    pub fn deadline(&self) -> Option<Instant> {
        let work = (self.work != Work::Nothing && !self.is_resting()).then_some(self.due);
        let refresh = self.refresh.as_ref().map(|r| r.0);
        let script = self.page.as_ref().and_then(Page::script_deadline);
        let embeds = self.embeds.iter().filter_map(|e| e.tab.deadline());
        let motion = self.motion_deadline();
        let all = work.into_iter().chain(refresh).chain(script);
        all.chain(motion).chain(embeds).min()
    }

    fn is_resting(&self) -> bool {
        self.shown && !self.loading && self.home.is_hidden.get()
    }

    fn motion_deadline(&self) -> Option<Instant> {
        if self.home.is_hidden.get() {
            return None;
        }
        let page = self.page.as_ref().filter(|_| self.shown && !self.role.is_worker)?;
        page.motion_deadline().map(|d| d.max(self.pace))
    }

    fn beat(&mut self, now: Instant) {
        let Some(page) = &mut self.page else {
            return;
        };
        self.pace = now + FRAME;
        let work = page.tick(self.top as f32);
        let news = page.take_happenings();
        if work > self.work {
            self.need(work, now);
        }
        news.into_iter().for_each(|own| self.tell(own));
    }

    fn tell(&mut self, own: Happening) {
        let named = match own.kind.starts_with("transition") {
            true => "propertyName",
            false => "animationName",
        };
        let pseudo = match own.slot {
            Slot::Own => "",
            Slot::Before => "::before",
            Slot::After => "::after",
        };
        let details = [
            (named, own.name.as_str().into()),
            ("elapsedTime", own.elapsed.into()),
            ("pseudoElement", pseudo.into()),
        ];
        self.fire_heard(Some(own.node), own.kind, &details);
    }

    pub(crate) fn need(&mut self, work: Work, at: Instant) {
        self.due = if self.work == Work::Nothing {
            at
        } else {
            self.due.min(at)
        };
        self.work = self.work.max(work);
    }

    pub fn advance(&mut self, now: Instant) {
        for index in 0..self.embeds.len() {
            self.embeds[index].tab.advance(now);
            self.gather(index);
        }
        self.step(now);
        self.deliver();
    }

    fn step(&mut self, now: Instant) {
        if std::mem::take(&mut self.is_answering) && self.work != Work::Nothing {
            return self.present(now);
        }
        if self.refresh.as_ref().is_some_and(|r| r.0 <= now)
            && let Some((_, url)) = self.refresh.take()
        {
            self.open(url, false);
        }
        if self.page.as_mut().is_some_and(|p| p.run_frame(now)) {
            if self.page.as_ref().is_some_and(Page::is_stale) {
                self.need(Work::Layout, self.rest);
            }
            self.absorb();
        }
        if let Some(page) = self
            .page
            .as_mut()
            .filter(|p| p.script_deadline().is_some_and(|d| d <= now))
        {
            page.run_scripts(now);
            self.absorb();
        }
        let now = now.max(Instant::now());
        if self.motion_deadline().is_some_and(|d| d <= now) {
            self.beat(now);
        }
        if self.work != Work::Nothing && !self.is_resting() && self.due <= now {
            self.present(now);
        }
    }

    pub(crate) fn absorb(&mut self) {
        let Some(page) = &mut self.page else {
            return;
        };
        let effects = page
            .web
            .as_mut()
            .map(|w| std::mem::take(&mut w.effects))
            .unwrap_or_default();
        if page.is_stale() && page.web.is_some() && !self.role.is_worker {
            let title = page.title();
            if title != self.title {
                self.title.clone_from(&title);
                self.reports.push(Report::Title(title));
            }
            self.need(Work::Layout, (Instant::now() + FRAME).max(self.rest));
        }
        for effect in effects {
            self.obey(effect);
        }
        self.sync_embeds();
        if let Some(page) = &mut self.page {
            page.sync_films();
        }
        self.send_orders();
        self.settle_loading();
    }

    fn obey(&mut self, effect: Effect) {
        match effect {
            Effect::Navigate(url) => self.navigate(url, false),
            Effect::Jump(old, url) => self.jump(&old, &url),
            Effect::Reload => {
                if let Some(url) = self.page.as_ref().map(|p| p.url.clone()) {
                    self.open(url, true);
                }
            }
            Effect::Address(url, true) => self.reports.push(Report::Committed {
                url: url.to_string(),
                same_document: true,
            }),
            Effect::Address(url, false) => self.reports.push(Report::Renamed(url.to_string())),
            Effect::Scroll(top) if self.top == top as i32 => {}
            Effect::Scroll(top) => {
                self.top = top as i32;
                self.reports.push(Report::ScrollTo(self.top));
            }
            Effect::ScrollBox(node, offset) => {
                let id = node.0 ^ self.role.salt;
                self.offsets.insert(id, offset);
                self.reports.push(Report::ScrollPart(id, offset));
            }
            Effect::Focus(node) => {
                let page = self.page.as_ref();
                let node = node.filter(|n| page.is_some_and(|p| p.is_control(*n) == Some(*n)));
                if self.page.as_ref().is_some_and(|p| p.focus.map(|f| f.node) != node) {
                    self.focus(node, usize::MAX >> 1);
                }
            }
            Effect::Mark(node, ends) => self.mark_units(node, ends),
            Effect::Copy(_) if !self.is_used() => {}
            Effect::Copy(None) => self.copy(false),
            Effect::Copy(Some(text)) if text.len() <= MAX_COPIED => self.reports.push(Report::Copied(text)),
            Effect::Copy(Some(_)) => {}
            Effect::Submit(form, button) => self.send_form(form, button),
            Effect::Go(window, url) => {
                let is_child = self.home.kin.borrow().parent(window) == Some(self.home.window);
                if is_child || self.is_used() {
                    self.home.kin.borrow_mut().post(Letter::Go { to: window, url });
                }
            }
            Effect::Activate(node) => self.perform(node, Modifiers::default()),
            Effect::Work(job) => self.start_worker(job),
            Effect::Unwork(window) => self.stop_worker(window),
            Effect::OpenTab(url) if self.is_used() && self.role.has_popups && self.popup_for != self.used => {
                self.popup_for = self.used;
                self.reports.push(Report::OpenTab(url.to_string()));
            }
            Effect::OpenTab(_) => {}
            Effect::Log(text) => self.reports.push(Report::Log(text)),
        }
    }

    fn mark_units(&mut self, node: NodeId, (start, end): (usize, usize)) {
        let Some(page) = &mut self.page else {
            return;
        };
        let Some(focus) = page.focus.as_mut().filter(|f| f.node == node) else {
            return;
        };
        let value = controls::value(&page.document, node);
        let (anchor, caret) = (edit::letters_before(&value, start), edit::letters_before(&value, end));
        if (focus.anchor, focus.caret) != (anchor, caret) {
            (focus.anchor, focus.caret) = (anchor, caret);
            page.selection = None;
            self.need(Work::Paint, Instant::now());
        }
    }

    fn is_used(&self) -> bool {
        self.used.is_some_and(|u| u.elapsed() < USED_TIME)
    }

    pub(crate) fn blur(&mut self) {
        if self.page.as_ref().is_some_and(|p| p.focus.is_some()) {
            self.focus(None, 0);
        }
    }

    fn take_offsets(&mut self, offsets: Vec<(u32, i32)>) -> Vec<NodeId> {
        let before = std::mem::replace(&mut self.offsets, offsets.iter().copied().collect());
        let Some(page) = &mut self.page else {
            return Vec::new();
        };
        let mut moved = Vec::new();
        for (id, offset) in offsets {
            let (node, from) = (NodeId(id ^ self.role.salt), before.get(&id).copied().unwrap_or(0));
            if from == offset || !page.document.holds_element(node) {
                continue;
            }
            let rest = page.snapped(node, from, offset, true);
            if rest != offset {
                self.offsets.insert(id, rest);
                self.reports.push(Report::ScrollPart(id, rest));
            }
            if let Some(web) = &mut page.web {
                web.scrolled.insert(node, rest);
            }
            moved.push(node);
        }
        moved
    }

    pub(crate) fn offset(&self, id: u32) -> i32 {
        self.offsets.get(&(id ^ self.role.salt)).copied().unwrap_or(0)
    }

    pub(crate) fn fire(&mut self, node: Option<NodeId>, kind: &str, details: &[(&str, Value)]) -> bool {
        let Some(page) = self.page.as_mut().filter(|p| p.machine.is_some()) else {
            return true;
        };
        let allowed = page.fire(node, kind, details);
        self.absorb();
        allowed
    }

    fn fire_heard(&mut self, node: Option<NodeId>, kind: &str, details: &[(&str, Value)]) -> bool {
        let is_heard = self.page.as_ref().is_some_and(|p| p.listens(kind));
        !is_heard || self.fire(node, kind, details)
    }

    fn mouse(&self, (x, y): (i32, i32), modifiers: Modifiers) -> [(&'static str, Value); 12] {
        let (x, y, top) = (f64::from(x), f64::from(y), f64::from(self.top));
        [
            ("clientX", x.into()),
            ("clientY", y.into()),
            ("pageX", x.into()),
            ("pageY", (y + top).into()),
            ("ctrlKey", modifiers.control.into()),
            ("shiftKey", modifiers.shift.into()),
            ("altKey", modifiers.alt.into()),
            ("screenX", x.into()),
            ("screenY", y.into()),
            ("buttons", f64::from(u8::from(self.is_held)).into()),
            ("button", 0.0.into()),
            ("detail", 1.0.into()),
        ]
    }

    fn present(&mut self, now: Instant) {
        let Some(page) = self.page.as_mut().filter(|_| !self.role.is_worker) else {
            self.work = Work::Nothing;
            return;
        };
        let patience = self.committed + STYLE_PATIENCE;
        if page.is_waiting_for_styles() && now < patience && !self.shown {
            self.due = patience;
            return;
        }
        match std::mem::replace(&mut self.work, Work::Nothing) {
            Work::Layout => page.update(),
            Work::Paint if page.frames.is_empty() => page.update(),
            Work::Paint => page.repaint(),
            Work::Compose | Work::Nothing => {
                self.compose();
                self.rest = Instant::now() + now.elapsed();
                return;
            }
        }
        let shown = page.show();
        self.reports.extend(shown.drawn.into_iter().map(Report::Drawn));
        for (image, bitmap) in shown.bitmaps {
            self.reports.push(Report::Bitmap {
                image,
                width: bitmap.width,
                height: bitmap.height,
                opaque: bitmap.is_opaque(),
                pixels: bitmap.pixels,
            });
        }
        self.keep_scene(shown.scene);
        self.send_orders();
        self.fit_embeds();
        self.compose();
        if self.work == Work::Compose {
            self.work = Work::Nothing;
        }
        self.reports.extend(shown.forget.into_iter().map(Report::Forget));
        if !self.shown {
            self.shown = true;
            let place = self.page.as_ref().and_then(|p| p.anchor(p.url.fragment.as_deref()?));
            self.reports.extend(place.map(|y| Report::ScrollTo(y as i32)));
        }
        self.settle_loading();
        let cost = now.elapsed();
        self.rest = Instant::now() + if cost > FRAME { cost / 2 } else { Duration::ZERO };
        self.pace = now + (cost * 5 / 4).clamp(FRAME, SLOWEST);
        self.due = self.rest;
    }

    fn settle_loading(&mut self) {
        let Some(page) = &self.page else {
            return;
        };
        if !self.loading || self.navigation.is_some() {
            return;
        }
        self.reports.push(Report::Progress {
            done: page.done,
            total: page.total,
        });
        if !page.is_loading() && self.work == Work::Nothing && self.shown {
            self.loading = false;
            self.reports.push(Report::Finished);
        }
    }

    pub fn open(&mut self, url: Url, fresh: bool) {
        self.request(url, fresh, |_| {});
    }

    fn request(&mut self, url: Url, fresh: bool, adjust: impl FnOnce(&mut Request)) {
        let url = searchable(url);
        if url.scheme == START_SCHEME {
            return self.commit(Page::new(url, START_PAGE, self.medium, self.fonts, false));
        }
        if !url.is_web() {
            return self.fail(
                &url.to_string(),
                Failure::BadUrl,
                "Only http and https pages can be opened",
            );
        }
        let from = self.page.as_ref().map(|p| p.url.to_string());
        let destination = match self.role.ancestors.is_empty() {
            true => Destination::Document,
            false => Destination::Frame,
        };
        let from = from.or_else(|| self.role.ancestors.first().map(Url::to_string));
        let mut request = Request::get(next_number(), destination, url.to_string(), from);
        request.fresh = fresh;
        request.referrer = self.page.as_ref().and_then(|p| p.referrer).unwrap_or_default();
        adjust(&mut request);
        self.refresh = None;
        self.loading = true;
        self.reports.push(Report::Started(url.to_string()));
        self.navigation = Some(Navigation {
            id: request.id,
            url,
            is_sent: request.method != "GET",
        });
        self.requests.push(request);
    }

    pub(crate) fn begin_worker(&mut self, own: &Url, job: WorkerJob) {
        let url = if job.url.is_web() { &job.url } else { own };
        let mut page = Page::new(url.clone(), "", self.medium, self.fonts, true);
        page.home = self.home.clone();
        page.job = Some(job);
        page.begin_worker();
        self.page = Some(page);
        self.shown = true;
    }

    pub(crate) fn open_markup(&mut self, base: Url, markup: &str, policy: Option<Policy>) {
        let response = Response {
            status: 200,
            url: base.to_string(),
            headers: vec![("Content-Type".into(), "text/html; charset=utf-8".into())],
            cookies: None,
            body: markup.into(),
        };
        let home = Home {
            inherited: policy,
            ..self.home.clone()
        };
        let home = (self.role.has_scripts && self.home.allowed.get().scripts).then_some(home);
        if let Some(page) = Page::from_response(&response, self.medium, self.fonts, home) {
            self.commit(page);
        }
    }

    fn fail(&mut self, url: &str, failure: Failure, detail: &str) {
        let place = Url::parse(url).or_else(|| Url::parse("https://invalid/"));
        if let Some(place) = place {
            let html = failure_page(url, failure, detail);
            self.commit(Page::new(place, &html, self.medium, self.fonts, false));
            self.reports.push(Report::Failed);
        }
    }

    fn close_films(&mut self) {
        if let Some(old) = &mut self.page {
            old.resources.reels.close_all();
            old.resources.surfaces.close_all();
        }
        self.send_orders();
    }

    fn commit(&mut self, mut page: Page) {
        page.allowed = self.home.allowed.get();
        let now = Instant::now();
        self.reports.push(Report::Committed {
            url: page.url.to_string(),
            same_document: false,
        });
        self.title = page.title();
        self.typed = None;
        self.reports.push(Report::Title(self.title.clone()));
        self.reports.push(Report::Editing(false));
        self.navigation = None;
        self.choosing = None;
        self.top = 0;
        self.offsets.clear();
        self.shown = false;
        self.loading = true;
        self.committed = now;
        self.refresh = refresh_of(&page).map(|(wait, url)| (now + wait, url));
        let first = page.autofocus();
        self.close_films();
        self.page = Some(page);
        self.synced = u64::MAX;
        self.work = Work::Nothing;
        if first.is_some() {
            self.focus(first, usize::MAX >> 1);
        }
        self.need(Work::Layout, now + FIRST_PAUSE);
        self.absorb();
    }

    fn owns(&self, id: u32) -> bool {
        self.navigation.as_ref().is_some_and(|n| n.id == id)
            || self.downloads.iter().any(|d| d.id == id)
            || self.page.as_ref().is_some_and(|p| p.owns(id))
            || self.embeds.iter().any(|e| e.tab.owns(id))
    }

    pub fn reply(&mut self, reply: Reply) {
        match self.embeds.iter().position(|e| e.tab.owns(reply.id)) {
            Some(index) => {
                self.embeds[index].tab.reply(reply);
                self.gather(index);
            }
            None => self.take_reply(reply),
        }
        self.deliver();
    }

    fn take_reply(&mut self, reply: Reply) {
        if let Some(index) = self.downloads.iter().position(|d| d.id == reply.id) {
            let download = self.downloads.swap_remove(index);
            return self.saved(download, reply);
        }
        if let Some(navigation) = self.navigation.take_if(|n| n.id == reply.id) {
            return self.arrived(navigation, reply);
        }
        let Some(page) = self.page.as_mut().filter(|p| p.owns(reply.id)) else {
            return;
        };
        let was_waiting = page.is_waiting_for_styles();
        let is_data = !page.is_content(reply.id);
        let affects_layout = page.accept(reply);
        if is_data {
            return self.absorb();
        }
        let is_ready = was_waiting && !page.is_waiting_for_styles();
        let is_last = !page.is_loading();
        let now = Instant::now();
        let work = if affects_layout { Work::Layout } else { Work::Paint };
        let pause = if is_last || is_ready {
            FIRST_PAUSE
        } else {
            LOADING_PAUSE
        };
        if is_ready && !self.shown {
            self.due = now;
        }
        self.need(work, now + pause);
        self.absorb();
    }

    fn arrived(&mut self, navigation: Navigation, reply: Reply) {
        let mut response = match reply.outcome {
            Ok(response) => response,
            Err((failure, detail)) => return self.fail(&navigation.url.to_string(), failure, &detail),
        };
        if response.status == 204 {
            self.loading = false;
            return self.reports.push(Report::Finished);
        }
        if let (Some(fragment), false) = (&navigation.url.fragment, response.url.contains('#')) {
            response.url = format!("{}#{fragment}", response.url);
        }
        let header = response.header("refresh").map(String::from);
        let is_download = response
            .header("content-disposition")
            .is_some_and(|d| d.trim_start().starts_with("attachment"));
        let landed = Url::parse(&response.url);
        let mut home = self.home.clone();
        if let (Some(top), Some(landed)) = (self.role.ancestors.last(), &landed)
            && top.origin() != landed.origin()
        {
            home.partition = top.origin().to_string();
        }
        let home = (self.role.has_scripts && self.home.allowed.get().scripts).then_some(home);
        let page = match is_download {
            true => return self.offer(&navigation.url, response),
            false => Page::from_response(&response, self.medium, self.fonts, home),
        };
        if page.as_ref().is_some_and(|p| !self.may_be_embedded(&response, p)) {
            let detail = "This site does not allow other pages to show it";
            return self.fail(&response.url, Failure::Blocked, detail);
        }
        match page {
            Some(page) => self.commit(page),
            None => return self.offer(&navigation.url, response),
        }
        if navigation.is_sent && self.role.ancestors.is_empty() {
            self.keep_answer(navigation.id, response);
        }
        if let (Some(header), Some(page)) = (header, &self.page) {
            let refresh = parse_refresh(&header, &page.url);
            self.refresh = refresh
                .map(|(wait, url)| (Instant::now() + wait, url))
                .or(self.refresh.take());
        }
    }

    fn keep_answer(&mut self, id: u32, response: Response) {
        self.answers.retain(|a| a.id != id);
        self.answers.push(Answer { id, response });
        let mut room = ANSWERS_ROOM;
        let fitting = self.answers.iter().rev().take_while(|a| {
            let left = room.checked_sub(a.response.body.len());
            room = left.unwrap_or(0);
            left.is_some()
        });
        let extra = self.answers.len() - fitting.take(MAX_ANSWERS).count();
        self.answers.drain(..extra);
        if !self.answers.is_empty() {
            self.reports.push(Report::Kept(id));
        }
    }

    fn recall(&mut self, answer: u32, url: Url) {
        let Some(index) = self.answers.iter().position(|a| a.id == answer) else {
            return self.open(url, false);
        };
        let Answer { id, mut response } = self.answers.remove(index);
        response.url = url.to_string();
        let navigation = Navigation { id, url, is_sent: true };
        self.reports.push(Report::Started(response.url.clone()));
        self.arrived(
            navigation,
            Reply {
                id,
                outcome: Ok(response),
            },
        );
    }

    fn offer(&mut self, asked: &Url, response: Response) {
        let name = attached_name(&response).unwrap_or_else(|| name_in(asked));
        self.loading = false;
        self.reports.push(Report::Save {
            name,
            bytes: response.body,
        });
        self.reports.push(Report::Finished);
    }

    fn may_be_embedded(&self, response: &Response, page: &Page) -> bool {
        if self.role.ancestors.is_empty() {
            return true;
        }
        let policy = page.web.as_ref().map(|w| &w.policy);
        if let Some(policy) = policy.filter(|p| p.has_ancestor_rule()) {
            return policy.allows_ancestors(&self.role.ancestors, &page.url);
        }
        let rule = response.header("x-frame-options").unwrap_or("").to_ascii_lowercase();
        match rule.trim() {
            "deny" => false,
            "sameorigin" => self.role.ancestors.iter().all(|a| a.origin() == page.url.origin()),
            _ => true,
        }
    }

    pub fn heed(&mut self, urgent: Arc<AtomicBool>) {
        self.home.urgent = urgent;
    }

    pub fn command(&mut self, command: Command) {
        let is_input = command.is_input();
        self.act(command);
        self.deliver();
        self.is_answering |= is_input && self.work != Work::Nothing;
    }

    pub(crate) fn act(&mut self, command: Command) {
        let now = Instant::now();
        let is_use = matches!(
            command,
            Command::Key { .. }
                | Command::Pointer {
                    action: Pointer::Press | Pointer::Release,
                    ..
                }
        );
        if is_use {
            self.used = Some(now);
            self.home.used.set(true);
        }
        let is_taken = match &command {
            Command::Pointer { action, x, y, .. } => self.point_inside(*action, (*x, *y), &command),
            Command::Key { .. } | Command::Insert(_) | Command::Copy { .. } | Command::SelectAll => {
                self.type_into_embed(&command)
            }
            _ => false,
        };
        if is_taken {
            return;
        }
        match command {
            Command::Open { url, fresh } => match Url::parse(&url) {
                Some(url) => self.navigate(url, fresh),
                None => self.fail(&url, Failure::BadUrl, ""),
            },
            Command::Recall { answer, url } => match Url::parse(&url) {
                Some(url) => self.recall(answer, url),
                None => self.fail(&url, Failure::BadUrl, ""),
            },
            Command::Resize { width, height, dark } => {
                self.medium = Medium {
                    width: width.max(1) as f32,
                    height: height.max(1) as f32,
                    dark,
                };
                if let Some(page) = &mut self.page {
                    page.resize(self.medium);
                    self.need(Work::Layout, now);
                    self.fire(None, "resize", &[]);
                }
            }
            Command::Pointer {
                action,
                x,
                y,
                modifiers,
            } => self.pointer(action, (x, y), modifiers),
            Command::Key { key, modifiers } => self.key(key, modifiers),
            Command::Insert(text) => self.insert(&text),
            Command::Copy { cut } => self.copy(cut),
            Command::Allow(allowed) => self.home.allowed.set(allowed),
            Command::Files(files) if self.choosing.is_some() => self.choose_files(files),
            Command::Files(files) => {
                self.choose_inside(&Command::Files(files));
            }
            Command::SelectAll => self.select_all(),
            Command::Scrolled { top, offsets } => {
                self.top = top;
                self.scroll_embeds(&offsets);
                let moved = self.take_offsets(offsets);
                if let Some(web) = self.page.as_mut().and_then(|p| p.web.as_mut()) {
                    web.top = top as f32;
                }
                if let Some(place) = self.pointer {
                    self.hover(self.find(place));
                }
                self.fire_heard(Some(ROOT), "scroll", &[("bubbles", true.into())]);
                for node in moved {
                    self.fire_heard(Some(node), "scroll", &[]);
                    self.fire_heard(Some(node), "scrollend", &[]);
                }
            }
            Command::Wheel { x, y, delta, scrolled } => self.wheel((x, y), delta, scrolled),
            Command::Film(notice) => self.notice(notice),
            Command::Visible(is_visible) => self.set_visible(is_visible),
            Command::Stop => {
                self.navigation = None;
                self.refresh = None;
                if let Some(page) = &mut self.page {
                    page.stop();
                }
                self.loading = false;
                self.reports.push(Report::Finished);
            }
        }
    }

    fn navigate(&mut self, url: Url, fresh: bool) {
        let here = self.page.as_ref().map(|p| &p.url);
        let is_jump = !fresh && url.fragment.is_some() && here.is_some_and(|h| h.same_document(&url));
        if !is_jump {
            return self.open(url, fresh);
        }
        let Some(page) = &mut self.page else {
            return;
        };
        let old = std::mem::replace(&mut page.url, url.clone());
        self.jump(&old, &url);
    }

    fn jump(&mut self, old: &Url, url: &Url) {
        let Some(page) = &mut self.page else {
            return;
        };
        let fragment = url.fragment.clone().unwrap_or_default();
        self.reports.push(Report::Committed {
            url: url.to_string(),
            same_document: true,
        });
        page.moved(&old.to_string(), &url.to_string());
        let target = page.document.by_id(&fragment);
        let state = ElementState { target, ..page.state };
        let restyles = page.hover_changes(state);
        self.reports
            .extend(page.anchor(&fragment).map(|y| Report::ScrollTo(y as i32)));
        if restyles {
            self.need(Work::Layout, Instant::now());
        }
        self.absorb();
    }

    pub(crate) fn find(&self, (x, y): (i32, i32)) -> Option<(NodeId, f32, f32)> {
        let offsets = |id: u32| self.offset(id);
        let page = self.page.as_ref()?;
        page.painted.find(x as f32, y as f32, self.top, &offsets)
    }

    fn restate(&mut self, change: impl FnOnce(&mut ElementState)) {
        let Some(page) = &mut self.page else {
            return;
        };
        let mut state = page.state;
        change(&mut state);
        if page.hover_changes(state) {
            self.need(Work::Layout, Instant::now());
        }
    }

    fn hover(&mut self, found: Option<(NodeId, f32, f32)>) {
        let node = found.map(|f| f.0);
        let before = self.page.as_ref().and_then(|p| p.state.hovered);
        if before != node {
            self.crossed(before, node);
        }
        self.restate(|s| s.hovered = node);
        let Some(page) = &self.page else {
            return;
        };
        let link = node.and_then(|n| page.link_of(n)).map(|l| l.1.to_string());
        let control = node
            .and_then(|n| page.is_control(n))
            .and_then(|c| page.document.element(c));
        let text = control.is_some_and(controls::is_editable);
        if (&link, text) != (&self.link, self.over_text) {
            self.link.clone_from(&link);
            self.over_text = text;
            self.reports.push(Report::Hover { link, text });
        }
    }

    fn crossed(&mut self, before: Option<NodeId>, node: Option<NodeId>) {
        let details = self.mouse(self.pointer.unwrap_or_default(), Modifiers::default());
        let lineage = |tab: &Self, node: Option<NodeId>| -> Vec<NodeId> {
            let page = tab.page.as_ref();
            page.zip(node)
                .map(|(p, n)| p.document.flat_ancestors(n).collect())
                .unwrap_or_default()
        };
        let (old, new) = (lineage(self, before), lineage(self, node));
        if before.is_some() {
            self.fire_heard(before, "pointerout", &details);
            self.fire_heard(before, "mouseout", &details);
        }
        for left in old.iter().filter(|n| !new.contains(n)) {
            self.fire_heard(Some(*left), "pointerleave", &details);
            self.fire_heard(Some(*left), "mouseleave", &details);
        }
        if node.is_some() {
            self.fire_heard(node, "pointerover", &details);
            self.fire_heard(node, "mouseover", &details);
        }
        for entered in new.iter().rev().filter(|n| !old.contains(n)) {
            self.fire_heard(Some(*entered), "pointerenter", &details);
            self.fire_heard(Some(*entered), "mouseenter", &details);
        }
    }

    fn context_menu(&mut self, found: Option<(NodeId, f32, f32)>, place: (i32, i32), modifiers: Modifiers) {
        let node = found.map(|f| f.0);
        self.hover(found);
        let mut details = self.mouse(place, modifiers);
        for (name, value) in &mut details {
            match *name {
                "button" => *value = 2.0.into(),
                "buttons" => *value = 2.0.into(),
                _ => {}
            }
        }
        self.fire_heard(node, "pointerdown", &details);
        self.fire_heard(node, "mousedown", &details);
        if self.fire(node, "contextmenu", &details) {
            self.reports.push(Report::Menu);
        }
        for kind in ["pointerup", "mouseup"] {
            self.fire_heard(node, kind, &details);
        }
    }

    fn wheel(&mut self, place: (i32, i32), delta: i32, scrolled: bool) {
        let mut details = self.mouse(place, Modifiers::default()).to_vec();
        details.extend([
            ("deltaX", 0.0.into()),
            ("deltaY", f64::from(delta).into()),
            ("deltaMode", 0.0.into()),
        ]);
        let node = self.find(place).map(|f| f.0);
        let prevented = !self.fire_heard(node, "wheel", &details);
        if prevented == scrolled {
            self.reports.push(Report::HoldsWheel(prevented));
        }
        if !prevented && !scrolled {
            let (x, y) = place;
            self.reports.push(Report::Unwheeled { x, y, delta });
        }
    }

    fn pointer(&mut self, action: Pointer, place: (i32, i32), modifiers: Modifiers) {
        self.pointer = (action != Pointer::Leave).then_some(place);
        let found = self.pointer.and_then(|p| self.find(p));
        match action {
            Pointer::Context => self.context_menu(found, place, modifiers),
            Pointer::Move | Pointer::Leave => {
                self.hover(found);
                let details = self.mouse(place, modifiers);
                let node = self.captured().or(found.map(|f| f.0));
                for kind in ["pointermove", "mousemove"] {
                    self.fire_heard(node, kind, &details);
                }
                if self.is_held && action == Pointer::Move {
                    self.drag_selection(place);
                }
            }
            Pointer::Press => {
                self.is_held = true;
                let details = self.mouse(place, modifiers);
                let node = found.map(|f| f.0);
                self.release_capture();
                self.fire_heard(node, "pointerdown", &details);
                if self.fire_heard(node, "mousedown", &details) {
                    self.press(found, place, modifiers);
                } else {
                    self.restate(|s| s.pressed = node);
                }
            }
            Pointer::Release => {
                self.is_held = false;
                let details = self.mouse(place, modifiers);
                let released = self.captured().or(found.map(|f| f.0));
                for kind in ["pointerup", "mouseup"] {
                    self.fire_heard(released, kind, &details);
                }
                self.release_capture();
                let pressed = self.page.as_ref().and_then(|p| p.state.pressed);
                let pressed = pressed.filter(|_| !self.marking.has_dragged);
                self.marking.drag = None;
                self.restate(|s| s.pressed = None);
                if let (Some(pressed), Some(released), Some(page)) = (pressed, released, &self.page) {
                    let common = page
                        .document
                        .flat_ancestors(pressed)
                        .find(|a| page.document.flat_contains(*a, released));
                    if let Some(node) = common {
                        self.click(node, modifiers);
                    }
                }
            }
        }
    }

    fn captured(&self) -> Option<NodeId> {
        self.page.as_ref()?.web.as_ref()?.captured
    }

    fn release_capture(&mut self) {
        let Some(web) = self.page.as_mut().and_then(|p| p.web.as_mut()) else {
            return;
        };
        if let Some(node) = web.captured.take() {
            self.fire_heard(Some(node), "lostpointercapture", &[("bubbles", true.into())]);
        }
    }

    fn press(&mut self, found: Option<(NodeId, f32, f32)>, place: (i32, i32), modifiers: Modifiers) {
        let clicks = self.marking.press(Instant::now(), place);
        let Some(page) = &mut self.page else {
            return;
        };
        let node = found.map(|f| f.0);
        let popup = page.focus.filter(|f| f.popup);
        if let Some(focus) = popup {
            if let Some(option) = node.filter(|n| page.document.is(*n, "option")) {
                return self.choose(focus.node, option);
            }
            page.focus = Some(Focus { popup: false, ..focus });
            let is_same = node.is_some_and(|n| page.document.contains(focus.node, n));
            self.need(Work::Paint, Instant::now());
            if is_same {
                return;
            }
        }
        self.restate(|s| s.pressed = node);
        let Some(page) = &self.page else {
            return;
        };
        let control = node.and_then(|n| page.is_control(n));
        let control = control.filter(|c| !page.document.element(*c).is_some_and(|e| e.has("disabled")));
        let caret = match (control, found) {
            (Some(control), Some((_, x, y))) => page.caret_at(control, x, y),
            _ => 0,
        };
        let held = self.page.as_ref().and_then(|p| p.focus);
        self.focus(control, caret);
        match control.filter(|c| self.page.as_ref().is_some_and(|p| p.is_editable(*c))) {
            Some(control) => {
                let kept = held.filter(|f| f.node == control && modifiers.shift).map(|f| f.anchor);
                self.mark_typed(control, caret, kept, clicks);
            }
            None => {
                let at = control.is_none().then(|| self.caret_near(place)).flatten();
                self.mark_page(at, modifiers.shift, clicks);
            }
        }
        let is_select = control.is_some_and(|c| self.kind(c) == Some(ControlKind::Select));
        if let Some(focus) = self.page.as_mut().and_then(|p| p.focus.as_mut()).filter(|_| is_select) {
            focus.popup = true;
        }
    }

    fn caret_near(&self, place: (i32, i32)) -> Option<Caret> {
        let offsets = |id: u32| self.offset(id);
        self.page.as_ref()?.caret_near(place, self.top, &offsets)
    }

    fn mark_page(&mut self, at: Option<Caret>, extends: bool, clicks: u8) {
        let Some(page) = &mut self.page else {
            return;
        };
        let before = page.selection;
        page.selection = at.and_then(|caret| match (clicks, before.filter(|_| extends)) {
            (1, Some(held)) => Some(Selection { focus: caret, ..held }),
            (1, None) => Some(Selection {
                anchor: caret,
                focus: caret,
            }),
            (2, _) => page.word_at(caret),
            _ => page.block_at(caret),
        });
        self.marking.drag = page.selection.map(|_| Drag::Page);
        let is_seen = |s: Option<Selection>| s.is_some_and(|s| !s.is_empty());
        if is_seen(before) || is_seen(page.selection) {
            self.need(Work::Paint, Instant::now());
        }
    }

    fn mark_typed(&mut self, control: NodeId, caret: usize, kept: Option<usize>, clicks: u8) {
        let Some(page) = &mut self.page else {
            return;
        };
        page.selection = None;
        let value = controls::value(&page.document, control);
        let (anchor, caret) = match clicks {
            1 => (kept.unwrap_or(caret), caret),
            2 => {
                let byte = value.char_indices().nth(caret).map_or(value.len(), |(i, _)| i);
                let (start, end) = word_around(&value, byte);
                (value[..start].chars().count(), value[..end].chars().count())
            }
            _ => (0, value.chars().count()),
        };
        if let Some(focus) = &mut page.focus {
            (focus.anchor, focus.caret) = (anchor, caret);
        }
        self.marking.drag = Some(Drag::Typed(control));
        self.need(Work::Paint, Instant::now());
    }

    fn drag_selection(&mut self, place: (i32, i32)) {
        if !self.marking.moves_to(place) {
            return;
        }
        match self.marking.drag {
            Some(Drag::Page) => {
                let Some(caret) = self.caret_near(place) else {
                    return;
                };
                if let Some(selection) = self.page.as_mut().and_then(|p| p.selection.as_mut())
                    && selection.focus != caret
                {
                    selection.focus = caret;
                    self.need(Work::Paint, Instant::now());
                }
                let beyond = place.1.min(0) + (place.1 - self.medium.height as i32).max(0);
                if beyond != 0 {
                    self.reports.push(Report::ScrollTo((self.top + beyond).max(0)));
                }
            }
            Some(Drag::Typed(control)) => {
                let found = self.find(place).filter(|f| f.0 == control);
                let Some(page) = &mut self.page else {
                    return;
                };
                if let Some((_, x, y)) = found {
                    let caret = page.caret_at(control, x, y);
                    if let Some(focus) = page.focus.as_mut().filter(|f| f.node == control && f.caret != caret) {
                        focus.caret = caret;
                        self.need(Work::Paint, Instant::now());
                    }
                }
            }
            None => {}
        }
    }

    fn select_all(&mut self) {
        if let Some((node, _, value, _)) = self.editing() {
            let end = value.chars().count();
            self.mark_typed(node, end, Some(0), 1);
            self.marking.drag = None;
            return;
        }
        if let Some(page) = &mut self.page {
            page.selection = page.everything();
            self.need(Work::Paint, Instant::now());
        }
    }

    fn copy(&mut self, cut: bool) {
        let typed = self.editing().and_then(|(node, caret, value, _)| {
            let anchor = self.page.as_ref()?.focus?.anchor;
            (anchor != caret).then_some((node, caret, anchor, value))
        });
        let text = match typed {
            Some((node, caret, anchor, value)) => {
                let element = self.page.as_ref().and_then(|p| p.document.element(node));
                if element.is_some_and(|e| e.get("type") == Some("password")) {
                    return;
                }
                let text = String::from(edit::between(&value, anchor, caret));
                if cut {
                    self.edited(node, edit::erase(&value, anchor, caret));
                }
                text
            }
            None => self.page.as_ref().map_or_else(String::new, Page::selected_text),
        };
        if !text.is_empty() {
            self.reports.push(Report::Copied(text));
        }
    }

    fn kind(&self, node: NodeId) -> Option<ControlKind> {
        controls::kind_of(self.page.as_ref()?.document.element(node)?)
    }

    fn focus(&mut self, node: Option<NodeId>, caret: usize) {
        let before = self.page.as_ref().and_then(|p| p.focus).map(|f| f.node);
        self.settle_typing(node);
        let Some(page) = &mut self.page else {
            return;
        };
        page.focus = node.map(|node| Focus {
            node,
            caret,
            anchor: caret,
            popup: false,
        });
        let editing = node
            .and_then(|n| page.document.element(n))
            .is_some_and(controls::is_editable);
        self.reports.push(Report::Editing(editing));
        self.restate(|s| s.focused = node);
        self.need(Work::Paint, Instant::now());
        if before == node {
            return;
        }
        for (node, kinds) in [(before, ["blur", "focusout"]), (node, ["focus", "focusin"])] {
            for kind in kinds.into_iter().filter(|_| node.is_some()) {
                self.fire(node, kind, &[]);
            }
        }
    }

    fn settle_typing(&mut self, next: Option<NodeId>) {
        let Some((node, before)) = self.typed.take_if(|t| Some(t.0) != next) else {
            return;
        };
        if self
            .page
            .as_ref()
            .is_some_and(|p| controls::value(&p.document, node) != before)
        {
            self.fire(Some(node), "change", &[]);
        }
    }

    fn choose(&mut self, select: NodeId, option: NodeId) {
        if let Some(page) = &mut self.page {
            for other in controls::options(&page.document, select) {
                if let Some(element) = page.document.element_mut(other) {
                    match other == option {
                        true => element.set("selected", ""),
                        false => element.remove("selected"),
                    }
                }
            }
            page.focus = page.focus.map(|f| Focus { popup: false, ..f });
            self.need(Work::Layout, Instant::now());
            self.fire(Some(select), "input", &[]);
            self.fire(Some(select), "change", &[]);
        }
    }

    fn click(&mut self, node: NodeId, modifiers: Modifiers) {
        let choice = self.page.as_ref().and_then(|p| p.is_control(node));
        let choice = choice.filter(|c| matches!(self.kind(*c), Some(ControlKind::Check | ControlKind::Radio)));
        let before = self.page.as_mut().zip(choice).map(|(page, node)| {
            let element = page.document.element(node);
            let was_checked = element.is_some_and(controls::is_checked);
            let is_radio = element.and_then(controls::kind_of) == Some(ControlKind::Radio);
            if element.is_some_and(|e| !e.has("disabled")) {
                page.set_checked(node, is_radio || !was_checked);
            }
            (node, was_checked)
        });
        let details = self.mouse(self.pointer.unwrap_or_default(), modifiers);
        let is_allowed = self.fire(Some(node), "click", &details);
        match before {
            Some((node, was_checked)) if !is_allowed => {
                if let Some(page) = &mut self.page {
                    page.set_checked(node, was_checked);
                }
            }
            _ if is_allowed => {
                self.dismiss_popovers(Some(node));
                self.perform(node, modifiers);
            }
            _ => {}
        }
        if choice.is_some() {
            self.need(Work::Layout, Instant::now());
        }
    }

    fn perform(&mut self, node: NodeId, modifiers: Modifiers) {
        let Some(page) = &self.page else {
            return;
        };
        let document = &page.document;
        for at in document.flat_ancestors(node).collect::<Vec<_>>() {
            let Some(element) = document.element(at) else {
                continue;
            };
            if let Some(id) = element.get("popovertarget").filter(|_| is_invoker(document, at)) {
                let action = element
                    .get("popovertargetaction")
                    .unwrap_or("toggle")
                    .to_ascii_lowercase();
                if let Some(target) = document.by_id_within(document.tree_root(at), id) {
                    self.invoke_popover(target, &action);
                }
                return;
            }
            if let Some(kind) = controls::kind_of(element) {
                return if element.has("disabled") {
                } else {
                    self.activate(at, kind)
                };
            }
            match element.tag.as_str() {
                "a" | "area" => {
                    let Some((anchor, url)) = page.link_of(at) else {
                        continue;
                    };
                    if document.attribute(anchor, "download").is_some() {
                        return self.save_link(anchor, url);
                    }
                    let target = document.attribute(anchor, "target").unwrap_or("").to_ascii_lowercase();
                    let (window, kin) = (self.home.window, self.home.kin.clone());
                    let kin = &mut kin.borrow_mut();
                    let other = match target.as_str() {
                        "" | "_self" => Some(window),
                        "_top" => Some(kin.top(window)),
                        "_parent" => Some(kin.parent(window).unwrap_or(window)),
                        name => kin.named(window, name),
                    };
                    match other {
                        _ if modifiers.control => self.reports.push(Report::OpenTab(url.to_string())),
                        Some(other) if other == window => match referrer_of(document, anchor) {
                            Some(policy) if url.fragment.is_none() => {
                                self.request(url, false, |r| r.referrer = policy);
                            }
                            _ => self.navigate(url, false),
                        },
                        Some(other) => kin.post(Letter::Go { to: other, url }),
                        None if self.role.has_popups => self.reports.push(Report::OpenTab(url.to_string())),
                        None => {}
                    }
                    return;
                }
                "video" | "audio" if element.has("controls") => return self.press_film(at),
                "label" => {
                    let named = element
                        .get("for")
                        .and_then(|f| document.by_id_within(document.tree_root(at), f));
                    let is_control = |n: &NodeId| document.element(*n).is_some_and(|e| controls::kind_of(e).is_some());
                    let control = named
                        .or_else(|| document.descendants(at).find(is_control))
                        .filter(is_control);
                    if let Some(control) = control {
                        self.focus(Some(control), usize::MAX >> 1);
                        if let Some(ControlKind::Check | ControlKind::Radio) = self.kind(control) {
                            self.click(control, modifiers);
                        }
                    }
                    return;
                }
                "summary" => {
                    let details = document.parent(at).filter(|p| document.is(*p, "details"));
                    if let Some(details) = details {
                        self.toggle_details(details);
                    }
                    return;
                }
                _ => {}
            }
        }
    }

    fn invoke_popover(&mut self, target: NodeId, action: &str) {
        let Some(element) = self.page.as_ref().and_then(|p| p.document.element(target)) else {
            return;
        };
        let wanted = match action {
            "show" => true,
            "hide" => false,
            _ => !element.control.shown,
        };
        if element.has("popover") {
            self.show_popover(target, wanted);
        }
    }

    fn show_popover(&mut self, popover: NodeId, shown: bool) {
        let Some(element) = self.page.as_mut().and_then(|p| p.document.element_mut(popover)) else {
            return;
        };
        if element.control.shown == shown {
            return;
        }
        element.control.shown = shown;
        let is_popover = element.has("popover");
        let (old, new) = if shown { ("closed", "open") } else { ("open", "closed") };
        let states = [("oldState", Value::from(old)), ("newState", Value::from(new))];
        self.need(Work::Layout, Instant::now());
        if is_popover {
            self.fire(Some(popover), "toggle", &states);
        }
    }

    fn dismiss_popovers(&mut self, clicked: Option<NodeId>) -> bool {
        let Some(page) = &self.page else {
            return false;
        };
        let document = &page.document;
        let keeps = |popover: NodeId| {
            clicked.is_some_and(|node| {
                let invokes = |at: NodeId| {
                    let named = document.attribute(at, "popovertarget");
                    named.is_some() && named == document.attribute(popover, "id")
                };
                document.contains(popover, node) || document.flat_ancestors(node).any(invokes)
            })
        };
        let dismissed: Vec<NodeId> = document
            .descendants(crate::dom::ROOT)
            .filter(|n| {
                document.element(*n).is_some_and(|e| {
                    e.control.shown && e.get("popover").is_some_and(|p| !p.eq_ignore_ascii_case("manual"))
                })
            })
            .filter(|n| !keeps(*n))
            .collect();
        dismissed.iter().for_each(|popover| self.show_popover(*popover, false));
        !dismissed.is_empty()
    }

    fn cancel_modal(&mut self) -> bool {
        let Some(document) = self.page.as_ref().map(|p| &p.document) else {
            return false;
        };
        let top = document
            .descendants(crate::dom::ROOT)
            .filter(|n| document.element(*n).is_some_and(|e| e.is_modal()))
            .last();
        let Some(dialog) = top else {
            return false;
        };
        if self.fire(Some(dialog), "cancel", &[])
            && let Some(element) = self.page.as_mut().and_then(|p| p.document.element_mut(dialog))
        {
            element.control.shown = false;
            element.remove("open");
            self.need(Work::Layout, Instant::now());
            self.fire(Some(dialog), "close", &[]);
        }
        true
    }

    fn toggle_details(&mut self, details: NodeId) {
        if let Some(element) = self.page.as_mut().and_then(|p| p.document.element_mut(details)) {
            match element.has("open") {
                true => element.remove("open"),
                false => element.set("open", ""),
            }
            self.need(Work::Layout, Instant::now());
            self.fire(Some(details), "toggle", &[]);
        }
    }

    fn activate(&mut self, node: NodeId, kind: ControlKind) {
        match kind {
            ControlKind::Check | ControlKind::Radio => {
                self.need(Work::Layout, Instant::now());
                self.fire(Some(node), "input", &[]);
                self.fire(Some(node), "change", &[]);
            }
            ControlKind::File => self.ask_files(node),
            ControlKind::Submit => {
                let form = self.page.as_ref().and_then(|p| controls::form_of(&p.document, node));
                if let Some(form) = form {
                    self.submit(form, Some(node));
                }
            }
            _ => {}
        }
    }

    pub(crate) fn is_choosing(&self) -> bool {
        self.choosing.is_some() || self.embeds.iter().any(|e| e.tab.is_choosing())
    }

    pub(crate) fn forget_choices(&mut self) {
        self.choosing = None;
        self.embeds.iter_mut().for_each(|e| e.tab.forget_choices());
    }

    fn ask_files(&mut self, input: NodeId) {
        let Some(element) = self.page.as_ref().and_then(|p| p.document.element(input)) else {
            return;
        };
        let (multiple, folder) = (element.has("multiple"), element.has("webkitdirectory"));
        self.forget_choices();
        self.choosing = Some(input);
        self.reports.push(Report::Pick { multiple, folder });
    }

    fn choose_files(&mut self, files: Vec<PickedFile>) {
        let Some(input) = self.choosing.take() else {
            return;
        };
        let Some(page) = &mut self.page else {
            return;
        };
        page.set_files(input, files);
        self.need(Work::Layout, Instant::now());
        self.fire(Some(input), "input", &[]);
        self.fire(Some(input), "change", &[]);
    }

    fn save_link(&mut self, anchor: NodeId, url: Url) {
        let Some(page) = &self.page else {
            return;
        };
        let given = page.document.attribute(anchor, "download").unwrap_or("");
        let name = match given.is_empty() {
            true => name_in(&url),
            false => given.to_string(),
        };
        if let Some((_, bytes)) = decode_data_url(&url.to_string()) {
            self.reports.push(Report::Save { name, bytes });
            return;
        }
        let from = Some(page.url.to_string());
        let mut request = Request::get(next_number(), Destination::Data, url.to_string(), from);
        request.referrer = page.referrer.unwrap_or_default();
        self.downloads.push(Download { id: request.id, name });
        self.requests.push(request);
    }

    fn saved(&mut self, download: Download, reply: Reply) {
        match reply.outcome {
            Ok(response) if response.status < 400 => {
                let name = attached_name(&response).unwrap_or(download.name);
                self.reports.push(Report::Save {
                    name,
                    bytes: response.body,
                });
            }
            Ok(response) => self.log_failure(&format!("Download failed with status {}", response.status)),
            Err((_, detail)) => self.log_failure(&format!("Download failed: {detail}")),
        }
    }

    fn log_failure(&mut self, text: &str) {
        self.reports.push(Report::Log(text.to_string()));
    }

    fn submit(&mut self, form: NodeId, submitter: Option<NodeId>) {
        if self.fire(Some(form), "submit", &[]) {
            self.send_form(form, submitter);
        }
    }

    fn send_form(&mut self, form: NodeId, submitter: Option<NodeId>) {
        let Some(page) = &self.page else {
            return;
        };
        if !self.role.has_forms {
            return;
        }
        let Some(ready) = submission(&page.document, &page.resources.base, form, submitter) else {
            return;
        };
        if !page.allows_submission(&ready.url) {
            return;
        }
        self.request(ready.url, false, |request| {
            request.method = ready.method.into();
            request.body = ready.body;
            request.headers.extend(ready.kind.map(|k| ("Content-Type".into(), k)));
        });
    }

    fn editing(&self) -> Option<(NodeId, usize, String, bool)> {
        let page = self.page.as_ref()?;
        let focus = page.focus?;
        let element = page.document.element(focus.node).filter(|e| controls::is_editable(e))?;
        let value = controls::value(&page.document, focus.node);
        let is_area = controls::kind_of(element) == Some(ControlKind::Area);
        Some((focus.node, focus.caret.min(value.chars().count()), value, is_area))
    }

    fn edited(&mut self, node: NodeId, change: Edited) {
        let Some(page) = &mut self.page else {
            return;
        };
        let before = controls::value(&page.document, node);
        page.focus = Some(Focus {
            node,
            caret: change.caret,
            anchor: change.caret,
            popup: false,
        });
        let changed = before != change.text;
        if changed && self.typed.is_none() {
            self.typed = Some((node, before));
        }
        if let Some(element) = page.document.element_mut(node).filter(|_| changed) {
            element.control.value = Some(change.text);
        }
        self.need(if changed { Work::Layout } else { Work::Paint }, Instant::now());
        if changed {
            self.fire(Some(node), "input", &[]);
        }
    }

    fn insert(&mut self, text: &str) {
        let Some((node, caret, value, is_area)) = self.editing() else {
            return;
        };
        let text = if is_area {
            text.replace('\r', "")
        } else {
            text.replace(['\r', '\n'], " ")
        };
        let limit = self
            .page
            .as_ref()
            .and_then(|p| p.document.attribute(node, "maxlength")?.trim().parse().ok());
        let anchor = self.page.as_ref().and_then(|p| p.focus).map_or(caret, |f| f.anchor);
        let Edited { text: value, caret } = edit::erase(&value, anchor, caret);
        self.edited(
            node,
            edit::insert(&value, caret, &text, limit.unwrap_or(MAX_TEXT).min(MAX_TEXT)),
        );
    }

    fn key(&mut self, key: Key, modifiers: Modifiers) {
        let target = self
            .page
            .as_ref()
            .and_then(|p| p.focus.map(|f| f.node).or(p.document.body()));
        let details = key_details(key, modifiers);
        let closed_above = |tab: &mut Self| key == Key::Escape && (tab.dismiss_popovers(None) || tab.cancel_modal());
        if self.fire(target, "keydown", &details) && !closed_above(self) {
            self.press_key(key, modifiers);
        }
        self.fire_heard(target, "keyup", &details);
    }

    fn press_key(&mut self, key: Key, modifiers: Modifiers) {
        let Some(focus) = self.page.as_ref().and_then(|p| p.focus) else {
            return;
        };
        let kind = self.kind(focus.node);
        match (key, kind) {
            (Key::Tab, _) => return self.focus_next(focus.node, modifiers.shift),
            (Key::Escape, _) => return self.focus(None, 0),
            (Key::Up | Key::Down, Some(ControlKind::Select)) => return self.step_select(focus.node, key == Key::Down),
            (Key::Enter | Key::Char(' '), Some(ControlKind::Select)) => {
                if let Some(focus) = self.page.as_mut().and_then(|p| p.focus.as_mut()) {
                    focus.popup = !focus.popup;
                }
                return self.need(Work::Paint, Instant::now());
            }
            (
                Key::Enter | Key::Char(' '),
                Some(ControlKind::Submit | ControlKind::Button | ControlKind::Check | ControlKind::Radio),
            ) => {
                return self.click(focus.node, modifiers);
            }
            _ => {}
        }
        let Some((node, caret, value, is_area)) = self.editing() else {
            return;
        };
        let anchor = focus.anchor.min(value.chars().count());
        match key {
            Key::Backspace | Key::Delete if anchor != caret => {
                self.edited(node, edit::erase(&value, anchor, caret));
            }
            Key::Left | Key::Right if anchor != caret && !modifiers.shift => {
                let caret = if key == Key::Left {
                    anchor.min(caret)
                } else {
                    anchor.max(caret)
                };
                self.edited(node, Edited { text: value, caret });
            }
            Key::Char(c) if !modifiers.control && !modifiers.alt => self.insert(c.encode_utf8(&mut [0; 4])),
            Key::Enter if is_area => self.insert("\n"),
            Key::Enter => {
                self.settle_typing(None);
                let form = self.page.as_ref().and_then(|p| controls::form_of(&p.document, node));
                if let Some(form) = form {
                    let button = self
                        .page
                        .as_ref()
                        .and_then(|p| controls::default_button(&p.document, form));
                    self.submit(form, button);
                }
            }
            _ => {
                if let Some(change) = edit::apply(&value, caret, key, modifiers) {
                    let moved = change.text == value;
                    self.edited(node, change);
                    if let Some(held) = self.page.as_mut().and_then(|p| p.focus.as_mut())
                        && moved
                        && modifiers.shift
                    {
                        held.anchor = anchor;
                    }
                }
            }
        }
    }

    fn step_select(&mut self, select: NodeId, forward: bool) {
        let Some(page) = &self.page else {
            return;
        };
        let popup = page.focus.is_some_and(|f| f.popup);
        let options = controls::options(&page.document, select);
        let chosen = controls::selected_option(&page.document, select);
        let at = options.iter().position(|o| Some(*o) == chosen).unwrap_or(0);
        let next = if forward { at + 1 } else { at.wrapping_sub(1) };
        if let Some(option) = options.get(next) {
            self.choose(select, *option);
            if let Some(focus) = self.page.as_mut().and_then(|p| p.focus.as_mut()) {
                focus.popup = popup;
            }
        }
    }

    fn focus_next(&mut self, from: NodeId, backwards: bool) {
        let Some(page) = &self.page else {
            return;
        };
        let document = &page.document;
        let takes_focus = |n: &NodeId| {
            document.element(*n).is_some_and(|e| {
                let hidden = e.get("type").is_some_and(|t| t.eq_ignore_ascii_case("hidden"));
                controls::kind_of(e).is_some() && !hidden && !e.has("disabled")
            }) && page.bounds(*n).is_some()
        };
        let all: Vec<NodeId> = document
            .composed_descendants(ROOT)
            .into_iter()
            .filter(takes_focus)
            .collect();
        let Some(at) = all.iter().position(|n| *n == from) else {
            return;
        };
        let step = if backwards { all.len() - 1 } else { 1 };
        let next = all[(at + step) % all.len()];
        let bounds = page.bounds(next);
        self.focus(Some(next), usize::MAX >> 1);
        let height = self.medium.height;
        if let Some(b) = bounds.filter(|b| b.y < self.top as f32 || b.bottom() > self.top as f32 + height) {
            self.reports
                .push(Report::ScrollTo((b.y - height / 3.0).max(0.0) as i32));
        }
    }
}

fn referrer_of(document: &Document, anchor: NodeId) -> Option<Referrer> {
    let rel = document.attribute(anchor, "rel").unwrap_or("");
    if rel
        .split_ascii_whitespace()
        .any(|r| r.eq_ignore_ascii_case("noreferrer"))
    {
        return Some(Referrer::NoReferrer);
    }
    document
        .attribute(anchor, "referrerpolicy")
        .and_then(Referrer::last_named)
}

fn is_invoker(document: &Document, node: NodeId) -> bool {
    let Some(element) = document.element(node) else {
        return false;
    };
    match controls::kind_of(element) {
        Some(ControlKind::Submit) => element.tag == "button" && controls::form_of(document, node).is_none(),
        Some(ControlKind::Button) => true,
        _ => false,
    }
}

fn key_details(key: Key, modifiers: Modifiers) -> [(&'static str, Value); 7] {
    let (name, code): (String, u32) = match key {
        Key::Char(' ') => (" ".into(), 32),
        Key::Char(c) => (
            c.into(),
            if c.is_ascii_alphanumeric() {
                u32::from(c.to_ascii_uppercase())
            } else {
                0
            },
        ),
        Key::Enter => ("Enter".into(), 13),
        Key::Tab => ("Tab".into(), 9),
        Key::Escape => ("Escape".into(), 27),
        Key::Backspace => ("Backspace".into(), 8),
        Key::Delete => ("Delete".into(), 46),
        Key::Left => ("ArrowLeft".into(), 37),
        Key::Up => ("ArrowUp".into(), 38),
        Key::Right => ("ArrowRight".into(), 39),
        Key::Down => ("ArrowDown".into(), 40),
        Key::Home => ("Home".into(), 36),
        Key::End => ("End".into(), 35),
        Key::PageUp => ("PageUp".into(), 33),
        Key::PageDown => ("PageDown".into(), 34),
    };
    let physical = match key {
        Key::Char(' ') => "Space".into(),
        Key::Char(c) if c.is_ascii_alphabetic() => format!("Key{}", c.to_ascii_uppercase()),
        Key::Char(c) if c.is_ascii_digit() => format!("Digit{c}"),
        _ => name.clone(),
    };
    [
        ("key", name.into()),
        ("code", physical.into()),
        ("keyCode", f64::from(code).into()),
        ("which", f64::from(code).into()),
        ("ctrlKey", modifiers.control.into()),
        ("shiftKey", modifiers.shift.into()),
        ("altKey", modifiers.alt.into()),
    ]
}

fn parse_refresh(text: &str, base: &Url) -> Option<(Duration, Url)> {
    let (wait, rest) = text.split_once([';', ',']).unwrap_or((text, ""));
    let wait = wait
        .trim()
        .parse::<f32>()
        .ok()
        .filter(|w| (0.0..=MAX_REFRESH).contains(w))?;
    let rest = rest.trim();
    let is_named = rest.get(..3).is_some_and(|s| s.eq_ignore_ascii_case("url"));
    let target = match is_named {
        true => rest[3..].trim_start().trim_start_matches('=').trim(),
        false => rest,
    };
    let target = target.trim_matches(['"', '\'']);
    let url = base.join(target).filter(|u| !target.is_empty() && u.is_web())?;
    Some((Duration::from_secs_f32(wait), url))
}

fn refresh_of(page: &Page) -> Option<(Duration, Url)> {
    let document = &page.document;
    let is_refresh = |n: &NodeId| {
        let kind = document.attribute(*n, "http-equiv");
        document.is(*n, "meta") && kind.is_some_and(|k| k.eq_ignore_ascii_case("refresh"))
    };
    let meta = document.descendants(ROOT).find(is_refresh)?;
    parse_refresh(document.attribute(meta, "content")?, &page.resources.base)
}

fn name_in(url: &Url) -> String {
    let text = url.to_string();
    let path = text.split(['?', '#']).next().unwrap_or("");
    let last = path.rsplit('/').find(|p| !p.is_empty()).unwrap_or("");
    match text.starts_with("blob:") || last.is_empty() {
        true => "download".into(),
        false => hxweb_wire::decode_percent(last),
    }
}

fn attached_name(response: &Response) -> Option<String> {
    let header = response.header("content-disposition")?;
    let fields = || header.split(';').skip(1).filter_map(|f| f.trim().split_once('='));
    let encoded = fields()
        .find(|(key, _)| key.eq_ignore_ascii_case("filename*"))
        .and_then(|(_, value)| value.split_once("''"))
        .map(|(_, value)| hxweb_wire::decode_percent(value));
    let plain = || {
        let found = fields().find(|(key, _)| key.eq_ignore_ascii_case("filename"));
        found.map(|(_, value)| value.trim_matches('"').to_string())
    };
    encoded.or_else(plain).filter(|n| !n.is_empty())
}
