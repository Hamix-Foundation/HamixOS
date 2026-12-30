use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use hxdisplay::Connection;
use hxdraw::{ImageMut, Rect};
use hxproto::window::{BUTTONS, Event, KEY, LEAVE, MOTION, SCROLL, WHEEL};
use hxrt::println;
use hxrt::time::monotonic_ns;
use hxweb_scene::Typefaces;
use hxweb_wire::{Command, Hardware, Key as PageKey, Modifiers, Notice, Pointer};
use nook_browser_core::{
    Canvas, Found, Life, Link, Looks, Offers, PLAIN_ZOOM, Pick, Row, SHORTCUTS, START, Save, Switch, Task, commands,
    is_web, next_zoom, resolve,
};
use nook_ui::app::{AppWindow, FileMode, home_directory, is_directory, join, write_file};
use nook_ui::fonts::Text;
use nook_ui::session::{Child, Launch, Session};
use nook_ui::style::Fill;
use nook_ui::{Cursor, Key, NodeId, Response, ScrollStep, Ui, Wheel, icons};

use crate::chrome::{Chrome, Facts, NAME};
use crate::engine::{Engine, has_player};
use crate::error::BrowserError;
use crate::menus;
use crate::rolling::Rolling;
use crate::store::Store;
use crate::tabs::Tab;
use crate::transfer;
use crate::view::{BAR_WIDTH, draw_found, draw_hint, draw_offers, draw_scrollbar, offer_at, offers_area};

const LEFT: u32 = 1;
const RIGHT: u32 = 2;
const MIDDLE: u32 = 4;
const WHEEL_STEP: i32 = 110;
const LINE_STEP: i32 = 60;
const FRAME_NS: u64 = 16_000_000;
const MAX_TABS: usize = 64;
const RELIEF_NS: u64 = 400_000_000;
const ABOUT_DIALOG: u32 = 1;
const PICK_DIALOG: u32 = 2;
const SAVE_DIALOG: u32 = 3;
const KEYS_DIALOG: u32 = 4;
const MAX_CLOSED: usize = 20;
const MAX_SAVED: usize = 50;
const NOTICE_NS: u64 = 4_000_000_000;
const SAVE_EVERY_NS: u64 = 60_000_000_000;
const FILES: &str = "/bin/nook-files";
const FILES_NAME: &str = "nook-files";
const PRESSED: u32 = 1;
const KEY_ESCAPE: u16 = 1;
const KEY_TAB: u16 = 15;
const KEY_ENTER: u16 = 28;
const KEY_F3: u16 = 61;
const KEY_F5: u16 = 63;
const KEY_F6: u16 = 64;
const KEY_F10: u16 = 68;
const KEY_F11: u16 = 87;
const KEY_UP: u16 = 103;
const KEY_PAGE_UP: u16 = 104;
const KEY_DOWN: u16 = 108;
const KEY_PAGE_DOWN: u16 = 109;

pub struct Browser<'a> {
    window: AppWindow<'a>,
    connection: &'a Connection,
    session: &'a Session,
    faces: &'a Typefaces<'a>,
    chrome: Chrome,
    tabs: Vec<Tab>,
    current: usize,
    children: Vec<Child>,
    canvas: Canvas,
    size: (u32, u32),
    buttons: u32,
    grip: Option<i32>,
    rolling: Option<Rolling>,
    pressed: bool,
    tasks: Vec<Task>,
    store: Store,
    has_news: bool,
    saved_at: u64,
    closed: Vec<String>,
    saved: Vec<String>,
    offers: Offers,
    found: Option<Found>,
    notice: Option<(String, u64)>,
    menu_at: (i32, i32),
    picking: Option<NodeId>,
    saving: Option<Save>,
    stale: bool,
    closing: bool,
    relieved: u64,
    waiting: Option<(String, bool)>,
    has_player: bool,
}

const fn page_key(key: Key) -> Option<PageKey> {
    Some(match key {
        Key::Char(c) | Key::Ctrl(c) => PageKey::Char(c),
        Key::Escape => PageKey::Escape,
        Key::Backspace => PageKey::Backspace,
        Key::Tab => PageKey::Tab,
        Key::Enter => PageKey::Enter,
        Key::Up => PageKey::Up,
        Key::Down => PageKey::Down,
        Key::Left => PageKey::Left,
        Key::Right => PageKey::Right,
        Key::Home => PageKey::Home,
        Key::End => PageKey::End,
        Key::PageUp => PageKey::PageUp,
        Key::PageDown => PageKey::PageDown,
        Key::Delete => PageKey::Delete,
        Key::None => return None,
    })
}

impl<'a> Browser<'a> {
    pub fn open(
        connection: &'a Connection,
        session: &'a Session,
        faces: &'a Typefaces<'a>,
    ) -> Result<Self, BrowserError> {
        let (window, chrome) = Chrome::open(connection)?;
        let mut browser = Self {
            window,
            connection,
            session,
            faces,
            chrome,
            tabs: Vec::new(),
            current: 0,
            children: Vec::new(),
            canvas: Canvas::default(),
            size: (0, 0),
            buttons: 0,
            grip: None,
            rolling: None,
            pressed: false,
            tasks: Vec::new(),
            store: Store::open(),
            has_news: false,
            saved_at: 0,
            closed: Vec::new(),
            saved: Vec::new(),
            offers: Offers::default(),
            found: None,
            notice: None,
            menu_at: (0, 0),
            picking: None,
            saving: None,
            stale: true,
            closing: false,
            relieved: 0,
            waiting: None,
            has_player: has_player(),
        };
        browser.show_marks();
        Ok(browser)
    }

    fn view(&self) -> Rect {
        self.window.frame_of(self.chrome.view)
    }

    fn tab(&mut self) -> Option<&mut Tab> {
        self.tabs.get_mut(self.current)
    }

    fn start_engine(&mut self) -> Result<Engine, BrowserError> {
        let (engine, child) = Engine::start(self.session, self.connection.waker()?)?;
        self.children.push(child);
        if self.has_player {
            let hard = Hardware::default();
            engine.send(Command::Film(Notice::Able { hard }));
        }
        Ok(engine)
    }

    fn show_films(&mut self) {
        for (index, tab) in self.tabs.iter_mut().enumerate() {
            let films = tab.show_films();
            if index == self.current && !films.is_empty() {
                let places = tab.places_of(&films);
                self.canvas.update_places(tab, self.faces, &places);
                self.stale = true;
            }
            let Some(engine) = tab.engine.as_ref().filter(|e| e.needs_player()) else {
                continue;
            };
            let started = self
                .connection
                .waker()
                .map_err(BrowserError::from)
                .and_then(|waker| engine.start_player(self.session, waker));
            match started {
                Ok(child) => {
                    println!("nook-browser: process {} plays for {}", child.pid, tab.url);
                    self.children.push(child);
                }
                Err(e) => println!("nook-browser: no player: {e:?}"),
            }
        }
    }

    fn is_dark_theme(&mut self) -> bool {
        match self.window.ui().style(self.chrome.view).map(|s| &s.fill) {
            Some(Fill::Solid(c)) => (c.0 >> 8) & 0xff < 0x80,
            _ => false,
        }
    }

    fn dress(&mut self) {
        let has_dark_theme = self.is_dark_theme();
        let has_dark_pages = self.store.shelf.settings.has_dark_pages;
        for tab in &mut self.tabs {
            let is_dark = has_dark_pages || tab.url == START && has_dark_theme;
            tab.prefer(is_dark);
        }
    }

    fn show_marks(&mut self) {
        let is_fullscreen = self.window.is_fullscreen();
        self.chrome
            .show_marks(self.window.ui(), self.store.marks(), is_fullscreen);
        self.stale = true;
    }

    fn relieve(&mut self) {
        let now = monotonic_ns();
        if now < self.relieved + RELIEF_NS || !self.session.is_memory_low() {
            return;
        }
        if self.sleep_background() {
            self.relieved = now;
        }
    }

    fn sleep_background(&mut self) -> bool {
        let current = self.current;
        let background = self
            .tabs
            .iter_mut()
            .enumerate()
            .filter(|(i, t)| *i != current && t.life == Life::Awake);
        if let Some((_, tab)) = background.min_by_key(|(_, t)| t.seen) {
            println!("nook-browser: memory is low, {} sleeps", tab.url);
            tab.sleep();
            return true;
        }
        false
    }

    fn rouse(&mut self) -> bool {
        if self.tab().is_none_or(|t| t.life == Life::Awake) {
            return false;
        }
        self.relieve();
        match self.start_engine() {
            Ok(engine) => {
                if let Some(tab) = self.tab() {
                    println!("nook-browser: {} wakes in process {}", tab.url, engine.pid);
                    tab.wake(engine);
                    tab.send(tab.resize_command());
                }
                true
            }
            Err(e) => {
                println!("nook-browser: cannot restart a tab: {e}");
                false
            }
        }
    }

    fn new_tab(&mut self, url: &str, select: bool) {
        if self.tabs.len() >= MAX_TABS {
            return;
        }
        self.relieve();
        match self.start_engine() {
            Ok(engine) => {
                println!(
                    "nook-browser: tab {} runs in process {}",
                    self.tabs.len() + 1,
                    engine.pid
                );
                let at = match self.tabs.is_empty() || select && url == START {
                    true => self.tabs.len(),
                    false => self.current + 1,
                };
                let before = self.tabs.get(at).map(|t| t.node);
                let nodes = self.chrome.add_tab(self.window.ui(), before);
                let mut tab = Tab::new(nodes, engine);
                tab.allowed = self.store.shelf.settings.allowed;
                tab.fit(self.size);
                let is_dark = self.store.shelf.settings.has_dark_pages || url == START && self.is_dark_theme();
                tab.prefer(is_dark);
                tab.open(url);
                self.tabs.insert(at, tab);
                self.tell_visible();
                if select || self.tabs.len() == 1 {
                    self.select(at);
                }
                self.refresh();
            }
            Err(e) => {
                println!("nook-browser: cannot open a tab: {e}");
                if self.sleep_background() {
                    self.waiting = Some((url.into(), select));
                }
            }
        }
    }

    fn select(&mut self, index: usize) {
        self.current = index.min(self.tabs.len().saturating_sub(1));
        self.close_finder();
        if self.tab().is_some_and(|t| t.life == Life::Asleep)
            && self.rouse()
            && let Some(tab) = self.tab()
        {
            tab.show_again();
        }
        if let Some(tab) = self.tab() {
            tab.seen = monotonic_ns();
        }
        self.tell_visible();
        self.rescale();
        self.stale = true;
        self.focus_page();
        self.refresh();
        if self.tab().is_some_and(|t| t.url == START) {
            self.focus_address();
        }
    }

    fn tell_visible(&self) {
        for (index, tab) in self.tabs.iter().enumerate() {
            tab.send(Command::Visible(index == self.current));
        }
    }

    fn close_tab(&mut self, index: usize) {
        if index >= self.tabs.len() {
            return;
        }
        let tab = self.tabs.remove(index);
        self.window.ui().set_hidden(tab.node, true);
        if is_web(&tab.url) {
            self.closed.push(tab.url.clone());
            let excess = self.closed.len().saturating_sub(MAX_CLOSED);
            self.closed.drain(..excess);
        }
        drop(tab);
        if self.tabs.is_empty() {
            self.closing = true;
            return;
        }
        let next = if index < self.current {
            self.current - 1
        } else {
            self.current
        };
        self.select(next);
    }

    fn close_others(&mut self, kept: usize) {
        for index in (0..self.tabs.len()).rev().filter(|i| *i != kept) {
            self.close_tab(index);
        }
    }

    fn refresh(&mut self) {
        let is_marked = self
            .tabs
            .get(self.current)
            .is_some_and(|t| self.store.shelf.is_marked(&t.url));
        let facts = Facts {
            tabs: &self.tabs,
            current: self.current,
            is_marked,
        };
        self.chrome.refresh(self.window.ui(), &facts);
        let title = self.tabs.get(self.current).map_or(NAME, |t| t.title.as_str());
        self.window.set_title(title);
    }

    fn rescale(&mut self) {
        let size = self.size;
        if let Some(tab) = self.tabs.get_mut(self.current) {
            tab.fit(size);
            self.canvas.set_scale(tab.scale());
        }
        self.canvas.invalidate();
        self.stale = true;
    }

    fn zoom(&mut self, zoom: impl FnOnce(u32) -> u32) {
        if let Some(tab) = self.tab() {
            let before = tab.zoom;
            tab.zoom = zoom(before);
            let top = (i64::from(tab.top) * i64::from(before) / i64::from(tab.zoom)) as i32;
            (tab.top, tab.goal) = (top, top);
        }
        self.rescale();
        self.refresh();
    }

    fn focus_page(&mut self) {
        self.window.set_raw_input(true);
        let view = self.chrome.view;
        self.window.ui().focus(view);
    }

    fn focus_address(&mut self) {
        self.window.set_raw_input(false);
        let address = self.chrome.address;
        let ui = self.window.ui();
        ui.focus(address);
        ui.select_all(address);
    }

    fn has_focus(&mut self, node: NodeId) -> bool {
        self.window.ui().focused() == Some(node)
    }

    fn is_typing(&mut self) -> bool {
        self.has_focus(self.chrome.address)
    }

    fn is_page_focused(&mut self) -> bool {
        !self.is_typing() && !self.has_focus(self.chrome.finder.entry)
    }

    fn suggest(&mut self) {
        let address = self.chrome.address;
        self.offers = Offers::new(&self.store.shelf, self.window.ui().text(address));
        self.stale = true;
    }

    fn close_offers(&mut self) {
        self.stale |= !self.offers.rows.is_empty();
        self.offers = Offers::default();
    }

    fn step_offer(&mut self, is_down: bool) {
        if let Some(text) = self.offers.step(is_down) {
            let address = self.chrome.address;
            self.window.ui().set_text(address, &text);
            self.stale = true;
        }
    }

    fn open_finder(&mut self) {
        let finder = &self.chrome.finder;
        let (bar, entry) = (finder.bar, finder.entry);
        self.found.get_or_insert_default();
        self.window.set_raw_input(false);
        let ui = self.window.ui();
        ui.set_hidden(bar, false);
        ui.focus(entry);
        ui.select_all(entry);
        self.search(true);
    }

    fn close_finder(&mut self) {
        if self.found.take().is_some() {
            let bar = self.chrome.finder.bar;
            self.window.ui().set_hidden(bar, true);
            self.stale = true;
        }
    }

    fn search(&mut self, is_fresh: bool) {
        let entry = self.chrome.finder.entry;
        let wanted = String::from(self.window.ui().text(entry));
        if let (Some(found), Some(tab)) = (&mut self.found, self.tabs.get(self.current)) {
            found.search(tab, self.faces, &wanted, is_fresh);
        }
        self.show_found(is_fresh);
    }

    fn show_found(&mut self, scrolls: bool) {
        let (count, entry) = (self.chrome.finder.count, self.chrome.finder.entry);
        let (Some(found), Some(tab)) = (&self.found, self.tabs.get_mut(self.current)) else {
            return;
        };
        if scrolls && let Some(step) = found.step_to_show(tab, tab.size.1) {
            tab.scroll_by(step);
        }
        let ui = self.window.ui();
        let summary = found.summary(ui.text(entry));
        ui.set_text(count, &summary);
        self.stale = true;
    }

    fn step_found(&mut self, forward: bool) {
        if let Some(found) = &mut self.found {
            found.step(forward);
        }
        self.show_found(true);
    }

    fn say(&mut self, text: &str) {
        println!("nook-browser: {text}");
        self.notice = Some((text.into(), monotonic_ns() + NOTICE_NS));
        self.window.wake_after(NOTICE_NS);
        self.stale = true;
    }

    fn open_menu(&mut self, rows: Vec<Row<Task>>, below: Option<NodeId>) {
        self.tasks.clear();
        let items = menus::items(rows, &mut self.tasks);
        let shown = match below {
            Some(node) => self.window.popup_below(node, &items),
            None => self.window.context_menu(self.menu_at.0, self.menu_at.1, &items),
        };
        if let Err(e) = shown {
            println!("nook-browser: cannot show a menu: {e:?}");
        }
    }

    fn open_main_menu(&mut self) {
        let url = self.tabs.get(self.current).map_or(START, |t| t.url.as_str());
        let has_closed = !self.closed.is_empty();
        let rows = commands::main_menu(&self.store.shelf, url, has_closed, &self.saved, Looks::default());
        match self.window.is_fullscreen() {
            true => {
                self.menu_at = (self.size.0 as i32, 0);
                self.open_menu(rows, None);
            }
            false => self.open_menu(rows, Some(self.chrome.menu)),
        }
    }

    fn open_context_menu(&mut self, target: Option<NodeId>, place: (i32, i32)) {
        let Some(target) = target else {
            return;
        };
        self.menu_at = place;
        if let Some(index) = self.tabs.iter().position(|t| t.node == target || t.close == target) {
            let rows = commands::tab_menu(index, self.tabs.len(), !self.closed.is_empty());
            return self.open_menu(rows, None);
        }
        if let Some(index) = self.chrome.mark_nodes.iter().position(|n| *n == target) {
            let page = &self.store.marks()[index];
            return self.open_menu(commands::mark_menu(&page.url), None);
        }
        if target == self.chrome.address {
            self.focus_address();
            let has_text = !self.window.ui().text(target).is_empty();
            self.open_menu(commands::field_menu(has_text), None);
        }
    }

    fn mark(&mut self) {
        let Some(tab) = self.tabs.get(self.current).filter(|t| is_web(&t.url)) else {
            return;
        };
        self.store.toggle_mark(&tab.url, &tab.title);
        self.show_marks();
        self.refresh();
    }

    fn set_fullscreen(&mut self, fullscreen: bool) {
        if let Err(e) = self.window.set_fullscreen(fullscreen) {
            println!("nook-browser: cannot fill the screen: {e:?}");
        }
        self.fit_fullscreen();
    }

    fn fit_fullscreen(&mut self) {
        let toolbar = self.chrome.toolbar;
        let is_fullscreen = self.window.is_fullscreen();
        self.window.ui().set_hidden(toolbar, is_fullscreen);
        self.show_marks();
        self.focus_page();
    }

    fn show_file(&mut self, path: &str) {
        let launch = Launch {
            path: FILES,
            argv: &[FILES_NAME.into(), path.into()],
            environment: &self.session.environment(&[]),
            directory: None,
            stdio: [None; 3],
        };
        match self.session.spawn(&launch) {
            Ok(child) => self.children.push(child),
            Err(e) => self.say(&format!("The file cannot be opened: {e}")),
        }
    }

    fn open_typed(&mut self) {
        let address = self.chrome.address;
        let url = self.offers.accept(self.window.ui().text(address));
        self.close_offers();
        println!("nook-browser: opening {url}");
        if self.window.modifiers().alt() {
            return self.new_tab(&url, true);
        }
        self.open_here(&url);
    }

    fn open_here(&mut self, url: &str) {
        self.focus_page();
        self.rouse();
        if let Some(tab) = self.tab() {
            tab.open(url);
        }
        self.dress();
        self.refresh();
    }

    fn copy(&self, text: &str) {
        if let Err(e) = self.connection.set_clipboard(text.as_bytes()) {
            println!("nook-browser: cannot copy: {e:?}");
        }
    }

    fn perform(&mut self, task: Task) {
        match task {
            Task::NewTab => self.new_tab(START, true),
            Task::CloseTab(index) => self.close_tab(index),
            Task::CloseOthers(index) => self.close_others(index),
            Task::Duplicate(index) => {
                if let Some(url) = self.tabs.get(index).map(|t| t.url.clone()) {
                    self.new_tab(&url, true);
                }
            }
            Task::Reopen => {
                if let Some(url) = self.closed.pop() {
                    self.new_tab(&url, true);
                }
            }
            Task::Back => self.travel(false),
            Task::Forward => self.travel(true),
            Task::Reload => self.reload(),
            Task::Home => self.open_here(START),
            Task::Open(url) => self.open_here(&url),
            Task::OpenNew(url) => self.new_tab(&url, false),
            Task::CopyText(text) => self.copy(&text),
            Task::Copy => self.edit_command('c'),
            Task::Cut => self.edit_command('x'),
            Task::Paste => self.paste(),
            Task::SelectAll => self.edit_command('a'),
            Task::Mark => self.mark(),
            Task::Unmark(url) => {
                self.store.toggle_mark(&url, "");
                self.show_marks();
                self.refresh();
            }
            Task::ForgetHistory => {
                self.store.forget_history();
                self.say("The history is empty now");
            }
            Task::Find => self.open_finder(),
            Task::Zoom(is_larger) => self.zoom(|zoom| next_zoom(zoom, is_larger)),
            Task::PlainZoom => self.zoom(|_| PLAIN_ZOOM),
            Task::FullScreen => self.set_fullscreen(!self.window.is_fullscreen()),
            Task::Toggle(which) => self.switch(which),
            Task::Accent(index) => {
                self.store.shelf.settings.accent = index;
                self.store.save_settings();
            }
            Task::ShowFile(path) => self.show_file(&path),
            Task::ShowKeys => self.show_keys(),
            Task::ShowAbout => self.show_about(),
            Task::Quit => self.closing = true,
        }
    }

    fn show_keys(&mut self) {
        let lines: Vec<String> = SHORTCUTS
            .iter()
            .map(|(keys, meaning)| {
                format!(
                    "{} — {meaning}",
                    keys.replace(" | ", ", ").replace(' ', "+").replace(",+", ", ")
                )
            })
            .collect();
        let shown = self
            .window
            .message(KEYS_DIALOG, "Keyboard Shortcuts", &lines.join("\n"), &["Close"]);
        if let Err(e) = shown {
            println!("nook-browser: cannot show the shortcuts: {e:?}");
        }
    }

    fn show_about(&mut self) {
        let text = "A fast and careful web browser for HamixOS. Every tab runs in its own \
            process that can reach neither files nor the network.";
        if let Err(e) = self.window.introduce(ABOUT_DIALOG, &icons::BROWSER, NAME, text) {
            println!("nook-browser: cannot show the about box: {e:?}");
        }
    }

    fn travel(&mut self, forward: bool) {
        self.rouse();
        if let Some(tab) = self.tab() {
            tab.travel(forward);
        }
        self.refresh();
    }

    fn reload(&mut self) {
        self.rouse();
        let Some(tab) = self.tab() else {
            return;
        };
        if tab.loading {
            tab.stop();
        } else {
            tab.reload();
        }
        self.refresh();
    }

    fn switch(&mut self, which: Switch) {
        let settings = &mut self.store.shelf.settings;
        let on = commands::switch(settings, which);
        *on = !*on;
        println!("nook-browser: setting {which:?} is now {on}");
        let allowed = settings.allowed;
        self.store.save_settings();
        for tab in &mut self.tabs {
            tab.allowed = allowed;
            tab.send(Command::Allow(allowed));
        }
        self.dress();
        self.show_marks();
        if matches!(which, Switch::Scripts | Switch::Styles | Switch::Images | Switch::Fonts) {
            self.reload();
        }
    }

    fn edit_command(&mut self, letter: char) {
        if !self.is_page_focused() {
            if let Some(response) = self.window.clipboard_command(letter) {
                self.respond(response);
            }
            return;
        }
        let Some(tab) = self.tab() else {
            return;
        };
        match letter {
            'a' => tab.send(Command::SelectAll),
            _ => tab.copy(letter == 'x'),
        }
    }

    fn paste(&mut self) {
        if !self.is_page_focused() {
            if let Some(response) = self.window.clipboard_command('v') {
                self.respond(response);
            }
            return;
        }
        if let Some(text) = self.window.paste_text()
            && let Some(tab) = self.tab()
        {
            tab.send(Command::Insert(text));
        }
    }

    fn shortcut(&mut self, letter: char) -> bool {
        let shift = self.window.modifiers().shift();
        let task = match letter {
            't' if shift => Task::Reopen,
            't' => Task::NewTab,
            'w' => Task::CloseTab(self.current),
            'q' => Task::Quit,
            'l' => {
                self.focus_address();
                return true;
            }
            'r' => Task::Reload,
            'v' => Task::Paste,
            'c' => Task::Copy,
            'x' => Task::Cut,
            'a' => Task::SelectAll,
            'd' => Task::Mark,
            'f' => Task::Find,
            'g' if self.found.is_some() => {
                self.step_found(!shift);
                return true;
            }
            'b' if shift => Task::Toggle(Switch::MarksBar),
            '=' | '+' => Task::Zoom(true),
            '-' => Task::Zoom(false),
            '0' => Task::PlainZoom,
            '9' => {
                self.select(self.tabs.len());
                return true;
            }
            '1'..='8' => {
                let index = letter as usize - '1' as usize;
                if index < self.tabs.len() {
                    self.select(index);
                }
                return true;
            }
            _ => return false,
        };
        self.perform(task);
        true
    }

    fn step_tab(&mut self, forward: bool) {
        let count = self.tabs.len().max(1);
        self.select((self.current + if forward { 1 } else { count - 1 }) % count);
    }

    fn special_key(&mut self, event: &Event) -> bool {
        let is_press = event.kind == KEY && event.value != 0 && event.surface == self.window.window().id();
        if !is_press {
            return false;
        }
        let keys = self.window.modifiers();
        let has_offers = self.is_typing() && !self.offers.rows.is_empty();
        let is_finding = self.has_focus(self.chrome.finder.entry);
        match event.code {
            KEY_F3 if self.found.is_some() => self.step_found(!keys.shift()),
            KEY_F3 => self.open_finder(),
            KEY_F5 => self.reload(),
            KEY_F6 => self.focus_address(),
            KEY_F10 => self.open_main_menu(),
            KEY_F11 if event.value == PRESSED => self.perform(Task::FullScreen),
            KEY_F11 => {}
            KEY_TAB if keys.ctrl() => self.step_tab(!keys.shift()),
            KEY_PAGE_UP | KEY_PAGE_DOWN if keys.ctrl() => self.step_tab(event.code == KEY_PAGE_DOWN),
            KEY_UP | KEY_DOWN if has_offers => self.step_offer(event.code == KEY_DOWN),
            KEY_ESCAPE if has_offers => self.close_offers(),
            KEY_ESCAPE if self.is_typing() => {
                self.focus_page();
                self.refresh();
            }
            KEY_ENTER if is_finding => self.step_found(!keys.shift()),
            KEY_ESCAPE if is_finding => {
                self.close_finder();
                self.focus_page();
            }
            _ => return false,
        }
        true
    }

    fn scroll_by(&mut self, amount: i32) {
        if let Some(tab) = self.tab() {
            tab.scroll_by(amount);
        }
    }

    fn page_key(&mut self, key: Key) {
        if let Key::Ctrl(letter) = key
            && self.shortcut(letter)
        {
            return;
        }
        let keys = self.window.modifiers();
        let modifiers = Modifiers {
            shift: keys.shift(),
            control: keys.ctrl(),
            alt: keys.alt(),
        };
        let Some(tab) = self.tabs.get(self.current) else {
            return;
        };
        let page = tab.size.1 as i32 - LINE_STEP;
        match key {
            Key::Left if modifiers.alt => return self.travel(false),
            Key::Right if modifiers.alt => return self.travel(true),
            Key::Home if modifiers.alt => return self.open_here(START),
            Key::Char('d') if modifiers.alt => return self.focus_address(),
            Key::Escape if self.window.is_fullscreen() => return self.set_fullscreen(false),
            _ => {}
        }
        if !tab.editing {
            match key {
                Key::Up => self.scroll_by(-LINE_STEP),
                Key::Down => self.scroll_by(LINE_STEP),
                Key::PageUp => self.scroll_by(-page),
                Key::Char(' ') if modifiers.shift => self.scroll_by(-page),
                Key::PageDown | Key::Char(' ') => self.scroll_by(page),
                Key::Home => self.scroll_by(i32::MIN / 2),
                Key::End => self.scroll_by(i32::MAX / 2),
                _ => {}
            }
        }
        if let (Some(key), Some(tab)) = (page_key(key), self.tab()) {
            tab.send(Command::Key { key, modifiers });
        }
    }

    fn send_pointer(&mut self, action: Pointer, place: (i32, i32), control: bool) {
        let modifiers = Modifiers {
            control: control || self.window.modifiers().ctrl(),
            ..Modifiers::default()
        };
        if let Some(tab) = self.tab() {
            let (x, y) = tab.point(place);
            tab.send(Command::Pointer {
                action,
                x,
                y,
                modifiers,
            });
        }
    }

    fn drag_thumb(&mut self, y: i32) {
        let view = Rect::sized(self.size.0, self.size.1);
        let Some(grip) = self.grip else {
            return;
        };
        let Some(tab) = self.tabs.get_mut(self.current) else {
            return;
        };
        let Some(thumb) = tab.handle(view) else {
            return;
        };
        let travel = i64::from(view.height - thumb.height).max(1);
        let limit = i64::from(tab.limit(tab.size.1));
        tab.goal = (i64::from(y - grip) * limit / travel).clamp(0, limit) as i32;
        tab.top = tab.goal;
        self.scrolled();
    }

    fn scrolled(&mut self) {
        self.stale = true;
        if let Some(tab) = self.tab() {
            tab.tell_scroll();
        }
    }

    fn wheel(&mut self, x: i32, y: i32, wheel: Wheel) {
        if self.window.modifiers().ctrl() {
            return self.perform(Task::Zoom(wheel.lines > 0));
        }
        self.rolling = None;
        let is_smooth = wheel.glides && self.window.is_lively();
        if let Some(tab) = self.tab() {
            let step = wheel.pixels(WHEEL_STEP) * PLAIN_ZOOM as i32 / tab.zoom as i32;
            let (place, height) = (tab.point((x, y)), tab.size.1);
            tab.wheel(place, step, height);
            if !is_smooth && tab.top != tab.goal {
                tab.top = tab.goal;
                tab.tell_scroll();
            }
            self.stale = true;
        }
    }

    fn feel(&mut self, (x, y): (i32, i32), step: ScrollStep) {
        let (now, is_lively) = (monotonic_ns(), self.window.is_lively());
        let Some(tab) = self.tabs.get(self.current) else {
            return;
        };
        let is_known = self.rolling.as_ref().is_some_and(|r| r.belongs_to(tab) && r.is_held());
        if !is_known && !matches!(step, ScrollStep::Released { .. }) {
            let is_caught = self
                .rolling
                .as_ref()
                .is_some_and(|r| r.belongs_to(tab) && r.stretch() != 0);
            if !is_caught {
                self.rolling = Some(Rolling::new(tab, tab.point((x, y))));
            }
        }
        if let Some(rolling) = &mut self.rolling {
            rolling.feel(step, is_lively, now);
        }
    }

    fn roll(&mut self) {
        let Some(mut rolling) = self.rolling.take() else {
            return;
        };
        let Some(tab) = self.tabs.get_mut(self.current).filter(|tab| rolling.belongs_to(tab)) else {
            self.stale = true;
            return;
        };
        if rolling.is_moving() {
            rolling.advance(tab, monotonic_ns());
            self.stale = true;
        }
        let is_moving = rolling.is_moving();
        if is_moving || rolling.is_held() {
            self.rolling = Some(rolling);
        }
        if is_moving {
            self.window.wake_after(FRAME_NS);
        }
    }

    fn offers_take(&mut self, event: &Event) -> bool {
        if self.offers.rows.is_empty() || !self.is_typing() {
            return false;
        }
        let area = offers_area(&self.offers, self.view(), self.window.frame_of(self.chrome.address));
        let row = offer_at(&self.offers, area, (event.x, event.y));
        if !area.contains(event.x, event.y) || !matches!(event.kind, MOTION | BUTTONS | WHEEL | SCROLL) {
            return false;
        }
        if event.kind == MOTION {
            self.window.set_cursor_override(Some(Cursor::Default));
        }
        if let Some(row) = row {
            self.stale |= self.offers.chosen.replace(row) != Some(row);
            if event.kind == BUTTONS && event.value & LEFT != 0 {
                self.open_typed();
            }
        }
        true
    }

    fn mouse(&mut self, event: &Event) -> bool {
        if event.surface != self.window.window().id() {
            return false;
        }
        if self.offers_take(event) {
            return true;
        }
        let view = self.view();
        let (x, y) = (event.x - view.x, event.y - view.y);
        let inside = view.contains(event.x, event.y);
        let over_bar = inside && x >= view.width as i32 - BAR_WIDTH as i32;
        match event.kind {
            LEAVE => self.send_pointer(Pointer::Leave, (0, 0), false),
            MOTION if self.grip.is_some() => self.drag_thumb(y),
            MOTION if inside || self.pressed => {
                self.send_pointer(Pointer::Move, (x, y), false);
                let tab = self.tabs.get(self.current);
                let cursor = match tab {
                    Some(t) if t.over_text => Cursor::Text,
                    Some(t) if t.link.is_some() => Cursor::Pointer,
                    _ => Cursor::Default,
                };
                self.window.set_cursor_override((!over_bar).then_some(cursor));
            }
            MOTION => self.window.set_cursor_override(None),
            WHEEL if inside => {
                self.wheel(x, y, Wheel::of(event));
                return true;
            }
            SCROLL if inside || self.rolling.is_some() => {
                self.feel((x, y), ScrollStep::of(event));
                return true;
            }
            BUTTONS => return self.buttons_changed(event, (x, y), inside, over_bar),
            _ => {}
        }
        false
    }

    fn buttons_changed(&mut self, event: &Event, (x, y): (i32, i32), inside: bool, over_bar: bool) -> bool {
        let before = core::mem::replace(&mut self.buttons, event.value);
        let pressed = event.value & !before;
        let released = before & !event.value;
        if released & LEFT != 0 && self.grip.take().is_some() {
            self.stale = true;
            return true;
        }
        if released & (LEFT | MIDDLE) != 0 && core::mem::take(&mut self.pressed) {
            self.send_pointer(Pointer::Release, (x, y), released & MIDDLE != 0);
        }
        if !inside {
            return pressed & MIDDLE != 0 && self.close_tab_at(event.x, event.y);
        }
        if pressed & LEFT != 0 && over_bar {
            let view = Rect::sized(self.size.0, self.size.1);
            let thumb = self.tab().and_then(|t| t.handle(view));
            if let Some(thumb) = thumb {
                let is_on_thumb = thumb.contains(x, y);
                self.grip = Some(if is_on_thumb {
                    y - thumb.y
                } else {
                    thumb.height as i32 / 2
                });
                self.drag_thumb(y);
            }
            return true;
        }
        if pressed & (LEFT | MIDDLE) != 0 {
            self.focus_page();
            self.pressed = true;
            self.send_pointer(Pointer::Press, (x, y), false);
        }
        if pressed & RIGHT != 0 {
            self.focus_page();
            self.menu_at = (event.x, event.y);
            self.send_pointer(Pointer::Context, (x, y), false);
            return true;
        }
        false
    }

    fn close_tab_at(&mut self, x: i32, y: i32) -> bool {
        let ui = self.window.ui();
        let node = ui.node_at(x, y).and_then(|n| ui.interactive(n));
        let index = self.tabs.iter().position(|t| Some(t.node) == node);
        if let Some(index) = index {
            self.close_tab(index);
        }
        index.is_some()
    }

    fn open_page_menu(&mut self) {
        let Some(tab) = self.tabs.get(self.current) else {
            return;
        };
        let can_travel = (tab.can_travel(false), tab.can_travel(true));
        let rows = commands::page_menu(tab.link.as_deref(), can_travel, tab.editing);
        self.open_menu(rows, None);
    }

    fn ask_files(&mut self, node: NodeId, pick: Pick) {
        let (mode, title) = match pick.folder {
            true => (FileMode::Folder, "Choose a Folder"),
            false => (FileMode::Open, "Choose a File"),
        };
        let home = home_directory().unwrap_or_default();
        self.picking = Some(node);
        if let Err(e) = self.window.choose_file(PICK_DIALOG, mode, title, &home, "") {
            println!("nook-browser: cannot show the file dialog: {e:?}");
        }
    }

    fn ask_place(&mut self, save: Save) {
        let home = home_directory().unwrap_or_default();
        let downloads = join(&home, "Downloads");
        let start = if is_directory(&downloads) { downloads } else { home };
        let name = transfer::free_name(&start, &save.name);
        let shown = self
            .window
            .choose_file(SAVE_DIALOG, FileMode::Save, "Save File", &start, &name);
        self.saving = Some(save);
        if let Err(e) = shown {
            println!("nook-browser: cannot show the file dialog: {e:?}");
        }
    }

    fn send_chosen(&mut self) {
        let (Some(path), Some(node)) = (self.window.take_chosen_file(), self.picking.take()) else {
            return;
        };
        let Some(files) = transfer::gather(&path) else {
            println!("nook-browser: cannot read {path}, or it is too large to send to a page");
            return;
        };
        if let Some(tab) = self.tabs.iter_mut().find(|t| t.node == node) {
            tab.send(Command::Files(files));
        }
    }

    fn save_chosen(&mut self) {
        let (Some(path), Some(save)) = (self.window.take_chosen_file(), self.saving.take()) else {
            return;
        };
        match write_file(&path, &save.bytes) {
            Ok(()) => {
                self.say(&format!("saved {path}"));
                self.saved.push(path);
                let excess = self.saved.len().saturating_sub(MAX_SAVED);
                self.saved.drain(..excess);
            }
            Err(e) => self.say(&format!("cannot save {path}: {e:?}")),
        }
    }

    fn respond(&mut self, response: Response) {
        match response {
            Response::Close => self.closing = true,
            Response::Menu(command) => {
                if let Some(task) = self.tasks.get(command as usize).cloned() {
                    self.perform(task);
                }
            }
            Response::Changed(node) if node == self.chrome.address => self.suggest(),
            Response::Changed(node) if node == self.chrome.finder.entry => self.search(true),
            Response::Secondary(target, x, y) => self.open_context_menu(target, (x, y)),
            Response::Dialog(PICK_DIALOG, _) => self.send_chosen(),
            Response::Dialog(SAVE_DIALOG, _) => self.save_chosen(),
            Response::Key(key) => self.page_key(key),
            Response::Command(letter) => {
                self.shortcut(letter);
            }
            Response::Activated(node) if node == self.chrome.address => self.open_typed(),
            Response::Clicked(node) => self.clicked(node),
            Response::Selected(node) => {
                if let Some(index) = self.tabs.iter().position(|t| t.node == node) {
                    self.select(index);
                }
            }
            Response::Resized(..) => {
                self.stale = true;
                if self.window.is_fullscreen() != self.window.ui().is_hidden(self.chrome.toolbar) {
                    self.fit_fullscreen();
                }
            }
            _ => {}
        }
        if !self.is_page_focused() {
            self.window.set_raw_input(false);
        }
        if !self.is_typing() {
            self.close_offers();
        }
    }

    fn clicked(&mut self, node: NodeId) {
        let chrome = &self.chrome;
        let task = match node {
            n if n == chrome.back => Task::Back,
            n if n == chrome.forward => Task::Forward,
            n if n == chrome.reload => Task::Reload,
            n if n == chrome.star => Task::Mark,
            n if n == chrome.zoom => Task::PlainZoom,
            n if n == chrome.new_tab => return self.perform(Task::NewTab),
            n if n == chrome.menu => return self.open_main_menu(),
            n if n == chrome.finder.previous => return self.step_found(false),
            n if n == chrome.finder.next => return self.step_found(true),
            n if n == chrome.finder.close => {
                self.close_finder();
                return self.focus_page();
            }
            _ => {
                if let Some(index) = self.tabs.iter().position(|t| t.close == node) {
                    return self.close_tab(index);
                }
                let index = self.chrome.mark_nodes.iter().position(|n| *n == node);
                if let Some(page) = index.and_then(|index| self.store.marks().get(index)) {
                    let url = page.url.clone();
                    self.open_here(&url);
                }
                return;
            }
        };
        self.focus_page();
        self.perform(task);
    }

    fn collect(&mut self) {
        let mut to_open = Vec::new();
        let (mut wants_menu, mut pick, mut save) = (false, None, None);
        let mut copied = None;
        let mut changed_chrome = false;
        let (mut failed, mut has_new_page) = (false, false);
        for index in 0..self.tabs.len() {
            let tab = &mut self.tabs[index];
            let (reports, closed) = tab.take_reports();
            let (before, height) = (tab.top, tab.size.1);
            let had_title = tab.title.clone();
            let changes = tab.apply(reports, height);
            let has_moved = tab.top != before;
            for line in &changes.log {
                println!("nook-browser: page: {line}");
            }
            if changes.committed {
                println!("nook-browser: at {}", tab.url);
                has_new_page = true;
            }
            if changes.committed && is_web(&tab.url) && !tab.has_failed {
                self.store.visit(&tab.url, &tab.title);
                self.has_news = true;
            } else if had_title != tab.title {
                self.store.shelf.rename(&tab.url, &tab.title);
            }
            if changes.finished {
                println!("nook-browser: loaded {} ({})", tab.url, tab.title);
            }
            if closed {
                println!("nook-browser: the process of a tab ended");
                tab.fail();
                failed |= index == self.current;
            }
            changed_chrome |= changes.chrome || closed;
            to_open.extend(changes.open);
            copied = changes.copied.or(copied);
            if index == self.current {
                wants_menu |= changes.menu;
                pick = changes.pick.map(|p| (tab.node, p)).or(pick);
            }
            save = changes.save.or(save);
            if index == self.current && changes.hint {
                self.stale = true;
            }
            if index == self.current && (changes.scene || has_moved) {
                self.stale = true;
            }
        }
        if let Some(text) = copied {
            println!("nook-browser: copied {} characters", text.chars().count());
            self.copy(&text);
        }
        for url in to_open {
            self.new_tab(&url, false);
        }
        if wants_menu {
            self.open_page_menu();
        }
        if let Some((node, pick)) = pick {
            self.ask_files(node, pick);
        }
        if let Some(save) = save {
            self.ask_place(save);
        }
        if failed {
            self.relieved = 0;
            self.select(self.current);
        }
        self.relieve();
        if has_new_page {
            self.dress();
        }
        let current = self.tabs.get(self.current);
        if let (Some(found), Some(tab)) = (&self.found, current)
            && found.is_outdated(tab)
        {
            self.search(false);
        }
        if changed_chrome {
            self.refresh();
        }
    }

    fn keep_time(&mut self) {
        let now = monotonic_ns();
        if self.notice.take_if(|(_, until)| *until <= now).is_some() {
            self.stale = true;
        }
        if self.has_news && now >= self.saved_at + SAVE_EVERY_NS {
            (self.has_news, self.saved_at) = (false, now);
            self.store.save_history();
        }
    }

    fn glide(&mut self) {
        let Some(tab) = self.tab() else {
            return;
        };
        let left = tab.goal - tab.top;
        if left == 0 {
            return;
        }
        let step = match left.abs() {
            0..=3 => left,
            _ => left / 3 + left.signum(),
        };
        tab.top += step;
        self.scrolled();
        self.window.wake_after(FRAME_NS);
    }

    fn fit(&mut self) -> bool {
        let view = self.view();
        let size = (view.width, view.height);
        if size == self.size || size.0 == 0 || size.1 == 0 {
            return false;
        }
        self.size = size;
        self.tabs.iter_mut().for_each(|t| t.fit(size));
        true
    }

    fn draw(&mut self) -> Result<(), BrowserError> {
        if self.window.needs_redraw() {
            self.stale = true;
        }
        if !self.stale {
            return Ok(());
        }
        self.stale = false;
        self.paint()?;
        match self.fit() {
            true => self.paint(),
            false => Ok(()),
        }
    }

    fn paint(&mut self) -> Result<(), BrowserError> {
        let Self {
            window,
            canvas,
            tabs,
            faces,
            chrome,
            offers,
            found,
            notice,
            grip,
            rolling,
            current,
            ..
        } = self;
        let Some(tab) = tabs.get_mut(*current) else {
            return window.redraw().map_err(BrowserError::from);
        };
        let node = chrome.view;
        let active = grip.is_some();
        let stretch = rolling.as_ref().map_or(0, Rolling::stretch);
        let field = window.frame_of(chrome.address);
        let area = window.frame_of(node);
        let rows = area.y.max(0) as u32..area.bottom().max(0) as u32;
        window.redraw_rows(rows, |image: &mut ImageMut, ui: &Ui| {
            let Some(style) = ui.style(node) else {
                return;
            };
            let view = ui.frame(node);
            if tab.is_shown() {
                canvas.update(tab, faces, (view.width.saturating_sub(BAR_WIDTH), view.height));
                let clip = image.set_clip(view.intersect(&image.clip()));
                if stretch != 0
                    && let Fill::Solid(background) = &style.fill
                {
                    image.fill(view, *background);
                }
                canvas.show(image, view.offset(0, -stretch));
                image.set_clip(clip);
            }
            if let Some(found) = found {
                draw_found(image, found, tab, view);
            }
            draw_scrollbar(image, tab, view, style, active);
            let Fill::Solid(background) = &style.fill else {
                return;
            };
            if let Some(hint) = notice.as_ref().map(|(text, _)| text).or(tab.link.as_ref()) {
                let text = Text::of(ui.fonts(), style, hint);
                draw_hint(image, &text, view, *background, style.color);
            }
            if !offers.rows.is_empty() {
                let area = offers_area(offers, view, field);
                draw_offers(image, ui.fonts(), style, offers, area, *background);
            }
        })?;
        Ok(())
    }

    pub fn run(mut self, asked: Option<&str>) -> Result<(), BrowserError> {
        self.fit();
        let first = asked.map_or_else(|| String::from(START), resolve);
        self.new_tab(&first, true);
        if self.tabs.is_empty() {
            return Err(BrowserError::NoService);
        }
        self.window.show()?;
        println!("nook-browser: ready");
        while !self.closing {
            while let Some(event) = self.connection.event() {
                if self.special_key(&event) || self.mouse(&event) {
                    continue;
                }
                if let Some(response) = self.window.handle(event) {
                    self.respond(response);
                }
            }
            self.collect();
            self.show_films();
            let exits = self.session.reap(&mut self.children);
            for exit in &exits {
                println!("nook-browser: process {} exited with {}", exit.pid, exit.code);
            }
            if !exits.is_empty()
                && let Some((url, select)) = self.waiting.take()
            {
                self.new_tab(&url, select);
            }
            self.keep_time();
            self.roll();
            self.glide();
            self.window.tick();
            self.draw()?;
            if !self.closing {
                self.connection.wait();
            }
        }
        if self.has_news {
            self.store.save_history();
        }
        println!("nook-browser: closed");
        Ok(())
    }
}
