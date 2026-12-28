use alloc::string::String;
use alloc::vec::Vec;

use hxdisplay::Connection;
use hxdraw::{ImageMut, Rect};
use hxproto::window::{BUTTONS, Event, LEAVE, MOTION, WHEEL};
use hxrt::println;
use hxrt::time::monotonic_ns;
use hxweb_scene::Typefaces;
use hxweb_wire::{Allowed, Command, Hardware, Key as PageKey, Modifiers, Notice, Pointer};
use nook_browser_core::{Canvas, Life, Link, Pick, START, Save, resolve};
use nook_ui::app::{AppWindow, FileMode, home_directory, is_directory, join, write_file};
use nook_ui::fonts::Text;
use nook_ui::session::{Child, Session};
use nook_ui::style::Fill;
use nook_ui::{Cursor, Key, NodeId, Response, Ui};

use crate::chrome::{self, Chrome, link_menu, page_menu};
use crate::engine::{Engine, has_player};
use crate::error::BrowserError;
use crate::settings;
use crate::tabs::Tab;
use crate::transfer;
use crate::view::{BAR_WIDTH, THUMB_LEAST, draw_hint, draw_scrollbar};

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
    pressed: bool,
    menu_link: Option<String>,
    menu_at: (i32, i32),
    picking: Option<NodeId>,
    saving: Option<Save>,
    stale: bool,
    closing: bool,
    allowed: Allowed,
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
        let (mut window, chrome) = Chrome::open(connection)?;
        let allowed = settings::load();
        for (command, on) in settings::switches(allowed) {
            window.set_menu_checked(command, on);
        }
        Ok(Self {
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
            pressed: false,
            menu_link: None,
            menu_at: (0, 0),
            picking: None,
            saving: None,
            stale: true,
            closing: false,
            allowed,
            relieved: 0,
            waiting: None,
            has_player: has_player(),
        })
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
        engine.send(self.resize_command());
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

    fn resize_command(&mut self) -> Command {
        let (width, height) = self.size;
        let is_dark = match self.window.ui().style(self.chrome.view).map(|s| &s.fill) {
            Some(Fill::Solid(c)) => (c.0 >> 8) & 0xff < 0x80,
            _ => false,
        };
        Command::Resize {
            width: width.saturating_sub(BAR_WIDTH).max(1),
            height: height.max(1),
            dark: is_dark,
        }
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
                let nodes = self.chrome.add_tab(self.window.ui());
                let mut tab = Tab::new(nodes, engine);
                tab.allowed = self.allowed;
                tab.open(url);
                self.tabs.push(tab);
                self.tell_visible();
                if select || self.tabs.len() == 1 {
                    self.select(self.tabs.len() - 1);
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
        self.canvas.invalidate();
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

    fn refresh(&mut self) {
        self.chrome.refresh(self.window.ui(), &self.tabs, self.current);
        let title = self.tabs.get(self.current).map_or(chrome::NAME, |t| t.title.as_str());
        self.window.set_title(title);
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

    fn is_page_focused(&mut self) -> bool {
        let address = self.chrome.address;
        self.window.ui().focused() != Some(address)
    }

    fn open_typed(&mut self) {
        let address = self.chrome.address;
        let url = resolve(self.window.ui().text(address));
        println!("nook-browser: opening {url}");
        self.focus_page();
        self.rouse();
        if let Some(tab) = self.tab() {
            tab.open(&url);
        }
        self.refresh();
    }

    fn copy(&self, text: &str) {
        if let Err(e) = self.connection.set_clipboard(text.as_bytes()) {
            println!("nook-browser: cannot copy: {e:?}");
        }
    }

    fn perform(&mut self, command: u32) {
        match command {
            chrome::NEW_TAB => self.new_tab(START, true),
            chrome::CLOSE_TAB => self.close_tab(self.current),
            chrome::QUIT => self.closing = true,
            chrome::ADDRESS => self.focus_address(),
            chrome::BACK | chrome::FORWARD => {
                self.rouse();
                if let Some(tab) = self.tab() {
                    tab.travel(command == chrome::FORWARD);
                }
                self.refresh();
            }
            chrome::RELOAD => self.reload(),
            chrome::PASTE => self.paste(),
            chrome::SCRIPTS | chrome::STYLES | chrome::IMAGES | chrome::FONTS => self.switch(command),
            chrome::COPY => self.edit_command('c'),
            chrome::CUT => self.edit_command('x'),
            chrome::SELECT_ALL => self.edit_command('a'),
            chrome::COPY_ADDRESS => {
                if let Some(url) = self.tabs.get(self.current).map(|t| t.url.as_str())
                    && url != START
                {
                    self.copy(url);
                }
            }
            chrome::OPEN_LINK => {
                if let Some(link) = self.menu_link.take() {
                    self.new_tab(&link, false);
                }
            }
            chrome::COPY_LINK => {
                if let Some(link) = self.menu_link.take() {
                    self.copy(&link);
                }
            }
            chrome::ABOUT => {
                let text = "A fast and careful web browser for HamixOS. Every tab runs in its own \
                    process that can reach neither files nor the network.";
                if let Err(e) = self.window.message(ABOUT_DIALOG, "About Browser", text, &["Close"]) {
                    println!("nook-browser: cannot show the about box: {e:?}");
                }
            }
            _ => {}
        }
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

    fn switch(&mut self, command: u32) {
        let Some(on) = settings::part(&mut self.allowed, command) else {
            return;
        };
        *on = !*on;
        let on = *on;
        self.window.set_menu_checked(command, on);
        settings::save(self.allowed, command);
        println!("nook-browser: setting {command} is now {on}");
        for tab in &mut self.tabs {
            tab.allowed = self.allowed;
            tab.send(Command::Allow(self.allowed));
        }
        self.reload();
    }

    fn edit_command(&mut self, letter: char) {
        if !self.is_page_focused() {
            let address = self.chrome.address;
            match letter {
                'a' => self.window.ui().select_all(address),
                _ => {
                    self.window.clipboard_command(letter);
                }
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
            self.window.clipboard_command('v');
            return;
        }
        if let Some(text) = self.window.paste_text()
            && let Some(tab) = self.tab()
        {
            tab.send(Command::Insert(text));
        }
    }

    fn shortcut(&mut self, letter: char) -> bool {
        let command = match letter {
            't' => chrome::NEW_TAB,
            'w' => chrome::CLOSE_TAB,
            'q' => chrome::QUIT,
            'l' => chrome::ADDRESS,
            'r' => chrome::RELOAD,
            'v' => chrome::PASTE,
            'c' => chrome::COPY,
            'x' => chrome::CUT,
            'a' => chrome::SELECT_ALL,
            _ => return false,
        };
        self.perform(command);
        true
    }

    fn scroll_by(&mut self, amount: i32) {
        let height = self.size.1;
        if let Some(tab) = self.tab() {
            tab.goal = tab.goal.saturating_add(amount).clamp(0, tab.limit(height).max(0));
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
        let page = self.size.1 as i32 - LINE_STEP;
        let Some(tab) = self.tabs.get(self.current) else {
            return;
        };
        if modifiers.alt && matches!(key, Key::Left | Key::Right) {
            return self.perform(if key == Key::Right {
                chrome::FORWARD
            } else {
                chrome::BACK
            });
        }
        if !tab.editing {
            match key {
                Key::Up => self.scroll_by(-LINE_STEP),
                Key::Down => self.scroll_by(LINE_STEP),
                Key::PageUp => self.scroll_by(-page),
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

    fn send_pointer(&mut self, action: Pointer, (x, y): (i32, i32), control: bool) {
        let modifiers = Modifiers {
            control: control || self.window.modifiers().ctrl(),
            ..Modifiers::default()
        };
        if let Some(tab) = self.tab() {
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
        let Some(thumb) = tab.thumb(view, BAR_WIDTH, THUMB_LEAST) else {
            return;
        };
        let travel = i64::from(view.height - thumb.height).max(1);
        let limit = i64::from(tab.limit(view.height));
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

    fn wheel(&mut self, x: i32, y: i32, amount: i32) {
        let step = -amount * WHEEL_STEP;
        let Some(tab) = self.tab() else {
            return;
        };
        if let Some((id, limit)) = tab.scroller_at(x, y) {
            let offset = tab.offsets.get(&id).copied().unwrap_or(0);
            let next = (offset + step).clamp(0, limit);
            if next != offset {
                tab.offsets.insert(id, next);
                self.canvas.invalidate();
                return self.scrolled();
            }
        }
        self.scroll_by(step);
    }

    fn mouse(&mut self, event: &Event) -> bool {
        if event.surface != self.window.window().id() {
            return false;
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
                self.wheel(x, y, event.value as i32);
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
            return false;
        }
        if pressed & LEFT != 0 && over_bar {
            let view = Rect::sized(self.size.0, self.size.1);
            let thumb = self.tab().and_then(|t| t.thumb(view, BAR_WIDTH, THUMB_LEAST));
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

    fn open_page_menu(&mut self, x: i32, y: i32) {
        let Some(tab) = self.tabs.get(self.current) else {
            return;
        };
        self.menu_link.clone_from(&tab.link);
        let shown = match tab.link.is_some() {
            true => self.window.context_menu(x, y, &link_menu()),
            false => {
                let items = page_menu(tab.can_travel(false), tab.can_travel(true));
                self.window.context_menu(x, y, &items)
            }
        };
        if let Err(e) = shown {
            println!("nook-browser: cannot show a menu: {e:?}");
        }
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
            Ok(()) => println!("nook-browser: saved {path}"),
            Err(e) => println!("nook-browser: cannot save {path}: {e:?}"),
        }
    }

    fn respond(&mut self, response: Response) {
        match response {
            Response::Close if self.is_page_focused() => self.closing = true,
            Response::Close => self.focus_page(),
            Response::Menu(command) => self.perform(command),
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
            Response::Resized(..) => self.stale = true,
            _ => {}
        }
        if self.window.ui().focused() == Some(self.chrome.address) {
            self.window.set_raw_input(false);
        }
    }

    fn clicked(&mut self, node: NodeId) {
        let chrome = &self.chrome;
        let command = match node {
            n if n == chrome.back => chrome::BACK,
            n if n == chrome.forward => chrome::FORWARD,
            n if n == chrome.reload => chrome::RELOAD,
            n if n == chrome.new_tab => chrome::NEW_TAB,
            _ => {
                if let Some(index) = self.tabs.iter().position(|t| t.close == node) {
                    self.close_tab(index);
                }
                return;
            }
        };
        if command != chrome::NEW_TAB {
            self.focus_page();
        }
        self.perform(command);
    }

    fn collect(&mut self) {
        let height = self.size.1;
        let mut to_open = Vec::new();
        let (mut wants_menu, mut pick, mut save) = (false, None, None);
        let mut copied = None;
        let mut changed_chrome = false;
        let mut failed = false;
        for index in 0..self.tabs.len() {
            let tab = &mut self.tabs[index];
            let (reports, closed) = tab.take_reports();
            let before = tab.top;
            let changes = tab.apply(reports, height);
            let has_moved = tab.top != before;
            for line in &changes.log {
                println!("nook-browser: page: {line}");
            }
            if changes.committed {
                println!("nook-browser: at {}", tab.url);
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
            self.open_page_menu(self.menu_at.0, self.menu_at.1);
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
        if changed_chrome {
            self.refresh();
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
        let command = self.resize_command();
        self.tabs.iter().for_each(|t| t.send(command.clone()));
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
            grip,
            current,
            ..
        } = self;
        let Some(tab) = tabs.get_mut(*current) else {
            return window.redraw().map_err(BrowserError::from);
        };
        let node = chrome.view;
        let active = grip.is_some();
        let area = window.frame_of(node);
        let rows = area.y.max(0) as u32..area.bottom().max(0) as u32;
        window.redraw_rows(rows, |image: &mut ImageMut, ui: &Ui| {
            let Some(style) = ui.style(node) else {
                return;
            };
            let view = ui.frame(node);
            if tab.is_shown() {
                canvas.update(tab, faces, (view.width.saturating_sub(BAR_WIDTH), view.height));
                canvas.show(image, view);
            }
            draw_scrollbar(image, tab, view, style, active);
            if let (Some(link), Fill::Solid(background)) = (&tab.link, &style.fill) {
                let text = Text::of(ui.fonts(), style, link);
                draw_hint(image, &text, view, *background, style.color);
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
                if self.mouse(&event) {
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
            self.glide();
            self.window.tick();
            self.draw()?;
            if !self.closing {
                self.connection.wait();
            }
        }
        println!("nook-browser: closed");
        Ok(())
    }
}
