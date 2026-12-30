use std::time::Instant;

use hxweb_scene::{Item, Layer, Scene};
use hxweb_wire::{Command, Notice, Pointer, Report, Url};

use crate::css::Medium;
use crate::dom::{NodeId, ROOT};
use crate::family::Letter;
use crate::page::{Home, Page, WorkerJob};
use crate::tab::{Role, Tab, Work};

const SALT: u32 = 0x9e37_79b1;

#[derive(Clone, PartialEq, Eq)]
enum Content {
    Address(Url),
    Markup(String),
}

pub struct Embed {
    node: Option<NodeId>,
    window: u32,
    content: Option<Content>,
    scene: Scene,
    pub tab: Box<Tab>,
}

fn content_of(page: &Page, node: NodeId) -> Option<Content> {
    let element = page.document.element(node)?;
    if let Some(markup) = element.get("srcdoc") {
        return Some(Content::Markup(markup.into()));
    }
    let url = page.resources.base.join(element.get("src")?.trim())?;
    let policy = page.web.as_ref().map(|w| &w.policy);
    let is_allowed = url.is_web() && policy.is_none_or(|p| p.allows_frame(&url, &page.url));
    let is_loop = url.same_document(&page.url);
    (is_allowed && !is_loop).then_some(Content::Address(url))
}

fn sandbox_of(page: &Page, node: NodeId) -> Option<Vec<String>> {
    let words = page.document.attribute(node, "sandbox")?;
    Some(words.split_ascii_whitespace().map(str::to_ascii_lowercase).collect())
}

fn salted(scene: &mut Scene, salt: u32) {
    for item in &mut scene.items {
        if let Item::PushLayer(Layer::Scroller { id, .. }) = item {
            *id ^= salt;
        }
    }
}

impl Tab {
    pub fn sync_embeds(&mut self) {
        let Some(page) = self.page.as_mut().filter(|p| p.web.is_some()) else {
            return self.drop_embeds(|_| false);
        };
        if self.synced == page.document.version {
            return;
        }
        self.synced = page.document.version;
        let nodes: Vec<NodeId> = page
            .document
            .composed_descendants(ROOT)
            .into_iter()
            .filter(|n| page.document.is(*n, "iframe"))
            .collect();
        let known: Vec<(NodeId, u32)> = nodes
            .iter()
            .filter_map(|n| page.embed(*n).map(|window| (*n, window)))
            .collect();
        page.embeds.retain(|_, window| known.iter().any(|(_, w)| w == window));
        self.drop_embeds(|e| e.node.is_none() || known.iter().any(|(_, w)| *w == e.window));
        for (node, window) in known {
            self.sync_embed(node, window);
        }
    }

    fn drop_embeds(&mut self, keeps: impl Fn(&Embed) -> bool) {
        let kin = self.home.kin.clone();
        let reports = &mut self.reports;
        self.embeds.retain_mut(|e| {
            let is_kept = keeps(e);
            if !is_kept {
                reports.extend(e.tab.farewell());
                kin.borrow_mut().remove(e.window);
            }
            is_kept
        });
        self.within = self.within.filter(|w| self.embeds.iter().any(|e| e.window == *w));
        self.held = self.held.filter(|w| self.embeds.iter().any(|e| e.window == *w));
        self.typing_in = self.typing_in.filter(|w| self.embeds.iter().any(|e| e.window == *w));
    }

    fn sync_embed(&mut self, node: NodeId, window: u32) {
        let Some(page) = &self.page else {
            return;
        };
        let content = content_of(page, node);
        let known = self.embeds.iter().position(|e| e.window == window);
        if known.is_some_and(|i| self.embeds[i].content == content) {
            return;
        }
        let (policy, base) = (page.web.as_ref().map(|w| w.policy.clone()), page.url.clone());
        let index = match known {
            Some(index) => index,
            None => {
                let tab = Box::new(self.child(page, node, window));
                self.embeds.push(Embed {
                    node: Some(node),
                    window,
                    content: None,
                    scene: Scene::default(),
                    tab,
                });
                self.embeds.len() - 1
            }
        };
        let embed = &mut self.embeds[index];
        embed.content.clone_from(&content);
        match content {
            Some(Content::Address(url)) => embed.tab.open(url, false),
            Some(Content::Markup(markup)) => embed.tab.open_markup(base, &markup, policy),
            None => {}
        }
        self.gather(index);
    }

    fn child(&self, page: &Page, node: NodeId, window: u32) -> Self {
        let sandbox = sandbox_of(page, node);
        let allows = |word: &str| sandbox.as_ref().is_none_or(|s| s.iter().any(|w| w == word));
        let mut ancestors = vec![page.url.clone()];
        ancestors.extend(self.role.ancestors.iter().cloned());
        let home = Home {
            storage: match allows("allow-same-origin") {
                true => self.home.storage.clone(),
                false => Default::default(),
            },
            window,
            blobs: Default::default(),
            kin: self.home.kin.clone(),
            is_opaque: self.home.is_opaque || !allows("allow-same-origin"),
            partition: self.home.partition.clone(),
            referrer: page.url.origin().to_string(),
            inherited: None,
            able: self.home.able.clone(),
            is_hidden: self.home.is_hidden.clone(),
            urgent: self.home.urgent.clone(),
            paints: self.home.paints.clone(),
            used: self.home.used.clone(),
            allowed: self.home.allowed.clone(),
        };
        let role = Role {
            salt: window.wrapping_mul(SALT),
            ancestors,
            is_worker: false,
            has_scripts: self.role.has_scripts && allows("allow-scripts"),
            has_popups: self.role.has_popups && allows("allow-popups"),
            has_forms: self.role.has_forms && allows("allow-forms"),
        };
        let mut child = Self::new(self.fonts, Instant::now());
        child.home = home;
        child.role = role;
        child.medium = self.room_of(page, node);
        child
    }

    pub fn start_worker(&mut self, job: WorkerJob) {
        let Some(page) = self.page.as_ref() else {
            return;
        };
        if !self.home.kin.borrow_mut().add_worker(job.window, self.home.window) {
            return;
        }
        let policy = page.web.as_ref().map(|w| w.policy.clone());
        let mut ancestors = vec![page.url.clone()];
        ancestors.extend(self.role.ancestors.iter().cloned());
        let mut tab = Box::new(Self::new(self.fonts, Instant::now()));
        tab.home = Home {
            window: job.window,
            inherited: policy,
            ..self.home.clone()
        };
        tab.role = Role {
            salt: job.window.wrapping_mul(SALT),
            ancestors,
            is_worker: true,
            has_scripts: true,
            ..Role::default()
        };
        tab.begin_worker(&page.url, job);
        self.embeds.push(Embed {
            node: None,
            window: tab.home.window,
            content: None,
            scene: Scene::default(),
            tab,
        });
    }

    pub fn stop_worker(&mut self, window: u32) {
        let is_ended = |e: &Embed| e.node.is_none() && e.window == window;
        self.drop_embeds(|e| !is_ended(e));
    }

    fn room_of(&self, page: &Page, node: NodeId) -> Medium {
        let bounds = page.content_box(node);
        Medium {
            width: bounds.map_or(1.0, |b| b.width.round().max(1.0)),
            height: bounds.map_or(1.0, |b| b.height.round().max(1.0)),
            dark: self.medium.dark,
        }
    }

    pub fn fit_embeds(&mut self) {
        let Some(page) = &self.page else {
            return;
        };
        let rooms: Vec<Medium> = self
            .embeds
            .iter()
            .map(|e| e.node.map_or(e.tab.medium, |n| self.room_of(page, n)))
            .collect();
        for (index, room) in rooms.into_iter().enumerate() {
            let tab = &mut self.embeds[index].tab;
            if (room.width, room.height) != (tab.medium.width, tab.medium.height) {
                tab.act(Command::Resize {
                    width: room.width as u32,
                    height: room.height as u32,
                    dark: room.dark,
                });
                self.gather(index);
            }
        }
    }

    pub fn gather(&mut self, index: usize) {
        let embed = &mut self.embeds[index];
        let (window, node, salt) = (embed.window, embed.node, embed.tab.role.salt);
        let reports = std::mem::take(&mut embed.tab.reports);
        let mut is_finished = false;
        for report in reports {
            match report {
                Report::Scene(scene) => {
                    self.embeds[index].scene = scene;
                    self.need(Work::Compose, Instant::now());
                }
                Report::ScrollTo(top) => self.reports.push(Report::ScrollPart(salt, top)),
                Report::Hover { .. } if self.within != Some(window) => {}
                Report::Editing(_) if self.typing_in != Some(window) => {}
                Report::Finished => is_finished = true,
                Report::Pick { .. } => {
                    self.forget_choices_except(index);
                    self.reports.push(report);
                }
                Report::Started(_)
                | Report::Committed { .. }
                | Report::Failed
                | Report::Kept(_)
                | Report::Title(_)
                | Report::Renamed(_)
                | Report::Progress { .. } => {}
                other => self.reports.push(other),
            }
        }
        if is_finished && node.is_some() {
            self.fire(node, "load", &[]);
        }
    }

    pub fn compose(&mut self) {
        let mut scene = self.scene.clone();
        if !self.embeds.is_empty() {
            let mut items = Vec::with_capacity(scene.items.len());
            for item in scene.items {
                let Item::PushLayer(Layer::Frame { id, area, .. }) = item else {
                    items.push(item);
                    continue;
                };
                let embed = self.embeds.iter().find(|e| e.node == Some(NodeId(id)));
                items.push(Item::PushLayer(Layer::Frame {
                    id: embed.map_or(id, |e| e.tab.role.salt),
                    area,
                    content: embed.map_or(0, |e| e.scene.height),
                }));
                items.extend(embed.iter().flat_map(|e| e.scene.items.iter().cloned()));
            }
            scene.items = items;
        }
        self.reports.push(Report::Scene(scene));
    }

    pub fn keep_scene(&mut self, mut scene: Scene) {
        salted(&mut scene, self.role.salt);
        self.scene = scene;
    }

    fn embed_at(&self, place: (i32, i32)) -> Option<(usize, (i32, i32))> {
        let (node, x, y) = self.find(place)?;
        let index = self.embeds.iter().position(|e| e.node == Some(node))?;
        Some((index, self.inside(index, (x, y))?))
    }

    fn inside(&self, index: usize, (x, y): (f32, f32)) -> Option<(i32, i32)> {
        let area = self.page.as_ref()?.content_box(self.embeds[index].node?)?;
        Some(((x - area.x) as i32, (y - area.y) as i32))
    }

    fn index_of(&self, window: Option<u32>) -> Option<usize> {
        self.embeds.iter().position(|e| Some(e.window) == window)
    }

    pub fn point_inside(&mut self, action: Pointer, place: (i32, i32), command: &Command) -> bool {
        if self.embeds.is_empty() {
            return false;
        }
        let found = match self.index_of(self.held) {
            Some(index) => self.held_place(index, place).map(|p| (index, p)),
            None => self.embed_at(place).filter(|_| action != Pointer::Leave),
        };
        let window = found.map(|(index, _)| self.embeds[index].window);
        if self.within != window {
            if let Some(left) = self.index_of(self.within) {
                self.embeds[left].tab.act(leaving(command));
                self.gather(left);
            }
            self.within = window;
            self.reports.push(Report::Hover {
                link: None,
                text: false,
            });
        }
        match action {
            Pointer::Press => {
                self.held = window;
                self.type_inside(window);
            }
            Pointer::Release => self.held = None,
            Pointer::Move | Pointer::Leave | Pointer::Context => {}
        }
        let Some((index, local)) = found else {
            return false;
        };
        self.embeds[index].tab.act(placed(command, local));
        self.gather(index);
        true
    }

    fn held_place(&self, index: usize, place: (i32, i32)) -> Option<(i32, i32)> {
        let node = self.embeds[index].node?;
        let page = self.page.as_ref()?;
        let hit = page.painted.hits.iter().find(|h| h.node == node)?;
        let offsets = |id: u32| self.offset(id);
        let (x, y) = page
            .painted
            .to_space(hit.space, (place.0 as f32, place.1 as f32), self.top, &offsets)?;
        self.inside(index, (x, y))
    }

    fn type_inside(&mut self, window: Option<u32>) {
        if self.typing_in == window {
            return;
        }
        if let Some(left) = self.index_of(self.typing_in) {
            self.embeds[left].tab.blur();
            self.gather(left);
        }
        self.typing_in = window;
        if window.is_some() {
            self.blur();
        }
    }

    pub fn forget_choices_except(&mut self, kept: usize) {
        self.choosing = None;
        for (index, embed) in self.embeds.iter_mut().enumerate() {
            if index != kept {
                embed.tab.forget_choices();
            }
        }
    }

    pub fn choose_inside(&mut self, command: &Command) -> bool {
        let Some(index) = self.embeds.iter().position(|e| e.tab.is_choosing()) else {
            return false;
        };
        self.embeds[index].tab.act(command.clone());
        self.gather(index);
        true
    }

    pub fn type_into_embed(&mut self, command: &Command) -> bool {
        let Some(index) = self.index_of(self.typing_in) else {
            return false;
        };
        self.embeds[index].tab.act(command.clone());
        self.gather(index);
        true
    }

    pub fn scroll_embeds(&mut self, offsets: &[(u32, i32)]) {
        for index in 0..self.embeds.len() {
            let tab = &mut self.embeds[index].tab;
            let top = offsets.iter().find(|(id, _)| *id == tab.role.salt).map_or(0, |o| o.1);
            tab.act(Command::Scrolled {
                top,
                offsets: offsets.to_vec(),
            });
            self.gather(index);
        }
    }

    pub fn farewell(&mut self) -> Vec<Report> {
        let mut reports = Vec::new();
        for embed in &mut self.embeds {
            reports.extend(embed.tab.farewell());
        }
        if let Some(page) = &mut self.page {
            page.resources.reels.close_all();
            page.resources.surfaces.close_all();
        }
        self.reports.clear();
        self.send_orders();
        reports.append(&mut self.reports);
        reports
    }

    pub fn notice_in_embeds(&mut self, notice: &Notice) {
        for index in 0..self.embeds.len() {
            self.embeds[index].tab.notice(notice.clone());
            self.gather(index);
        }
    }

    pub fn window_tab(&mut self, window: u32) -> Option<&mut Self> {
        if self.home.window == window {
            return Some(self);
        }
        self.embeds.iter_mut().find_map(|e| e.tab.window_tab(window))
    }

    fn gather_all(&mut self) {
        for index in 0..self.embeds.len() {
            self.embeds[index].tab.gather_all();
            self.gather(index);
        }
    }

    pub fn deliver(&mut self) {
        if !self.role.ancestors.is_empty() {
            return;
        }
        for _ in 0..4 {
            let letters = self.home.kin.borrow_mut().take_letters();
            if letters.is_empty() {
                return;
            }
            for letter in letters {
                match letter {
                    Letter::Message {
                        to,
                        from,
                        origin,
                        wanted,
                        data,
                    } => {
                        if let Some(tab) = self.window_tab(to) {
                            tab.receive(from, &origin, &wanted, &data);
                        }
                    }
                    Letter::Port { to, data } => {
                        let owner = self.home.kin.borrow().owner(to);
                        if let Some(tab) = owner.and_then(|w| self.window_tab(w)) {
                            tab.receive_port(to, &data);
                        }
                    }
                    Letter::Go { to, url } => {
                        if let Some(tab) = self.window_tab(to) {
                            tab.open(url, false);
                        }
                    }
                }
            }
            self.gather_all();
        }
    }

    fn receive(&mut self, from: u32, origin: &str, wanted: &str, data: &str) {
        let Some(page) = self.page.as_mut() else {
            return;
        };
        if wanted == "*" || wanted == page.origin() {
            page.call_hook("message", &[f64::from(from).into(), origin.into(), data.into()]);
            self.absorb();
        }
    }

    fn receive_port(&mut self, to: u32, data: &str) {
        if let Some(page) = &mut self.page {
            if page.job.is_some() && page.machine.is_none() {
                return page.early_mail.push((to, data.into()));
            }
            page.call_hook("port", &[f64::from(to).into(), data.into()]);
            self.absorb();
        }
    }
}

fn leaving(command: &Command) -> Command {
    match command {
        Command::Pointer { x, y, modifiers, .. } => Command::Pointer {
            action: Pointer::Leave,
            x: *x,
            y: *y,
            modifiers: *modifiers,
        },
        other => other.clone(),
    }
}

fn placed(command: &Command, (x, y): (i32, i32)) -> Command {
    match command {
        Command::Pointer { action, modifiers, .. } => Command::Pointer {
            action: *action,
            x,
            y,
            modifiers: *modifiers,
        },
        other => other.clone(),
    }
}
