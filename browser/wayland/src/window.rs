use std::io;
use std::path::Path;
use std::process::{Command as Program, Stdio};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};
use std::time::{Duration, Instant};

use hxdraw::{Damage, Image, ImageMut, Rect};
use hxkeymap::Key;
use hxweb_scene::{Scale, Typefaces};
use hxweb_wire::{Command, Key as PageKey, Modifiers, Pointer};
use nook_browser_core::{Canvas, Life, Pick, SEARCH, START, Save, Tab, resolve, shown};

use crate::Event;
use crate::brush::{Brush, TEXT_SIZE};
use crate::card::{self, Answer, Card, Subject};
use crate::chrome::{self, Label, Look, PLAIN_ZOOM, Part, SCROLL_WIDTH, Suggestion, Trust};
use crate::commands::{self, Switch, Task};
use crate::display::{Display, Input, Scroll, Shape, Stance};
use crate::engine::Engine;
use crate::field::{Field, Held};
use crate::finder::{Finder, FinderPart};
use crate::host::Host;
use crate::icons::Icon;
use crate::keyboard::{Keyboard, Press};
use crate::menu::{Menu, Outcome, Row};
use crate::picker::{self, Choice, Mode, Picker};
use crate::sheet::Sheet;
use crate::shelf::Shelf;
use crate::theme::Theme;

const TITLE: &str = "Nook Browser";
const FIRST_SIZE: (u32, u32) = (1240, 820);
const LEAST_SIZE: (u32, u32) = (480, 320);
const LEFT: u32 = 0x110;
const RIGHT: u32 = 0x111;
const MIDDLE: u32 = 0x112;
const BACK_BUTTON: u32 = 0x113;
const FORWARD_BUTTON: u32 = 0x114;
const FRAME: Duration = Duration::from_millis(5);
const DOUBLE_CLICK: Duration = Duration::from_millis(400);
const IDLE: Duration = Duration::from_secs(3600);
const TIP_AFTER: Duration = Duration::from_millis(700);
const NOTICE_TIME: Duration = Duration::from_secs(4);
const FILM_TIME: Duration = Duration::from_secs(10);
const SAVE_EVERY: Duration = Duration::from_secs(60);
const WHEEL_SCALE: f32 = 7.0;
const LINE_STEP: i32 = 60;
const THUMB_LEAST: u32 = 28;
const EDGE: i32 = 5;
const HIDDEN_AFTER: Duration = Duration::from_secs(2);
const LONGEST_STEP: f32 = 0.05;
const MAX_SUGGESTIONS: usize = 7;
const MAX_CLOSED: usize = 20;
const MAX_SAVED: usize = 50;
const LOOK_CHECK: Duration = Duration::from_secs(1);

#[derive(PartialEq)]
struct Shown {
    size: (u32, u32),
    pixels: (u32, u32),
    has_page: bool,
    thumb: Option<Rect>,
    is_held: bool,
    link: Option<String>,
    look: Look,
    theme: Theme,
    turn: u64,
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

struct Repeated {
    key: Key,
    next: Instant,
}

#[derive(Default)]
struct Offers {
    rows: Vec<Suggestion>,
    chosen: Option<usize>,
    typed: String,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Drag {
    Nothing,
    Page,
    Thumb(i32),
    Tab(usize),
    Address,
    Finder,
}

pub struct Window {
    display: Display,
    faces: &'static Typefaces<'static>,
    sender: Sender<Event>,
    sheets: Vec<Sheet>,
    current: usize,
    canvas: Canvas,
    pixels: Vec<u32>,
    size: (u32, u32),
    keys: Keyboard,
    repeated: Option<Repeated>,
    repeat: Option<(Duration, Duration)>,
    pointer: (i32, i32),
    hovered: Option<Part>,
    hovered_at: Instant,
    has_tip: bool,
    drag: Drag,
    field: Field,
    is_typing: bool,
    offers: Offers,
    last_click: Option<(Instant, Part)>,
    last_scroll: Instant,
    stance: Stance,
    stale: bool,
    dialog: Option<Dialog>,
    menu: Option<Menu<Task>>,
    finder: Option<Finder>,
    card: Option<Card>,
    notice: Option<(String, Instant)>,
    turn: u64,
    shown: Option<Shown>,
    is_seen: bool,
    shelf: Shelf,
    has_news: bool,
    saved_at: Instant,
    closed: Vec<String>,
    saved: Vec<String>,
    film_at: Option<Instant>,
    closing: bool,
    host: Host,
    system: Option<Theme>,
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

fn trust(url: &str) -> Trust {
    match url.split_once(':') {
        Some(("https", _)) => Trust::Secure,
        Some(("http", _)) => Trust::Open,
        _ => Trust::Own,
    }
}

fn watch_look(look: fn() -> Theme, events: Sender<Event>) {
    std::thread::spawn(move || {
        let mut before = look();
        loop {
            std::thread::sleep(LOOK_CHECK);
            let now = look();
            if std::mem::replace(&mut before, now) != now && events.send(Event::Look).is_err() {
                return;
            }
        }
    });
}

fn is_web(url: &str) -> bool {
    trust(url) != Trust::Own
}

fn show_file(opener: &str, path: &str) -> io::Result<()> {
    let mut opener = Program::new(opener)
        .arg(path)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    std::thread::spawn(move || opener.wait());
    Ok(())
}

impl Window {
    pub fn new(host: Host, sender: Sender<Event>) -> io::Result<Self> {
        let now = Instant::now();
        if let Some(look) = host.look {
            watch_look(look, sender.clone());
        }
        Ok(Self {
            display: Display::connect(sender.clone())?,
            faces: host.faces,
            sender,
            sheets: Vec::new(),
            current: 0,
            canvas: Canvas::default(),
            pixels: Vec::new(),
            size: (0, 0),
            keys: Keyboard::default(),
            repeated: None,
            repeat: Some((Duration::from_millis(400), Duration::from_millis(30))),
            pointer: (0, 0),
            hovered: None,
            hovered_at: now,
            has_tip: false,
            drag: Drag::Nothing,
            field: Field::default(),
            is_typing: false,
            offers: Offers::default(),
            last_click: None,
            last_scroll: now,
            stance: Stance::default(),
            stale: true,
            dialog: None,
            menu: None,
            finder: None,
            card: None,
            notice: None,
            turn: 0,
            shown: None,
            is_seen: true,
            shelf: Shelf::open(),
            has_news: false,
            saved_at: now,
            closed: Vec::new(),
            saved: Vec::new(),
            film_at: None,
            closing: false,
            host,
            system: host.look.map(|look| look()),
        })
    }

    const fn turned(&mut self) {
        self.turn += 1;
        self.stale = true;
    }

    fn sheet(&mut self) -> Option<&mut Sheet> {
        self.sheets.get_mut(self.current)
    }

    fn tab(&mut self) -> Option<&mut Tab<Engine>> {
        self.sheet().map(|s| &mut s.tab)
    }

    fn url(&self) -> &str {
        self.sheets.get(self.current).map_or(START, |s| &s.tab.url)
    }

    const fn shows_marks(&self) -> bool {
        self.shelf.settings.shows_bookmarks && !self.shelf.bookmarks.is_empty()
    }

    const fn top(&self) -> i32 {
        chrome::height(self.shows_marks(), self.stance.is_fullscreen) as i32
    }

    fn track(&self) -> Rect {
        let top = self.top();
        let left = self.size.0.saturating_sub(SCROLL_WIDTH) as i32;
        Rect::new(left, top, SCROLL_WIDTH, self.size.1.saturating_sub(top as u32))
    }

    fn page_pixels(&self) -> Rect {
        let scale = Scale(self.display.scale());
        let (width, height) = self.display.pixels(self.size);
        let top = scale.place(self.top());
        let bar = scale.length(SCROLL_WIDTH);
        Rect::new(
            0,
            top,
            width.saturating_sub(bar).max(1),
            height.saturating_sub(top as u32).max(1),
        )
    }

    fn fit(&mut self) {
        let (page, scale) = (self.page_pixels(), self.display.scale());
        let room = (
            (page.width as f32 / scale).round() as u32,
            (page.height as f32 / scale).round() as u32,
        );
        self.sheets.iter_mut().for_each(|s| s.fit(room));
        let factor = self.sheets.get(self.current).map_or(1.0, Sheet::factor);
        self.canvas.set_scale(Scale(scale * factor));
        self.stale = true;
    }

    fn new_tab(&mut self, url: &str, select: bool) -> io::Result<()> {
        let is_dark = self.prefers_dark(url);
        let mut tab = Tab::new(Engine::start(self.host, self.sender.clone())?);
        tab.allowed = self.shelf.settings.allowed;
        let at = if self.sheets.is_empty() { 0 } else { self.current + 1 };
        let at = if select && url == START { self.sheets.len() } else { at };
        self.sheets.insert(at, Sheet::new(tab));
        self.fit();
        if let Some(sheet) = self.sheets.get_mut(at) {
            sheet.prefer(is_dark);
            sheet.tab.open(url);
        }
        if select {
            self.select(at);
            self.type_address(url == START);
        }
        Ok(())
    }

    fn select(&mut self, index: usize) {
        self.current = index.min(self.sheets.len().saturating_sub(1));
        self.type_address(false);
        self.finder = None;
        self.canvas.invalidate();
        self.shown = None;
        self.fit();
        self.turned();
        self.tell_visible();
        self.rouse();
        self.name_window();
    }

    fn name_window(&mut self) {
        let title = self.tab().map_or_else(String::new, |t| t.title.clone());
        self.display.set_title(&format!("{title} — {TITLE}"));
    }

    fn tell_visible(&self) {
        for (index, sheet) in self.sheets.iter().enumerate() {
            let is_visible = self.is_seen && index == self.current;
            sheet.tab.send(Command::Visible(is_visible));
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
            eprintln!("nook-browser: cannot restart the page: {e}");
        }
    }

    fn close_tab(&mut self, index: usize) {
        if index >= self.sheets.len() {
            return;
        }
        let sheet = self.sheets.remove(index);
        if is_web(&sheet.tab.url) {
            self.closed.push(sheet.tab.url.clone());
            let excess = self.closed.len().saturating_sub(MAX_CLOSED);
            self.closed.drain(..excess);
        }
        self.closing = self.sheets.is_empty();
        let next = self.current - usize::from(index < self.current);
        self.select(next);
    }

    fn close_others(&mut self, kept: usize) {
        for index in (0..self.sheets.len()).rev().filter(|i| *i != kept) {
            self.close_tab(index);
        }
    }

    fn type_address(&mut self, is_typing: bool) {
        self.is_typing = is_typing;
        self.offers = Offers::default();
        self.field.set(&shown(self.url()));
        if is_typing {
            self.finder = None;
            self.field.select_all();
        }
        self.turned();
    }

    fn travel(&mut self, forward: bool) {
        if let Some(sheet) = self.sheet() {
            sheet.stop();
            sheet.tab.travel(forward);
        }
    }

    fn reload(&mut self) -> io::Result<()> {
        let engine = match self.tab() {
            Some(tab) if tab.life != Life::Awake => Some(Engine::start(self.host, self.sender.clone())?),
            _ => None,
        };
        if let Some(sheet) = self.sheet() {
            let resize = sheet.resize_command();
            let tab = &mut sheet.tab;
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

    fn open(&mut self, url: &str) {
        let is_dark = self.prefers_dark(url);
        if let Some(sheet) = self.sheet() {
            sheet.stop();
            sheet.prefer(is_dark);
            sheet.tab.open(url);
        }
        self.type_address(false);
    }

    fn zoom(&mut self, change: impl FnOnce(&mut Sheet)) {
        if let Some(sheet) = self.sheet() {
            let before = sheet.factor();
            change(sheet);
            let by = before / sheet.factor();
            let top = (sheet.tab.top as f32 * by) as i32;
            (sheet.tab.top, sheet.tab.goal) = (top, top);
        }
        self.fit();
        self.turned();
    }

    fn wheel(&mut self, scroll: Scroll) {
        if let Some(dialog) = &mut self.dialog {
            if scroll.amount != 0.0 {
                dialog.picker.wheel(scroll.amount.signum() as i32 * 3, self.size);
                self.turned();
            }
            return;
        }
        if self.menu.is_some() || self.card.is_some() {
            return;
        }
        let now = Instant::now();
        let since = (now - std::mem::replace(&mut self.last_scroll, now)).as_secs_f32();
        let zooms = self.keys.ctrl() && scroll.amount != 0.0 && !scroll.is_smooth;
        if zooms {
            return self.zoom(|s| s.change_zoom(scroll.amount < 0.0));
        }
        let (pointer, top) = (self.pointer, self.top());
        if let Some(sheet) = self.sheet() {
            let (at, factor) = (sheet.page_point(pointer, top), sheet.factor());
            if scroll.is_smooth && scroll.amount != 0.0 {
                sheet.follow(at, scroll.amount / factor, since);
            } else if scroll.amount != 0.0 {
                sheet.stop();
                let step = (scroll.amount * WHEEL_SCALE / factor) as i32;
                sheet.tab.wheel(at, step, sheet.size.1);
            }
            if scroll.is_over {
                sheet.let_go(since);
            }
            self.stale = true;
        }
    }

    fn thumb(&self) -> Option<Rect> {
        self.sheets.get(self.current)?.thumb(self.track(), THUMB_LEAST)
    }

    fn drag_thumb(&mut self, grip: i32) {
        let (track, y) = (self.track(), self.pointer.1);
        if let (Some(thumb), Some(sheet)) = (self.thumb(), self.sheet()) {
            sheet.drag_to(track, thumb, y - grip);
            self.stale = true;
        }
    }

    fn modifiers(&self) -> Modifiers {
        Modifiers {
            shift: self.keys.shift(),
            control: self.keys.ctrl(),
            alt: self.keys.alt(),
        }
    }

    const fn held(&self) -> Held {
        Held {
            shift: self.keys.shift(),
            ctrl: self.keys.ctrl(),
        }
    }

    fn point(&mut self, action: Pointer, control: bool) {
        let mut modifiers = self.modifiers();
        modifiers.control |= control;
        let (pointer, top) = (self.pointer, self.top());
        if let Some(sheet) = self.sheet() {
            let (x, y) = sheet.page_point(pointer, top);
            sheet.tab.send(Command::Pointer {
                action,
                x,
                y,
                modifiers,
            });
        }
    }

    fn look(&self, tab: &Tab<Engine>) -> Look {
        let labels = self.sheets.iter().map(|s| Label {
            title: s.tab.title.clone(),
            is_loading: s.tab.loading,
        });
        let marks = self.shelf.bookmarks.iter().filter(|_| self.shows_marks());
        Look {
            width: self.size.0,
            labels: labels.collect(),
            current: self.current,
            address: shown(&tab.url),
            field: self.field.clone(),
            is_typing: self.is_typing,
            trust: if tab.has_failed { Trust::Failed } else { trust(&tab.url) },
            is_marked: self.shelf.is_marked(&tab.url),
            marks: marks.map(|p| p.title.clone()).collect(),
            shows_marks: self.shows_marks(),
            is_loading: tab.loading,
            can_travel: (tab.can_travel(false), tab.can_travel(true)),
            progress: tab.progress,
            hovered: self.hovered,
            zoom: self.sheets.get(self.current).map_or(PLAIN_ZOOM, |s| s.zoom),
            has_main_menu: self.menu.as_ref().is_some_and(Menu::hangs_left),
            is_active: self.stance.is_active,
            is_maximized: self.stance.is_maximized,
            is_fullscreen: self.stance.is_fullscreen,
            is_framed: self.stance.is_framed,
        }
    }

    fn current_look(&self) -> Option<Look> {
        Some(self.look(&self.sheets.get(self.current)?.tab))
    }

    fn part_at_pointer(&self) -> Option<Part> {
        let (x, y) = self.pointer;
        self.current_look()?.part_at(x, y)
    }

    fn edges(&self) -> u32 {
        const TOP: u32 = 1;
        const BOTTOM: u32 = 2;
        const LEFT_EDGE: u32 = 4;
        const RIGHT_EDGE: u32 = 8;
        if !self.stance.floats() {
            return 0;
        }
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

    fn cursor(&mut self) -> Shape {
        const EDGES: [(u32, Shape); 8] = [
            (1, Shape::Top),
            (2, Shape::Bottom),
            (4, Shape::Left),
            (8, Shape::Right),
            (5, Shape::TopLeft),
            (9, Shape::TopRight),
            (6, Shape::BottomLeft),
            (10, Shape::BottomRight),
        ];
        let edges = self.edges();
        if let Some((_, shape)) = EDGES.iter().find(|(edge, _)| *edge == edges) {
            return *shape;
        }
        if self.is_over_finder() == Some(FinderPart::Field) {
            return Shape::Text;
        }
        let (hovered, over_offers) = (self.hovered, self.offer_at_pointer().is_some());
        match (hovered, self.tab()) {
            _ if over_offers => Shape::Arrow,
            (Some(Part::Address), _) => Shape::Text,
            (None, Some(tab)) if tab.over_text => Shape::Text,
            (None, Some(tab)) if tab.link.is_some() => Shape::Hand,
            _ => Shape::Arrow,
        }
    }

    fn offer_at_pointer(&self) -> Option<usize> {
        let (x, y) = self.pointer;
        let count = self.offers.rows.len();
        self.current_look()?
            .suggestion_at(count, x, y)
            .filter(|_| self.is_typing)
    }

    fn is_over_finder(&self) -> Option<FinderPart> {
        let finder = self.finder.as_ref()?;
        finder.part_at(self.pointer, self.size.0, self.top() as u32)
    }

    fn over_dialog(&mut self) {
        let changed = match &mut self.dialog {
            Some(dialog) => dialog.picker.moved(self.pointer, self.size),
            None => self.card.as_mut().is_some_and(|c| c.moved(self.pointer, self.size)),
        };
        if changed {
            self.turned();
        }
    }

    fn moved(&mut self, x: i32, y: i32) {
        self.pointer = (x, y);
        if self.dialog.is_some() || self.card.is_some() {
            self.over_dialog();
            return self.display.set_cursor(Shape::Arrow);
        }
        if let Some(menu) = &mut self.menu {
            if menu.moved(x, y, self.faces) {
                self.turned();
            }
            return self.display.set_cursor(Shape::Arrow);
        }
        match self.drag {
            Drag::Thumb(grip) => return self.drag_thumb(grip),
            Drag::Tab(from) => return self.drag_tab(from),
            Drag::Address => {
                let area = self.current_look().map(|l| l.text_area());
                let left = area.map_or(0, |a| a.x);
                self.field.point(self.faces, TEXT_SIZE, (x - left) as f32, true);
                return self.stale = true;
            }
            Drag::Finder => {
                let (width, top) = (self.size.0, self.top() as u32);
                if let Some(finder) = &mut self.finder {
                    let left = finder.text_area(width, top).x;
                    finder.field.point(self.faces, TEXT_SIZE, (x - left) as f32, true);
                }
                return self.turned();
            }
            Drag::Nothing | Drag::Page => {}
        }
        if let Some(offer) = self.offer_at_pointer() {
            if self.offers.chosen.replace(offer) != Some(offer) {
                self.turned();
            }
            return self.display.set_cursor(Shape::Arrow);
        }
        let is_inside = x >= 0 && y >= 0 && x < self.size.0 as i32 && y < self.size.1 as i32;
        let hovered = self.part_at_pointer().filter(|_| is_inside);
        if std::mem::replace(&mut self.hovered, hovered) != hovered {
            self.hovered_at = Instant::now();
            self.stale = true;
            self.turn += u64::from(std::mem::take(&mut self.has_tip));
        }
        let shape = self.cursor();
        self.display.set_cursor(shape);
        let over_page = hovered.is_none() && is_inside && self.is_over_finder().is_none();
        if over_page || self.drag == Drag::Page {
            self.point(Pointer::Move, false);
        }
    }

    fn drag_tab(&mut self, from: usize) {
        let Some(look) = self.current_look() else {
            return;
        };
        let x = self.pointer.0;
        let over = (0..self.sheets.len()).find(|index| {
            let area = look.area(Part::Tab(*index));
            (i64::from(area.x)..area.right()).contains(&i64::from(x))
        });
        if let Some(to) = over.filter(|to| *to != from) {
            let sheet = self.sheets.remove(from);
            self.sheets.insert(to, sheet);
            self.current = to;
            self.drag = Drag::Tab(to);
            self.stale = true;
        }
    }

    fn is_double_click(&mut self, part: Part) -> bool {
        let now = Instant::now();
        let is_double = self
            .last_click
            .is_some_and(|(at, last)| last == part && now - at < DOUBLE_CLICK);
        self.last_click = (!is_double).then_some((now, part));
        is_double
    }

    fn released(&mut self, code: u32) -> io::Result<()> {
        if let Some(dialog) = &mut self.dialog {
            dialog.picker.released();
        }
        match std::mem::replace(&mut self.drag, Drag::Nothing) {
            Drag::Page => self.point(Pointer::Release, code == MIDDLE),
            Drag::Address if !self.field.selected().is_empty() => {
                self.display.select(self.field.selected())?;
            }
            Drag::Thumb(_) => self.stale = true,
            _ => {}
        }
        Ok(())
    }

    fn button(&mut self, code: u32, is_down: bool) -> io::Result<()> {
        if !is_down {
            return self.released(code);
        }
        self.hide_tip();
        if let Some(dialog) = &mut self.dialog {
            if code == LEFT {
                let choice = dialog.picker.click(self.pointer, self.size, self.keys.ctrl());
                self.answer(choice);
            }
            return Ok(());
        }
        if let Some(card) = &self.card {
            let answer = card.click(self.pointer, self.size);
            if answer != Answer::Stay {
                self.card = None;
                self.turned();
            }
            if let Answer::Open(address) = answer {
                self.new_tab(address, true)?;
            }
            return Ok(());
        }
        if let Some(menu) = &mut self.menu {
            let outcome = menu.click(self.pointer.0, self.pointer.1, self.faces);
            return self.decide(outcome);
        }
        let edges = self.edges();
        if code == LEFT && edges != 0 {
            self.display.resize_from(edges);
            return Ok(());
        }
        if let Some(offer) = self.offer_at_pointer() {
            self.offers.chosen = Some(offer);
            return self.accept_address(code == MIDDLE || self.keys.ctrl());
        }
        if let Some(part) = self.is_over_finder() {
            self.press_finder(part);
            return Ok(());
        }
        if let Some(part) = self.part_at_pointer() {
            return match code {
                LEFT => self.press_part(part),
                MIDDLE => self.press_middle(part),
                RIGHT => {
                    self.press_right(part);
                    Ok(())
                }
                _ => Ok(()),
            };
        }
        self.press_page(code)
    }

    fn press_page(&mut self, code: u32) -> io::Result<()> {
        if self.is_typing {
            self.type_address(false);
        }
        if let Some(sheet) = self.sheet() {
            sheet.stop();
        }
        match code {
            BACK_BUTTON => self.travel(false),
            FORWARD_BUTTON => self.travel(true),
            _ if self.track().contains(self.pointer.0, self.pointer.1) => {
                if let Some(thumb) = self.thumb() {
                    let y = self.pointer.1;
                    let grip = match thumb.contains(self.pointer.0, y) {
                        true => y - thumb.y,
                        false => thumb.height as i32 / 2,
                    };
                    self.drag = Drag::Thumb(grip);
                    self.drag_thumb(grip);
                }
            }
            RIGHT => self.point(Pointer::Context, false),
            MIDDLE if self.tab().is_some_and(|t| t.editing && t.link.is_none()) => self.display.paste_selection()?,
            LEFT | MIDDLE => {
                self.drag = Drag::Page;
                self.point(Pointer::Press, false);
            }
            _ => {}
        }
        Ok(())
    }

    fn press_middle(&mut self, part: Part) -> io::Result<()> {
        match part {
            Part::Tab(index) | Part::CloseTab(index) => self.close_tab(index),
            Part::Mark(index) => {
                if let Some(page) = self.shelf.bookmarks.get(index) {
                    let url = page.url.clone();
                    self.new_tab(&url, false)?;
                }
            }
            Part::Address => {
                if !self.is_typing {
                    self.type_address(true);
                }
                self.display.paste_selection()?;
            }
            _ => {}
        }
        Ok(())
    }

    fn press_right(&mut self, part: Part) {
        let rows = match part {
            Part::Tab(index) | Part::CloseTab(index) => {
                commands::tab_menu(index, self.sheets.len(), !self.closed.is_empty())
            }
            Part::Mark(index) => match self.shelf.bookmarks.get(index) {
                Some(page) => commands::mark_menu(&page.url),
                None => return,
            },
            Part::Address => {
                if !self.is_typing {
                    self.type_address(true);
                }
                self.offers = Offers::default();
                commands::field_menu(!self.field.selected().is_empty())
            }
            Part::Handle => return self.display.show_window_menu(self.pointer),
            _ => return,
        };
        self.open_menu(rows, self.pointer, false);
    }

    fn open_menu(&mut self, rows: Vec<Row<Task>>, at: (i32, i32), hangs_left: bool) {
        let bounds = Rect::new(4, 4, self.size.0.saturating_sub(8), self.size.1.saturating_sub(8));
        self.menu = Some(Menu::open(rows, self.faces, at, hangs_left, bounds));
        self.drag = Drag::Nothing;
        self.turned();
    }

    fn open_main_menu(&mut self) {
        let Some(area) = self.current_look().map(|l| l.area(Part::MainMenu)) else {
            return;
        };
        let rows = commands::main_menu(
            &self.shelf,
            self.url(),
            !self.closed.is_empty(),
            &self.saved,
            self.system.is_some(),
        );
        let at = if self.stance.is_fullscreen {
            8
        } else {
            area.bottom() as i32 + 4
        };
        self.open_menu(rows, (area.right() as i32, at), true);
    }

    fn open_page_menu(&mut self) {
        let Some(tab) = self.tab() else {
            return;
        };
        let can_travel = (tab.can_travel(false), tab.can_travel(true));
        let rows = commands::page_menu(tab.link.as_deref(), can_travel, tab.editing);
        self.open_menu(rows, self.pointer, false);
    }

    fn press_part(&mut self, part: Part) -> io::Result<()> {
        let is_double = self.is_double_click(part);
        self.stale = true;
        if self.is_typing && !matches!(part, Part::Address | Part::Site) {
            self.type_address(false);
        }
        match part {
            Part::Back => self.travel(false),
            Part::Forward => self.travel(true),
            Part::Reload => self.reload()?,
            Part::Address | Part::Site if !self.is_typing => self.type_address(true),
            Part::Address if is_double => self.field.select_word(),
            Part::Address => {
                let left = self.current_look().map_or(0, |l| l.text_area().x);
                let x = (self.pointer.0 - left) as f32;
                self.field.point(self.faces, TEXT_SIZE, x, self.keys.shift());
                self.drag = Drag::Address;
            }
            Part::Site => self.field.select_all(),
            Part::Zoom => self.zoom(|s| s.zoom = PLAIN_ZOOM),
            Part::Star => self.mark(),
            Part::MainMenu => self.open_main_menu(),
            Part::NewTab => self.new_tab(START, true)?,
            Part::Minimize => self.display.minimize(),
            Part::Maximize => self.toggle_maximized(),
            Part::Close => self.closing = true,
            Part::Tab(index) => {
                if index != self.current {
                    self.select(index);
                }
                self.drag = Drag::Tab(index);
            }
            Part::CloseTab(index) => self.close_tab(index),
            Part::Mark(index) => {
                if let Some(page) = self.shelf.bookmarks.get(index) {
                    let url = page.url.clone();
                    self.open(&url);
                }
            }
            Part::Handle if is_double => self.toggle_maximized(),
            Part::Handle => self.display.drag(),
        }
        Ok(())
    }

    fn toggle_maximized(&mut self) {
        self.display.set_maximized(!self.stance.is_maximized);
    }

    fn mark(&mut self) {
        let Some(tab) = self.tab().filter(|t| is_web(&t.url)) else {
            return;
        };
        let (url, title) = (tab.url.clone(), tab.title.clone());
        self.shelf.toggle_mark(&url, &title);
        self.fit();
        self.turned();
    }

    fn theme(&self) -> Theme {
        let settings = &self.shelf.settings;
        self.system
            .filter(|_| settings.follows_system)
            .unwrap_or_else(|| Theme::new(settings.is_dark, settings.accent))
    }

    fn prefers_dark(&self, url: &str) -> bool {
        self.shelf.settings.has_dark_pages || url == START && self.theme().is_dark
    }

    fn dress(&mut self) {
        for index in 0..self.sheets.len() {
            let is_dark = self.prefers_dark(&self.sheets[index].tab.url);
            self.sheets[index].prefer(is_dark);
        }
        self.fit();
        self.shown = None;
        self.turned();
    }

    fn toggle(&mut self, which: Switch) -> io::Result<()> {
        let is_on = commands::switch(&mut self.shelf.settings, which);
        *is_on = !*is_on;
        self.shelf.save_settings();
        let settings = self.shelf.settings;
        for sheet in &mut self.sheets {
            sheet.tab.allowed = settings.allowed;
            sheet.tab.send(Command::Allow(settings.allowed));
        }
        self.dress();
        if matches!(which, Switch::Scripts | Switch::Styles | Switch::Images | Switch::Fonts) {
            self.reload()?;
        }
        Ok(())
    }

    fn say(&mut self, text: &str) {
        self.notice = Some((text.into(), Instant::now()));
        self.turned();
    }

    fn decide(&mut self, outcome: Outcome<Task>) -> io::Result<()> {
        self.turned();
        match outcome {
            Outcome::Stay => Ok(()),
            Outcome::Close => {
                self.menu = None;
                self.moved(self.pointer.0, self.pointer.1);
                Ok(())
            }
            Outcome::Chosen(task) => {
                self.menu = None;
                self.moved(self.pointer.0, self.pointer.1);
                self.perform(task)
            }
        }
    }

    fn perform(&mut self, task: Task) -> io::Result<()> {
        match task {
            Task::NewTab => self.new_tab(START, true)?,
            Task::CloseTab(index) => self.close_tab(index),
            Task::CloseOthers(index) => self.close_others(index),
            Task::Duplicate(index) => {
                if let Some(url) = self.sheets.get(index).map(|s| s.tab.url.clone()) {
                    self.new_tab(&url, true)?;
                }
            }
            Task::Reopen => {
                if let Some(url) = self.closed.pop() {
                    self.new_tab(&url, true)?;
                }
            }
            Task::Back => self.travel(false),
            Task::Forward => self.travel(true),
            Task::Reload => self.reload()?,
            Task::Home => self.open(START),
            Task::Open(url) => self.open(&url),
            Task::OpenNew(url) => self.new_tab(&url, false)?,
            Task::CopyText(text) => self.display.copy(&text)?,
            Task::Copy => self.copy(false)?,
            Task::Cut => self.copy(true)?,
            Task::Paste => self.display.paste()?,
            Task::SelectAll => self.select_all(),
            Task::Mark => self.mark(),
            Task::Unmark(url) => {
                self.shelf.toggle_mark(&url, "");
                self.fit();
                self.turned();
            }
            Task::ForgetHistory => {
                self.shelf.forget_history();
                self.say("The history is empty now");
            }
            Task::Find => self.open_finder(),
            Task::Zoom(is_larger) => self.zoom(|s| s.change_zoom(is_larger)),
            Task::PlainZoom => self.zoom(|s| s.zoom = PLAIN_ZOOM),
            Task::FullScreen => self.display.set_fullscreen(!self.stance.is_fullscreen),
            Task::Toggle(which) => self.toggle(which)?,
            Task::Accent(index) => {
                self.shelf.settings.accent = index;
                self.shelf.save_settings();
                self.turned();
            }
            Task::ShowFile(path) => {
                if let Err(e) = show_file(self.host.opener, &path) {
                    self.say(&format!("The file cannot be opened: {e}"));
                }
            }
            Task::ShowKeys => self.card = Some(Card::new(Subject::Keys, self.host.connections)),
            Task::ShowAbout => self.card = Some(Card::new(Subject::About, self.host.connections)),
            Task::Quit => self.closing = true,
        }
        Ok(())
    }

    fn copy(&mut self, cut: bool) -> io::Result<()> {
        let field = match &mut self.finder {
            Some(finder) => Some(&mut finder.field),
            None => self.is_typing.then_some(&mut self.field),
        };
        if let Some(field) = field {
            if !field.selected().is_empty() {
                self.display.copy(field.selected())?;
                if cut {
                    field.insert("");
                }
                self.turned();
            }
            return Ok(());
        }
        if let Some(tab) = self.tab() {
            tab.copy(cut);
        }
        Ok(())
    }

    fn select_all(&mut self) {
        if let Some(finder) = &mut self.finder {
            finder.field.select_all();
            self.turned();
        } else if self.is_typing {
            self.field.select_all();
            self.turned();
        } else if let Some(tab) = self.tab() {
            tab.send(Command::SelectAll);
        }
    }

    fn open_finder(&mut self) {
        self.type_address(false);
        let finder = self.finder.get_or_insert_default();
        finder.field.select_all();
        self.search(true);
    }

    fn search(&mut self, is_fresh: bool) {
        let (Some(finder), Some(sheet)) = (&mut self.finder, self.sheets.get_mut(self.current)) else {
            return;
        };
        finder.places = sheet.tab.find(self.faces, finder.field.text());
        finder.drawn = sheet.tab.drawn;
        if is_fresh {
            finder.start_from(sheet.tab.top);
            self.show_found();
        }
        self.turned();
    }

    fn show_found(&mut self) {
        let (Some(finder), Some(sheet)) = (&self.finder, self.sheets.get_mut(self.current)) else {
            return;
        };
        if let Some(place) = finder.places.get(finder.chosen) {
            let (top, tall) = (sheet.tab.goal, sheet.size.1 as i32);
            if place.y < top + 60 || place.bottom() as i32 > top + tall - 60 {
                sheet.scroll_by(place.y - tall / 3 - top);
            }
        }
        self.turned();
    }

    fn step_found(&mut self, forward: bool) {
        if let Some(finder) = &mut self.finder {
            finder.step(forward);
        }
        self.show_found();
    }

    fn press_finder(&mut self, part: FinderPart) {
        match part {
            FinderPart::Before => self.step_found(false),
            FinderPart::Next => self.step_found(true),
            FinderPart::Close => self.finder = None,
            FinderPart::Field => {
                let (width, top, x) = (self.size.0, self.top() as u32, self.pointer.0);
                if let Some(finder) = &mut self.finder {
                    let left = finder.text_area(width, top).x;
                    finder.field.point(self.faces, TEXT_SIZE, (x - left) as f32, false);
                }
                self.drag = Drag::Finder;
            }
            FinderPart::Panel => {}
        }
        self.turned();
    }

    fn answer(&mut self, choice: Choice) {
        self.turned();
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
                    if let Some(sheet) = self.sheets.get(dialog.tab) {
                        sheet.tab.send(Command::Files(files));
                    }
                }
                None => self.say("The files cannot be read or are too large for a page"),
            },
            Purpose::Save(bytes) => {
                if let Some(path) = paths.first() {
                    self.save_file(path, &bytes);
                }
            }
        }
    }

    fn save_file(&mut self, path: &Path, bytes: &[u8]) {
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        match std::fs::write(path, bytes) {
            Ok(()) => {
                self.saved.push(path.to_string_lossy().into_owned());
                let excess = self.saved.len().saturating_sub(MAX_SAVED);
                self.saved.drain(..excess);
                self.say(&format!("Saved {name}"));
            }
            Err(e) => self.say(&format!("Cannot save {name}: {e}")),
        }
    }

    fn open_dialog(&mut self, picker: Picker, purpose: Purpose) {
        self.dialog = Some(Dialog {
            picker,
            purpose,
            tab: self.current,
        });
        self.menu = None;
        self.drag = Drag::Nothing;
        self.turned();
    }

    fn function(&mut self, number: u8) -> io::Result<()> {
        match number {
            3 if self.finder.is_some() => self.step_found(!self.keys.shift()),
            3 => self.open_finder(),
            5 => self.reload()?,
            6 => self.type_address(true),
            10 if self.menu.is_some() => self.decide(Outcome::Close)?,
            10 => self.open_main_menu(),
            11 => self.perform(Task::FullScreen)?,
            _ => {}
        }
        Ok(())
    }

    fn key(&mut self, key: Key) -> io::Result<()> {
        self.hide_tip();
        if let Some(dialog) = &mut self.dialog {
            let held = Held {
                shift: self.keys.shift(),
                ctrl: self.keys.ctrl(),
            };
            let choice = dialog.picker.key(key, held, self.size);
            self.answer(choice);
            return Ok(());
        }
        if self.card.take().is_some() {
            self.turned();
            return Ok(());
        }
        if let Some(menu) = &mut self.menu {
            let outcome = menu.key(key, self.faces);
            return self.decide(outcome);
        }
        let (count, shift) = (self.sheets.len().max(1), self.keys.shift());
        match key {
            Key::Ctrl('l') => self.type_address(true),
            Key::Ctrl('t') if shift => self.perform(Task::Reopen)?,
            Key::Ctrl('t') => self.new_tab(START, true)?,
            Key::Ctrl('w') => self.close_tab(self.current),
            Key::Ctrl('r') => self.reload()?,
            Key::Ctrl('q') => self.closing = true,
            Key::Ctrl('f') => self.open_finder(),
            Key::Ctrl('g') if self.finder.is_some() => self.step_found(!shift),
            Key::Ctrl('d') => self.mark(),
            Key::Ctrl('b') if shift => self.toggle(Switch::MarksBar)?,
            Key::Ctrl('=' | '+') => self.zoom(|s| s.change_zoom(true)),
            Key::Ctrl('-') => self.zoom(|s| s.change_zoom(false)),
            Key::Ctrl('0') => self.zoom(|s| s.zoom = PLAIN_ZOOM),
            Key::Ctrl('9') => self.select(count - 1),
            Key::Ctrl(digit @ '1'..='8') => {
                let index = digit as usize - '1' as usize;
                if index < count {
                    self.select(index);
                }
            }
            Key::Ctrl('v') => self.display.paste()?,
            Key::Ctrl(letter @ ('c' | 'x')) => self.copy(letter == 'x')?,
            Key::Ctrl('a') => self.select_all(),
            Key::Tab if self.keys.ctrl() && shift => self.select((self.current + count - 1) % count),
            Key::Tab if self.keys.ctrl() => self.select((self.current + 1) % count),
            Key::PageUp if self.keys.ctrl() => self.select((self.current + count - 1) % count),
            Key::PageDown if self.keys.ctrl() => self.select((self.current + 1) % count),
            Key::Left if self.keys.alt() => self.travel(false),
            Key::Right if self.keys.alt() => self.travel(true),
            Key::Home if self.keys.alt() => self.perform(Task::Home)?,
            Key::Char('d') if self.keys.alt() => self.type_address(true),
            key if self.is_typing => self.edit_address(key)?,
            key if self.finder.is_some() => self.edit_finder(key),
            Key::Escape if self.stance.is_fullscreen => self.display.set_fullscreen(false),
            key => self.page_key(key),
        }
        Ok(())
    }

    fn edit_finder(&mut self, key: Key) {
        let (held, shift) = (self.held(), self.keys.shift());
        match key {
            Key::Escape => {
                self.finder = None;
                self.turned();
            }
            Key::Enter => self.step_found(!shift),
            Key::Up | Key::Down | Key::PageUp | Key::PageDown => self.page_key(key),
            key => {
                if let Some(finder) = &mut self.finder
                    && finder.field.key(key, held)
                {
                    self.search(true);
                }
            }
        }
    }

    fn suggest(&mut self) {
        let typed = self.field.text().trim().to_string();
        let mut rows = Vec::new();
        if !typed.is_empty() {
            let url = resolve(&typed);
            let is_address = !url.starts_with(SEARCH);
            rows.push(Suggestion {
                icon: if is_address { Icon::Page } else { Icon::Search },
                title: typed.clone(),
                url: if is_address {
                    "Open this address"
                } else {
                    "Search with DuckDuckGo"
                }
                .into(),
            });
            let found = self.shelf.suggest(&typed, MAX_SUGGESTIONS);
            rows.extend(found.into_iter().map(|page| Suggestion {
                icon: if self.shelf.is_marked(&page.url) {
                    Icon::Star
                } else {
                    Icon::Clock
                },
                title: if page.title.trim().is_empty() {
                    shown(&page.url)
                } else {
                    page.title
                },
                url: page.url,
            }));
        }
        self.offers = Offers {
            rows,
            chosen: None,
            typed,
        };
        self.turned();
    }

    fn step_offer(&mut self, is_down: bool) {
        let count = self.offers.rows.len();
        if count == 0 {
            return;
        }
        let next = match (self.offers.chosen, is_down) {
            (None, true) => usize::from(count > 1),
            (None, false) => count - 1,
            (Some(at), true) => (at + 1) % count,
            (Some(at), false) => (at + count - 1) % count,
        };
        self.offers.chosen = Some(next);
        match next {
            0 => self.field.set(&self.offers.typed),
            next => self.field.set(&shown(&self.offers.rows[next].url)),
        }
        self.turned();
    }

    fn accept_address(&mut self, in_new_tab: bool) -> io::Result<()> {
        let url = match self.offers.chosen {
            Some(at @ 1..) if at < self.offers.rows.len() => self.offers.rows[at].url.clone(),
            Some(0) => resolve(&self.offers.typed),
            _ => resolve(self.field.text()),
        };
        if in_new_tab {
            self.type_address(false);
            return self.new_tab(&url, true);
        }
        self.open(&url);
        Ok(())
    }

    fn edit_address(&mut self, key: Key) -> io::Result<()> {
        let held = self.held();
        match key {
            Key::Escape if !self.offers.rows.is_empty() => {
                self.offers = Offers::default();
                self.turned();
            }
            Key::Escape => self.type_address(false),
            Key::Enter => self.accept_address(self.keys.alt())?,
            Key::Down | Key::Tab => self.step_offer(true),
            Key::Up => self.step_offer(false),
            key => {
                let before = self.field.text().len();
                let is_edit = matches!(key, Key::Char(_) | Key::Backspace | Key::Delete);
                if self.field.key(key, held) {
                    self.stale = true;
                    if is_edit || before != self.field.text().len() {
                        self.suggest();
                    }
                }
            }
        }
        Ok(())
    }

    fn page_key(&mut self, key: Key) {
        let modifiers = self.modifiers();
        let Some(sheet) = self.sheet() else {
            return;
        };
        let page = sheet.size.1 as i32 - LINE_STEP;
        let step = match key {
            _ if sheet.tab.editing => None,
            Key::Down => Some(LINE_STEP),
            Key::Up => Some(-LINE_STEP),
            Key::Char(' ') if modifiers.shift => Some(-page),
            Key::PageDown | Key::Char(' ') => Some(page),
            Key::PageUp => Some(-page),
            Key::Home => Some(i32::MIN / 2),
            Key::End => Some(i32::MAX / 2),
            _ => None,
        };
        if let Some(step) = step {
            sheet.scroll_by(step);
            self.stale = true;
        }
        if let (Some(key), Some(tab)) = (page_key(key), self.tab()) {
            tab.send(Command::Key { key, modifiers });
        }
    }

    fn paste(&mut self, text: &str) {
        if let Some(finder) = &mut self.finder {
            finder.field.insert(text);
            self.search(true);
        } else if self.is_typing {
            self.field.insert(text.trim());
            self.suggest();
        } else if let Some(tab) = self.tab() {
            tab.send(Command::Insert(text.into()));
        }
    }

    fn resized(&mut self, (width, height): (u32, u32), stance: Stance) {
        let size = match (width, height) {
            (0, _) | (_, 0) if self.size.0 > 0 => self.size,
            (0, _) | (_, 0) => FIRST_SIZE,
            size => (size.0.max(LEAST_SIZE.0), size.1.max(LEAST_SIZE.1)),
        };
        let has_changed = size != self.size || self.stance != stance;
        (self.size, self.stance) = (size, stance);
        if has_changed {
            self.lay_out();
        }
        self.stale = true;
    }

    fn lay_out(&mut self) {
        let (width, height) = self.display.pixels(self.size);
        let length = width as usize * height as usize;
        if self.pixels.len() != length {
            self.pixels = vec![0; length];
        }
        self.shown = None;
        self.menu = None;
        self.fit();
        self.turned();
    }

    fn press_key(&mut self, code: u16, is_down: bool) -> io::Result<()> {
        if !is_down {
            self.repeated = None;
            return Ok(());
        }
        match self.keys.press(code) {
            Press::Key(key) => {
                self.repeated = self.repeat.map(|(delay, _)| Repeated {
                    key,
                    next: Instant::now() + delay,
                });
                self.key(key)
            }
            Press::Function(number) => self.function(number),
            Press::Modifier | Press::Nothing => Ok(()),
        }
    }

    fn input(&mut self, input: Input) -> io::Result<()> {
        match input {
            Input::Ready => self.display.open(TITLE, LEAST_SIZE)?,
            Input::Resized(width, height, stance) => self.resized((width, height), stance),
            Input::Scaled => {
                if self.size.0 > 0 {
                    self.lay_out();
                }
            }
            Input::Pointer(x, y) => self.moved(x, y),
            Input::Left => {
                self.stale |= self.hovered.take().is_some();
                self.hide_tip();
                self.point(Pointer::Leave, false);
            }
            Input::Button(code, is_down) => self.button(code, is_down)?,
            Input::Wheel(scroll) => self.wheel(scroll),
            Input::Keymap(text) => self.keys = Keyboard::read(&text),
            Input::Modifiers(state) => self.keys.set_state(state),
            Input::Key(code, is_down) => self.press_key(code, is_down)?,
            Input::Focus(_) => self.repeated = None,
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
        let current = self.current;
        for (index, sheet) in self.sheets.iter_mut().enumerate() {
            let films = sheet.tab.show_films();
            if index == current && !films.is_empty() {
                let places = sheet.tab.places_of(&films);
                self.canvas.update_places(&sheet.tab, self.faces, &places);
                self.film_at = Some(Instant::now());
                self.stale = true;
            }
        }
    }

    fn collect(&mut self) -> io::Result<()> {
        self.show_films();
        let mut to_open = Vec::new();
        let mut copied = None;
        let (mut has_new_title, mut wants_menu) = (false, false);
        let (mut pick, mut save) = (None, None);
        let has_dark_pages = self.shelf.settings.has_dark_pages;
        let has_dark_look = self.theme().is_dark;
        for (index, sheet) in self.sheets.iter_mut().enumerate() {
            let (tab, height) = (&mut sheet.tab, sheet.size.1);
            let (reports, closed) = tab.take_reports();
            let (before, title) = (tab.top, tab.title.clone());
            let changes = tab.apply(reports, height);
            changes.log.iter().for_each(|line| eprintln!("page: {line}"));
            if closed {
                eprintln!("the page engine stopped at {}", tab.url);
                tab.fail();
            }
            if changes.committed && is_web(&tab.url) && !tab.has_failed {
                self.shelf.visit(&tab.url, &tab.title);
                self.has_news = true;
            } else if title != tab.title {
                self.shelf.rename(&tab.url, &tab.title);
            }
            let has_moved = tab.top != before;
            if changes.committed {
                let is_dark = has_dark_pages || tab.url == START && has_dark_look;
                sheet.prefer(is_dark);
            }
            to_open.extend(changes.open);
            copied = changes.copied.or(copied);
            if index != self.current {
                self.stale |= changes.chrome;
                continue;
            }
            wants_menu |= changes.menu;
            pick = changes.pick.or(pick);
            save = changes.save.or(save);
            has_new_title |= changes.chrome;
            self.stale |= changes.scene || changes.hint || changes.chrome || closed || has_moved;
        }
        self.rouse();
        let is_outdated = |finder: &Finder| {
            self.sheets
                .get(self.current)
                .is_some_and(|s| s.tab.drawn != finder.drawn)
        };
        if self.finder.as_ref().is_some_and(is_outdated) {
            self.search(false);
        }
        if wants_menu {
            self.open_page_menu();
        }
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
            self.name_window();
        }
        Ok(())
    }

    fn differences(&self, now: &Shown) -> Damage {
        let mut damage = Damage::new();
        let scale = Scale(self.display.scale());
        let whole = Rect::sized(now.pixels.0, now.pixels.1);
        let Some(old) = &self.shown else {
            damage.add(whole);
            return damage;
        };
        let redraws_all = (old.size, old.pixels, old.has_page, old.theme, old.turn)
            != (now.size, now.pixels, now.has_page, now.theme, now.turn);
        if redraws_all {
            damage.add(whole);
            return damage;
        }
        if old.look != now.look {
            damage.add(scale.rect(Rect::sized(now.size.0, now.look.height())));
        }
        if (old.thumb, old.is_held) != (now.thumb, now.is_held) {
            damage.add(scale.rect(self.track()).intersect(&whole));
        }
        if old.link != now.link {
            for link in [&old.link, &now.link].into_iter().flatten() {
                damage.add(
                    scale
                        .rect(chrome::hint_area(self.faces, link, now.size))
                        .intersect(&whole),
                );
            }
        }
        damage
    }

    fn draw_over(&self, brush: &mut Brush, now: &Shown) {
        let (theme, size) = (&now.theme, now.size);
        let track = self.track();
        chrome::draw_scroll(brush, theme, track, now.thumb, now.is_held);
        if let Some(link) = &now.link {
            chrome::draw_hint(brush, theme, link, size);
        }
        now.look.draw(brush, theme);
        if let Some(finder) = &self.finder {
            finder.draw(brush, theme, size.0, now.look.height());
        }
        if self.is_typing && !self.offers.rows.is_empty() {
            now.look
                .draw_suggestions(brush, theme, &self.offers.rows, self.offers.chosen);
        }
        if let Some(menu) = &self.menu {
            menu.draw(brush, theme);
        }
        if let Some(part) = self.hovered.filter(|_| self.has_tip)
            && let Some(text) = chrome::tip(part, now.look.is_loading, now.look.is_marked)
        {
            chrome::draw_tip(brush, theme, text, now.look.area(part), size.0);
        }
        if let Some((text, _)) = &self.notice {
            card::draw_notice(brush, theme, text, size);
        }
        if let Some(card) = &self.card {
            card.draw(brush, theme, size);
        }
        if let Some(dialog) = &self.dialog {
            dialog.picker.draw(brush, theme, size);
        }
    }

    fn draw(&mut self) -> io::Result<()> {
        let pixels = self.display.pixels(self.size);
        if self.size.0 == 0 || self.pixels.len() != pixels.0 as usize * pixels.1 as usize {
            return Ok(());
        }
        let page = self.page_pixels();
        let Some(look) = self.current_look() else {
            return Ok(());
        };
        let room = look.text_area().width as f32;
        self.field.follow(self.faces, TEXT_SIZE, room);
        if let Some(finder) = &mut self.finder {
            let room = finder.text_area(self.size.0, look.height()).width as f32;
            finder.field.follow(self.faces, TEXT_SIZE, room);
        }
        let Some(look) = self.current_look() else {
            return Ok(());
        };
        let tab = &self.sheets[self.current].tab;
        let now = Shown {
            size: self.size,
            pixels,
            has_page: tab.is_shown(),
            thumb: self.thumb(),
            is_held: matches!(self.drag, Drag::Thumb(_)),
            link: tab.link.clone(),
            look,
            theme: self.theme(),
            turn: self.turn,
        };
        let mut damage = self.differences(&now);
        if now.has_page {
            let tab = &mut self.sheets[self.current].tab;
            for rect in self.canvas.update(tab, self.faces, (page.width, page.height)).rects() {
                damage.add(rect.offset(0, page.y));
            }
        }
        let scale = self.display.scale();
        let sheet = &self.sheets[self.current];
        let mut drawn = std::mem::take(&mut self.pixels);
        if let Ok(mut target) = ImageMut::new(&mut drawn, pixels.0, pixels.1, pixels.0 as usize) {
            for rect in damage.rects() {
                target.set_clip(*rect);
                match now.has_page {
                    true => self.canvas.show_part(&mut target, page, rect.offset(0, -page.y)),
                    false => target.fill(page, now.theme.view),
                }
                let mut brush = Brush::new(&mut target, self.faces, scale);
                if let Some(finder) = &self.finder {
                    let (by, top) = (sheet.factor(), now.look.height() as i32);
                    finder.draw_places(&mut brush, |place| {
                        Scale(by).rect(place.offset(0, -sheet.tab.top)).offset(0, top)
                    });
                }
                self.draw_over(&mut brush, &now);
            }
        }
        self.pixels = drawn;
        if let Ok(image) = Image::new(&self.pixels, pixels.0, pixels.1, pixels.0 as usize) {
            self.display.show(&image, &damage, self.size)?;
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
            Event::Look => {
                self.system = self.host.look.map(|look| look());
                self.dress();
                Ok(())
            }
            Event::Gone => Err(io::Error::other("the Wayland server closed the connection")),
        }
    }

    fn repeat_key(&mut self) -> io::Result<()> {
        let now = Instant::now();
        let period = self.repeat.map_or(IDLE, |(_, period)| period);
        let due = self.repeated.as_mut().filter(|h| h.next <= now).map(|h| {
            h.next = now + period;
            h.key
        });
        due.map_or(Ok(()), |key| self.key(key))
    }

    fn hide_tip(&mut self) {
        self.hovered_at = Instant::now() + IDLE;
        if std::mem::take(&mut self.has_tip) {
            self.turned();
        }
    }

    fn tip_wait(&self) -> Option<Duration> {
        let part = self.hovered.filter(|_| !self.has_tip)?;
        chrome::tip(part, false, false)?;
        let is_free = self.menu.is_none() && self.dialog.is_none() && self.drag == Drag::Nothing;
        let due = self.hovered_at.checked_add(TIP_AFTER).filter(|_| is_free)?;
        Some(due.saturating_duration_since(Instant::now()))
    }

    fn keep_time(&mut self) {
        if self.tip_wait().is_some_and(|w| w.is_zero()) {
            self.has_tip = true;
            self.turned();
        }
        if self.notice.as_ref().is_some_and(|(_, at)| at.elapsed() >= NOTICE_TIME) {
            self.notice = None;
            self.turned();
        }
        let is_playing = self.film_at.is_some_and(|at| at.elapsed() < FILM_TIME);
        self.display.keep_awake(is_playing && self.is_seen);
        if self.has_news && self.saved_at.elapsed() >= SAVE_EVERY {
            self.save_history();
        }
    }

    fn save_history(&mut self) {
        self.shelf.save_history();
        self.has_news = false;
        self.saved_at = Instant::now();
    }

    fn wait(&self, is_moving: bool, last: Instant) -> Duration {
        let now = Instant::now();
        let held = self.repeated.as_ref().map(|h| h.next.saturating_duration_since(now));
        let frame = (is_moving || self.stale).then(|| FRAME.saturating_sub(last.elapsed()));
        let frame = frame.filter(|_| self.display.can_show());
        let unseen = self.display.waits_for().filter(|_| self.is_seen);
        let unseen = unseen.map(|w| HIDDEN_AFTER.saturating_sub(w));
        let notice = self
            .notice
            .as_ref()
            .map(|(_, at)| NOTICE_TIME.saturating_sub(at.elapsed()));
        let film = self
            .film_at
            .map(|at| FILM_TIME.saturating_sub(at.elapsed()))
            .filter(|w| !w.is_zero());
        let saving = self
            .has_news
            .then(|| SAVE_EVERY.saturating_sub(self.saved_at.elapsed()));
        [held, frame, unseen, notice, film, saving, self.tip_wait()]
            .into_iter()
            .flatten()
            .min()
            .unwrap_or(IDLE)
    }

    pub fn run(mut self, events: &Receiver<Event>, url: &str) -> io::Result<()> {
        let mut last = Instant::now();
        let mut is_moving = false;
        while !self.closing {
            match events.recv_timeout(self.wait(is_moving, last)) {
                Ok(event) => {
                    self.event(event)?;
                    for event in events.try_iter() {
                        self.event(event)?;
                    }
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => break,
            }
            if self.sheets.is_empty() && self.size.0 > 0 && !self.closing {
                self.new_tab(url, true)?;
            }
            self.repeat_key()?;
            self.collect()?;
            self.keep_time();
            if self.display.waits_for().is_some_and(|w| w >= HIDDEN_AFTER) {
                self.set_seen(false);
            }
            if last.elapsed() >= FRAME && self.display.can_show() {
                let seconds = last.elapsed().as_secs_f32().min(LONGEST_STEP);
                last = Instant::now();
                let (pointer, top) = (self.pointer, self.top());
                is_moving = self.sheet().is_some_and(|sheet| {
                    let at = sheet.page_point(pointer, top);
                    sheet.advance(at, seconds)
                });
                self.stale |= is_moving;
                if self.stale {
                    self.draw()?;
                }
            }
            self.display.flush()?;
        }
        if self.has_news {
            self.save_history();
        }
        Ok(())
    }
}
