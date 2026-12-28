use std::io;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};
use std::time::{Duration, Instant};

use hxdraw::{Color, Damage, Image, ImageMut, Rect};
use hxkeymap::{Key, Keymap, PRESSED, RELEASED};
use hxweb_scene::Typefaces;
use hxweb_wire::{Command, Key as PageKey, Modifiers, Pointer};
use nook_browser_core::{Canvas, Life, Pick, START, Save, Tab, resolve, shown};

use crate::Event;
use crate::chrome::{self, Look, Part, SCROLL_WIDTH};
use crate::display::{Display, Input, Shape};
use crate::engine::Engine;
use crate::picker::{self, Choice, Mode, Picker};

const TITLE: &str = "Nook Browser";
const FIRST_SIZE: (u32, u32) = (1180, 800);
const LEAST_SIZE: (u32, u32) = (480, 320);
const LEFT: u32 = 0x110;
const RIGHT: u32 = 0x111;
const MIDDLE: u32 = 0x112;
const FRAME: Duration = Duration::from_millis(16);
const DOUBLE_CLICK: Duration = Duration::from_millis(400);
const IDLE: Duration = Duration::from_secs(3600);
const WHEEL_SCALE: f32 = 7.0;
const LINE_STEP: i32 = 60;
const THUMB_LEAST: u32 = 28;
const EDGE: i32 = 5;
const HIDDEN_AFTER: Duration = Duration::from_secs(2);
const BLANK: Color = Color(0xffff_ffff);

#[derive(PartialEq)]
struct Shown {
    size: (u32, u32),
    has_page: bool,
    thumb: Option<Rect>,
    link: Option<String>,
    look: Look,
    picker: u64,
}

enum Purpose {
    Send,
    Save(Vec<u8>),
}

struct Dialog {
    picker: Picker,
    purpose: Purpose,
    tab: usize,
}

struct Held {
    key: Key,
    next: Instant,
}

pub struct Window {
    display: Display,
    faces: &'static Typefaces<'static>,
    sender: Sender<Event>,
    tabs: Vec<Tab<Engine>>,
    current: usize,
    canvas: Canvas,
    pixels: Vec<u32>,
    size: (u32, u32),
    page: (u32, u32),
    keys: Keymap,
    held: Option<Held>,
    repeat: Option<(Duration, Duration)>,
    pointer: (i32, i32),
    hovered: Option<Part>,
    grip: Option<i32>,
    is_pressed: bool,
    is_typing: bool,
    is_all_selected: bool,
    typed: String,
    last_click: Option<Instant>,
    is_maximized: bool,
    stale: bool,
    dialog: Option<Dialog>,
    dialog_turn: u64,
    shown: Option<Shown>,
    is_seen: bool,
    closing: bool,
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

impl Window {
    pub fn new(faces: &'static Typefaces<'static>, sender: Sender<Event>) -> io::Result<Self> {
        Ok(Self {
            display: Display::connect(sender.clone())?,
            faces,
            sender,
            tabs: Vec::new(),
            current: 0,
            canvas: Canvas::default(),
            pixels: Vec::new(),
            size: (0, 0),
            page: (0, 0),
            keys: Keymap::default(),
            held: None,
            repeat: Some((Duration::from_millis(400), Duration::from_millis(30))),
            pointer: (0, 0),
            hovered: None,
            grip: None,
            is_pressed: false,
            is_typing: false,
            is_all_selected: false,
            typed: String::new(),
            last_click: None,
            is_maximized: false,
            stale: true,
            dialog: None,
            dialog_turn: 0,
            shown: None,
            is_seen: true,
            closing: false,
        })
    }

    fn tab(&mut self) -> Option<&mut Tab<Engine>> {
        self.tabs.get_mut(self.current)
    }

    fn top(&self) -> i32 {
        chrome::height(self.tabs.len()) as i32
    }

    fn resize_command(&self) -> Command {
        Command::Resize {
            width: self.page.0,
            height: self.page.1,
            dark: false,
        }
    }

    fn fit(&mut self) {
        let height = self.size.1.saturating_sub(chrome::height(self.tabs.len())).max(1);
        let page = (self.size.0.saturating_sub(SCROLL_WIDTH).max(1), height);
        self.stale = true;
        if page != self.page {
            self.page = page;
            let command = self.resize_command();
            self.tabs.iter().for_each(|t| t.send(command.clone()));
        }
    }

    fn new_tab(&mut self, url: &str, select: bool) -> io::Result<()> {
        let mut tab = Tab::new(Engine::start(self.sender.clone())?);
        tab.send(self.resize_command());
        tab.open(url);
        self.tabs.push(tab);
        self.fit();
        if select {
            self.select(self.tabs.len() - 1);
            self.type_address(url == START);
        }
        Ok(())
    }

    fn select(&mut self, index: usize) {
        self.current = index.min(self.tabs.len().saturating_sub(1));
        self.is_typing = false;
        self.canvas.invalidate();
        self.shown = None;
        self.stale = true;
        self.tell_visible();
        self.rouse();
        let title = self.tab().map_or_else(String::new, |t| t.title.clone());
        self.display.set_title(&format!("{title} — {TITLE}"));
    }

    fn tell_visible(&self) {
        for (index, tab) in self.tabs.iter().enumerate() {
            tab.send(Command::Visible(self.is_seen && index == self.current));
        }
    }

    fn set_seen(&mut self, is_seen: bool) {
        if self.is_seen != is_seen {
            self.is_seen = is_seen;
            self.tell_visible();
        }
    }

    fn rouse(&mut self) {
        if self.tab().is_some_and(|t| t.life == Life::Asleep)
            && let Err(e) = self.reload()
        {
            eprintln!("nook-browser-linux: cannot restart the page: {e}");
        }
    }

    fn close_tab(&mut self, index: usize) {
        if index < self.tabs.len() {
            drop(self.tabs.remove(index));
        }
        self.closing = self.tabs.is_empty();
        let next = if index < self.current {
            self.current - 1
        } else {
            self.current
        };
        self.select(next);
        self.fit();
    }

    fn type_address(&mut self, is_typing: bool) {
        self.is_typing = is_typing;
        self.is_all_selected = is_typing;
        self.typed = self.tab().map_or_else(String::new, |t| shown(&t.url));
        self.stale = true;
    }

    fn travel(&mut self, forward: bool) {
        if let Some(tab) = self.tab() {
            tab.travel(forward);
        }
    }

    fn reload(&mut self) -> io::Result<()> {
        let engine = match self.tab() {
            Some(tab) if tab.life != Life::Awake => Some(Engine::start(self.sender.clone())?),
            _ => None,
        };
        let resize = self.resize_command();
        if let Some(tab) = self.tab() {
            match engine {
                Some(engine) => {
                    tab.wake(engine);
                    tab.send(resize);
                    tab.show_again();
                }
                None if tab.loading => tab.stop(),
                None => tab.reload(),
            }
        }
        Ok(())
    }

    fn scrolled(&mut self) {
        self.stale = true;
        if let Some(tab) = self.tab() {
            tab.tell_scroll();
        }
    }

    fn scroll_by(&mut self, step: i32) {
        let height = self.page.1;
        if let Some(tab) = self.tab() {
            tab.goal = tab.goal.saturating_add(step).clamp(0, tab.limit(height).max(0));
        }
    }

    fn glide(&mut self) -> bool {
        let Some(tab) = self.tab().filter(|t| t.goal != t.top) else {
            return false;
        };
        let left = tab.goal - tab.top;
        tab.top += if left.abs() < 4 { left } else { left / 3 + left.signum() };
        self.scrolled();
        true
    }

    fn wheel(&mut self, amount: f32) {
        let step = (amount * WHEEL_SCALE) as i32;
        if let Some(dialog) = &mut self.dialog {
            dialog.picker.wheel(step.signum() * 3, self.size);
            self.dialog_turn += 1;
            self.stale = true;
            return;
        }
        let (x, y) = (self.pointer.0, self.pointer.1 - self.top());
        if let Some(tab) = self.tab()
            && let Some((id, limit)) = tab.scroller_at(x, y)
        {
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

    fn view(&self) -> Rect {
        Rect::new(0, self.top(), self.size.0, self.page.1)
    }

    fn thumb(&mut self) -> Option<Rect> {
        let view = self.view();
        self.tab()?.thumb(view, SCROLL_WIDTH, THUMB_LEAST)
    }

    fn drag_thumb(&mut self) {
        let (view, y) = (self.view(), self.pointer.1);
        let (Some(grip), Some(thumb)) = (self.grip, self.thumb()) else {
            return;
        };
        let travel = i64::from(view.height - thumb.height).max(1);
        if let Some(tab) = self.tab() {
            let limit = i64::from(tab.limit(view.height));
            tab.goal = (i64::from(y - grip - view.y) * limit / travel).clamp(0, limit) as i32;
            tab.top = tab.goal;
        }
        self.scrolled();
    }

    fn modifiers(&self) -> Modifiers {
        Modifiers {
            shift: self.keys.shift(),
            control: self.keys.ctrl(),
            alt: self.keys.alt(),
        }
    }

    fn point(&mut self, action: Pointer, control: bool) {
        let mut modifiers = self.modifiers();
        modifiers.control |= control;
        let (x, y) = (self.pointer.0, self.pointer.1 - self.top());
        if let Some(tab) = self.tab() {
            tab.send(Command::Pointer {
                action,
                x,
                y,
                modifiers,
            });
        }
    }

    fn moved(&mut self, x: i32, y: i32) {
        self.pointer = (x, y);
        if self.dialog.is_some() {
            return self.display.set_cursor(Shape::Arrow);
        }
        if self.grip.is_some() {
            return self.drag_thumb();
        }
        let hovered = chrome::part_at(x, y, self.size.0, self.tabs.len());
        self.stale |= std::mem::replace(&mut self.hovered, hovered) != hovered;
        let shape = match (hovered, self.tab()) {
            (Some(Part::Address), _) => Shape::Text,
            (None, Some(tab)) if tab.over_text => Shape::Text,
            (None, Some(tab)) if tab.link.is_some() => Shape::Hand,
            _ => Shape::Arrow,
        };
        self.display.set_cursor(shape);
        if hovered.is_none() || self.is_pressed {
            self.point(Pointer::Move, false);
        }
    }

    fn edges(&self) -> u32 {
        const TOP: u32 = 1;
        const BOTTOM: u32 = 2;
        const LEFT_EDGE: u32 = 4;
        const RIGHT_EDGE: u32 = 8;
        let ((x, y), (width, height)) = (self.pointer, self.size);
        let near = [
            (y < EDGE, TOP),
            (y >= height as i32 - EDGE, BOTTOM),
            (x < EDGE, LEFT_EDGE),
            (x >= width as i32 - EDGE, RIGHT_EDGE),
        ];
        near.into_iter()
            .filter(|(is_near, _)| *is_near)
            .map(|(_, edge)| edge)
            .sum()
    }

    fn button(&mut self, code: u32, is_down: bool) -> io::Result<()> {
        if self.dialog.is_some() {
            if is_down && code == LEFT {
                let (pointer, size, adds) = (self.pointer, self.size, self.keys.ctrl());
                if let Some(dialog) = &mut self.dialog {
                    let choice = dialog.picker.click(pointer, size, adds);
                    self.answer(choice);
                }
            }
            return Ok(());
        }
        if !is_down {
            if code == LEFT && self.grip.take().is_some() {
                return Ok(());
            }
            if std::mem::take(&mut self.is_pressed) {
                self.point(Pointer::Release, code == MIDDLE);
            }
            return Ok(());
        }
        let edges = self.edges();
        if code == LEFT && edges != 0 && !self.is_maximized {
            self.display.resize_from(edges);
            return Ok(());
        }
        let part = chrome::part_at(self.pointer.0, self.pointer.1, self.size.0, self.tabs.len());
        if let Some(part) = part {
            return match (part, code) {
                (part, LEFT) => self.pressed_part(part),
                (Part::Tab(index), MIDDLE) => {
                    self.close_tab(index);
                    Ok(())
                }
                _ => Ok(()),
            };
        }
        self.type_address(false);
        if self.pointer.0 >= self.page.0 as i32 {
            if let Some(thumb) = self.thumb() {
                let y = self.pointer.1;
                self.grip = Some(match thumb.contains(self.pointer.0, y) {
                    true => y - thumb.y,
                    false => thumb.height as i32 / 2,
                });
                self.drag_thumb();
            }
        } else if code == RIGHT {
            self.point(Pointer::Context, false);
        } else if matches!(code, LEFT | MIDDLE) {
            self.is_pressed = true;
            self.point(Pointer::Press, false);
        }
        Ok(())
    }

    fn pressed_part(&mut self, part: Part) -> io::Result<()> {
        match part {
            Part::Back => self.travel(false),
            Part::Forward => self.travel(true),
            Part::Reload => self.reload()?,
            Part::Address if self.is_typing => self.is_all_selected = false,
            Part::Address => self.type_address(true),
            Part::NewTab => self.new_tab(START, true)?,
            Part::Minimize => self.display.minimize(),
            Part::Maximize => self.toggle_maximized(),
            Part::Close => self.closing = true,
            Part::Tab(index) => self.select(index),
            Part::CloseTab(index) => self.close_tab(index),
            Part::Handle => {
                let now = Instant::now();
                match self.last_click.replace(now) {
                    Some(before) if now - before < DOUBLE_CLICK => self.toggle_maximized(),
                    _ => self.display.drag(),
                }
            }
        }
        self.stale = true;
        Ok(())
    }

    fn toggle_maximized(&mut self) {
        self.is_maximized = !self.is_maximized;
        self.display.set_maximized(self.is_maximized);
    }

    fn answer(&mut self, choice: Choice) {
        self.dialog_turn += 1;
        self.stale = true;
        let paths = match choice {
            Choice::Stay => return,
            Choice::Cancel => {
                self.dialog = None;
                return;
            }
            Choice::Chosen(paths) => paths,
        };
        let Some(dialog) = self.dialog.take() else {
            return;
        };
        match dialog.purpose {
            Purpose::Send => match picker::gather(&paths) {
                Some(files) => {
                    if let Some(tab) = self.tabs.get_mut(dialog.tab) {
                        tab.send(Command::Files(files));
                    }
                }
                None => eprintln!("nook-browser-linux: the files cannot be read or are too large for a page"),
            },
            Purpose::Save(bytes) => {
                if let Some(path) = paths.first()
                    && let Err(e) = std::fs::write(path, bytes)
                {
                    eprintln!("nook-browser-linux: cannot save {}: {e}", path.display());
                }
            }
        }
    }

    fn open_dialog(&mut self, picker: Picker, purpose: Purpose) {
        self.dialog = Some(Dialog {
            picker,
            purpose,
            tab: self.current,
        });
        self.dialog_turn += 1;
        self.is_pressed = false;
        self.grip = None;
        self.stale = true;
    }

    fn key(&mut self, key: Key) -> io::Result<()> {
        if let Some(dialog) = &mut self.dialog {
            let choice = dialog.picker.key(key, self.size);
            self.answer(choice);
            return Ok(());
        }
        let tabs = self.tabs.len().max(1);
        match key {
            Key::Ctrl('l') => self.type_address(true),
            Key::Ctrl('t') => self.new_tab(START, true)?,
            Key::Ctrl('w') => self.close_tab(self.current),
            Key::Ctrl('r') => self.reload()?,
            Key::Ctrl('q') => self.closing = true,
            Key::Ctrl('v') => self.display.paste()?,
            Key::Ctrl(letter @ ('c' | 'x')) if self.is_typing => {
                if self.is_all_selected {
                    self.display.copy(&self.typed)?;
                    if letter == 'x' {
                        self.typed.clear();
                        self.stale = true;
                    }
                }
            }
            Key::Ctrl(letter @ ('c' | 'x')) => {
                if let Some(tab) = self.tab() {
                    tab.copy(letter == 'x');
                }
            }
            Key::Ctrl('a') if !self.is_typing => {
                if let Some(tab) = self.tab() {
                    tab.send(Command::SelectAll);
                }
            }
            Key::Tab if self.keys.ctrl() && self.keys.shift() => self.select((self.current + tabs - 1) % tabs),
            Key::Tab if self.keys.ctrl() => self.select((self.current + 1) % tabs),
            Key::Left if self.keys.alt() => self.travel(false),
            Key::Right if self.keys.alt() => self.travel(true),
            key if self.is_typing => self.edit(key),
            key => self.page_key(key),
        }
        Ok(())
    }

    fn edit(&mut self, key: Key) {
        self.stale = true;
        let selected = std::mem::take(&mut self.is_all_selected);
        match key {
            Key::Char(_) | Key::Backspace | Key::Delete if selected => {
                self.typed.clear();
                if let Key::Char(c) = key {
                    self.typed.push(c);
                }
            }
            Key::Char(c) => self.typed.push(c),
            Key::Backspace => drop(self.typed.pop()),
            Key::Escape => self.type_address(false),
            Key::Ctrl('a') => self.is_all_selected = true,
            Key::Enter => {
                let url = resolve(&self.typed);
                if let Some(tab) = self.tab() {
                    tab.open(&url);
                }
                self.is_typing = false;
            }
            _ => {}
        }
    }

    fn page_key(&mut self, key: Key) {
        let page = self.page.1 as i32 - LINE_STEP;
        let is_editing = self.tab().is_some_and(|t| t.editing);
        let step = match key {
            _ if is_editing => None,
            Key::Down => Some(LINE_STEP),
            Key::Up => Some(-LINE_STEP),
            Key::PageDown | Key::Char(' ') => Some(page),
            Key::PageUp => Some(-page),
            Key::Home => Some(i32::MIN / 2),
            Key::End => Some(i32::MAX / 2),
            _ => None,
        };
        if let Some(step) = step {
            self.scroll_by(step);
        }
        let modifiers = self.modifiers();
        if let (Some(key), Some(tab)) = (page_key(key), self.tab()) {
            tab.send(Command::Key { key, modifiers });
        }
    }

    fn paste(&mut self, text: &str) {
        let line: String = text.chars().filter(|c| !c.is_control()).collect();
        if !self.is_typing {
            if let Some(tab) = self.tab() {
                tab.send(Command::Insert(text.into()));
            }
            return;
        }
        if std::mem::take(&mut self.is_all_selected) {
            self.typed.clear();
        }
        self.typed.push_str(&line);
        self.stale = true;
    }

    fn input(&mut self, input: Input) -> io::Result<()> {
        match input {
            Input::Ready => self.display.open(TITLE, LEAST_SIZE)?,
            Input::Resized(width, height) => {
                let size = match (width, height) {
                    (0, _) | (_, 0) if self.size.0 > 0 => self.size,
                    (0, _) | (_, 0) => FIRST_SIZE,
                    size => (size.0.max(LEAST_SIZE.0), size.1.max(LEAST_SIZE.1)),
                };
                if size != self.size {
                    self.size = size;
                    self.pixels = vec![0; size.0 as usize * size.1 as usize];
                    self.canvas.invalidate();
                    self.fit();
                }
                self.stale = true;
            }
            Input::Pointer(x, y) => self.moved(x, y),
            Input::Left => {
                self.stale |= self.hovered.take().is_some();
                self.point(Pointer::Leave, false);
            }
            Input::Button(code, is_down) => self.button(code, is_down)?,
            Input::Wheel(amount) => self.wheel(amount),
            Input::Key(code, is_down) => {
                let key = self.keys.translate(code, if is_down { PRESSED } else { RELEASED });
                self.held = None;
                if key != Key::None {
                    if let Some((delay, _)) = self.repeat {
                        self.held = Some(Held {
                            key,
                            next: Instant::now() + delay,
                        });
                    }
                    self.key(key)?;
                }
            }
            Input::Focus(_) => {
                self.keys = Keymap::default();
                self.held = None;
            }
            Input::Repeat(rate, delay) => {
                let period = Duration::from_secs(1).checked_div(rate);
                self.repeat = period.map(|p| (Duration::from_millis(delay.into()), p));
            }
            Input::Pasted(text) => self.paste(&text),
            Input::Drawn => self.set_seen(true),
            Input::Closed => self.closing = true,
        }
        Ok(())
    }

    fn show_films(&mut self) {
        for (index, tab) in self.tabs.iter_mut().enumerate() {
            let films = tab.show_films();
            if index == self.current && !films.is_empty() {
                let places = tab.places_of(&films);
                self.canvas.update_places(tab, self.faces, &places);
                self.stale = true;
            }
        }
    }

    fn collect(&mut self) -> io::Result<()> {
        self.show_films();
        let height = self.page.1;
        let mut to_open = Vec::new();
        let mut copied = None;
        let mut has_new_title = false;
        let (mut pick, mut save) = (None, None);
        for (index, tab) in self.tabs.iter_mut().enumerate() {
            let (reports, closed) = tab.take_reports();
            let before = tab.top;
            let changes = tab.apply(reports, height);
            changes.log.iter().for_each(|line| eprintln!("page: {line}"));
            if closed {
                eprintln!("the page engine stopped at {}", tab.url);
                tab.fail();
            }
            to_open.extend(changes.open);
            copied = changes.copied.or(copied);
            if index != self.current {
                self.stale |= changes.chrome;
                continue;
            }
            pick = changes.pick.or(pick);
            save = changes.save.or(save);
            has_new_title |= changes.chrome;
            self.stale |= changes.scene || changes.hint || changes.chrome || closed || tab.top != before;
        }
        self.rouse();
        if let Some(Pick { multiple, folder }) = pick {
            let mode = match folder {
                true => Mode::Folder,
                false => Mode::Open { multiple },
            };
            self.open_dialog(Picker::new(mode, ""), Purpose::Send);
        }
        if let Some(Save { name, bytes }) = save {
            self.open_dialog(Picker::new(Mode::Save, &name), Purpose::Save(bytes));
        }
        if let Some(text) = copied {
            self.display.copy(&text)?;
        }
        for url in to_open {
            self.new_tab(&url, false)?;
        }
        if has_new_title {
            let title = self.tab().map_or_else(String::new, |t| t.title.clone());
            self.display.set_title(&format!("{title} — {TITLE}"));
        }
        Ok(())
    }

    fn look(&self, tab: &Tab<Engine>) -> Look {
        Look {
            titles: self.tabs.iter().map(|t| t.title.clone()).collect(),
            current: self.current,
            address: match self.is_typing {
                true => self.typed.clone(),
                false => shown(&tab.url),
            },
            is_typing: self.is_typing,
            is_all_selected: self.is_all_selected,
            is_loading: tab.loading,
            can_travel: (tab.can_travel(false), tab.can_travel(true)),
            progress: tab.progress,
            hovered: self.hovered,
        }
    }

    fn differences(&self, now: &Shown) -> Damage {
        let mut damage = Damage::new();
        let whole = Rect::sized(now.size.0, now.size.1);
        let Some(old) = &self.shown else {
            damage.add(whole);
            return damage;
        };
        let redraws_all = (old.size, old.has_page) != (now.size, now.has_page);
        if redraws_all || old.picker != now.picker || self.dialog.is_some() {
            damage.add(whole);
        }
        if old.look != now.look {
            damage.add(Rect::sized(now.size.0, chrome::height(self.tabs.len())));
        }
        if old.thumb != now.thumb {
            let bar = Rect::new(self.page.0 as i32, self.top(), SCROLL_WIDTH, self.page.1);
            damage.add(bar.intersect(&whole));
        }
        if old.link != now.link {
            damage.add(chrome::hint_area(now.size));
        }
        damage
    }

    fn draw(&mut self) -> io::Result<()> {
        let (width, height) = self.size;
        let page = Rect::new(0, self.top(), self.page.0, self.page.1);
        let thumb = self.thumb();
        let Some(tab) = self.tabs.get(self.current).filter(|_| width > 0) else {
            return Ok(());
        };
        let now = Shown {
            size: self.size,
            has_page: tab.is_shown(),
            thumb,
            link: tab.link.clone(),
            look: self.look(tab),
            picker: self.dialog_turn,
        };
        let mut damage = self.differences(&now);
        if let Some(tab) = self.tabs.get_mut(self.current).filter(|_| now.has_page) {
            for rect in self.canvas.update(tab, self.faces, self.page).rects() {
                damage.add(rect.offset(0, page.y));
            }
        }
        let Ok(mut target) = ImageMut::new(&mut self.pixels, width, height, width as usize) else {
            return Ok(());
        };
        let bar = Rect::sized(width, page.y as u32);
        for rect in damage.rects() {
            target.set_clip(*rect);
            if now.has_page {
                target.fill(Rect::new(page.right() as i32, page.y, SCROLL_WIDTH, page.height), BLANK);
                self.canvas.show_part(&mut target, page, rect.offset(0, -page.y));
            } else {
                target.fill(Rect::new(0, page.y, width, page.height), BLANK);
            }
            if let Some(thumb) = now.thumb {
                chrome::draw_thumb(&mut target, thumb);
            }
            if let Some(link) = &now.link {
                chrome::draw_hint(&mut target, self.faces, link, self.size);
            }
            if !rect.intersect(&bar).is_empty() {
                chrome::draw(&mut target, self.faces, width, &now.look);
            }
            if let Some(dialog) = &self.dialog {
                dialog.picker.draw(&mut target, self.faces, self.size);
            }
        }
        if let Ok(image) = Image::new(&self.pixels, width, height, width as usize) {
            self.display.show(&image, &damage)?;
        }
        self.shown = Some(now);
        self.stale = false;
        Ok(())
    }

    fn event(&mut self, event: Event) -> io::Result<()> {
        match event {
            Event::Display(object, opcode, body) => match self.display.handle(object, opcode, &body)? {
                Some(input) => self.input(input),
                None => Ok(()),
            },
            Event::Input(input) => self.input(input),
            Event::Descriptor(descriptor) => {
                self.display.keep_descriptor(descriptor);
                Ok(())
            }
            Event::Page => Ok(()),
            Event::Gone => Err(io::Error::other("the Wayland server closed the connection")),
        }
    }

    fn repeat_key(&mut self) -> io::Result<()> {
        let now = Instant::now();
        let period = self.repeat.map_or(IDLE, |(_, period)| period);
        let due = self.held.as_mut().filter(|h| h.next <= now).map(|h| {
            h.next = now + period;
            h.key
        });
        due.map_or(Ok(()), |key| self.key(key))
    }

    pub fn run(mut self, events: &Receiver<Event>, url: &str) -> io::Result<()> {
        let mut last = Instant::now();
        let mut is_moving = false;
        while !self.closing {
            let held = self
                .held
                .as_ref()
                .map(|h| h.next.saturating_duration_since(Instant::now()));
            let frame = (is_moving || self.stale).then(|| FRAME.saturating_sub(last.elapsed()));
            let frame = frame.filter(|_| self.display.can_show());
            let unseen = self.display.waits_for().filter(|_| self.is_seen);
            let unseen = unseen.map(|w| HIDDEN_AFTER.saturating_sub(w));
            let wait = held.into_iter().chain(frame).chain(unseen).min().unwrap_or(IDLE);
            match events.recv_timeout(wait) {
                Ok(event) => {
                    self.event(event)?;
                    for event in events.try_iter() {
                        self.event(event)?;
                    }
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return Ok(()),
            }
            if self.tabs.is_empty() && self.size.0 > 0 && !self.closing {
                self.new_tab(url, true)?;
            }
            self.repeat_key()?;
            self.collect()?;
            if self.display.waits_for().is_some_and(|w| w >= HIDDEN_AFTER) {
                self.set_seen(false);
            }
            if last.elapsed() >= FRAME && self.display.can_show() {
                last = Instant::now();
                is_moving = self.glide();
                if self.stale {
                    self.draw()?;
                }
            }
            self.display.flush()?;
        }
        Ok(())
    }
}
