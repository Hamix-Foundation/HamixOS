use alloc::string::String;
use alloc::vec::Vec;

use hxdisplay::{Connection, WindowError};
use hxdraw::{Radii, Rect, Shape};
use hxproto::vfs;
use hxproto::window::{BUTTONS, Event, MOTION, SCROLL, WHEEL};
use hxrt::println;
use nook_ui::app::{AppWindow, Frame, Menu, MenuItem};
use nook_ui::terminal::{Grain, MouseAction, MouseButton, MouseEvent, MouseTracking, Position, Terminal, key_bytes};
use nook_ui::{Cursor, Key, NodeId, Roller, ScrollStep, Spec, Ui, icons};

use crate::looks::{DEFAULT_FONT, FontShelf, Looks};
use crate::painter::{Metrics, Painter, Shown, inner, metrics};

const WIDTH: u32 = 740;
const HEIGHT: u32 = 470;
const SHADOW_MARGIN: u32 = 24;
pub const TITLE: &str = "Terminal";
const ESC: u8 = 0x1b;
const FALLBACK_GRID: (usize, usize) = (24, 80);

pub const NEW_WINDOW: u32 = 1;
pub const CLOSE: u32 = 2;
pub const PASTE: u32 = 3;
pub const ABOUT: u32 = 4;
pub const COPY: u32 = 5;
pub const SELECT_ALL: u32 = 6;
pub const SETTINGS: u32 = 7;
const BAR_WIDTH: u32 = 6;
const BAR_REACH: i32 = 14;
const LEAST_BAR: u32 = 24;
const BAR_ALPHA: u32 = 110;
const QUICK_NS: u64 = 400_000_000;
const BRACKET_OPEN: &str = "\x1b[200~";
const BRACKET_CLOSE: &str = "\x1b[201~";
const ABOUT_DIALOG: u32 = 1;

pub struct Console<'c> {
    pub window: AppWindow<'c>,
    pub view: NodeId,
    pub name: NodeId,
    pub term: Terminal,
    pub metrics: Metrics,
    pub master: vfs::Client,
    pub focused: bool,
    pub answered: bool,
    pub title: Option<String>,
    pub shown: Shown,
    pub buttons: u32,
    pub roller: Option<Roller>,
    pub stretch: i32,
    pub rest: i32,
    pub looks: Looks,
    pub shelf: Option<FontShelf>,
    pub hold: Hold,
    pub bar_shown: (bool, usize, usize),
    pub clicks: Clicks,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum Hold {
    #[default]
    Nothing,
    Text,
    Bar,
}

#[derive(Default)]
pub struct Clicks {
    at: Position,
    since: u64,
    count: u8,
}

impl Clicks {
    fn count(&mut self, at: Position, now: u64) -> Grain {
        let is_again = self.at == at && now.saturating_sub(self.since) < QUICK_NS;
        self.count = if is_again { self.count % 3 + 1 } else { 1 };
        (self.at, self.since) = (at, now);
        match self.count {
            1 => Grain::Character,
            2 => Grain::Word,
            _ => Grain::Line,
        }
    }
}

const LEFT: u32 = 1;
const RIGHT: u32 = 2;
const MIDDLE: u32 = 4;
const BUTTON_BITS: [(u32, MouseButton); 3] = [
    (LEFT, MouseButton::Left),
    (MIDDLE, MouseButton::Middle),
    (RIGHT, MouseButton::Right),
];
const WHEEL_ARROWS: usize = 3;
const FRAME_NS: u64 = 16_000_000;
const TOUCH_UNIT: i32 = 16;
const ARROW_UP: &[u8] = b"\x1b[A";
const ARROW_DOWN: &[u8] = b"\x1b[B";
const ARROW_UP_APPLICATION: &[u8] = b"\x1bOA";
const ARROW_DOWN_APPLICATION: &[u8] = b"\x1bOB";

fn menus() -> Vec<Menu> {
    alloc::vec![
        Menu::new("File")
            .item(MenuItem::action("New Window", NEW_WINDOW).icon(&icons::COMMAND_LINE))
            .separator()
            .item(MenuItem::action("Close", CLOSE).icon(&icons::CLOSE)),
        Menu::new("Edit")
            .item(MenuItem::action("Copy", COPY).icon(&icons::COPY).hint("Ctrl+Shift+C"))
            .item(
                MenuItem::action("Paste", PASTE)
                    .icon(&icons::PASTE)
                    .hint("Ctrl+Shift+V")
            )
            .item(MenuItem::action("Select All", SELECT_ALL))
            .separator()
            .item(MenuItem::action("Settings", SETTINGS).icon(&icons::SETTINGS)),
        Menu::new("Help").item(MenuItem::action("About Terminal", ABOUT).icon(&icons::ABOUT)),
    ]
}

pub fn open_window(connection: &Connection) -> Result<(AppWindow<'_>, NodeId, NodeId), WindowError> {
    let frame = Frame {
        class: "terminal",
        title: Some(TITLE),
        width: WIDTH,
        height: HEIGHT,
        margin: SHADOW_MARGIN,
        resizable: true,
    };
    let mut window = AppWindow::open(connection, frame)?;
    window.set_raw_input(true);
    window.set_brand(TITLE, &icons::TERMINAL);
    window.set_menu(menus());
    let header = window.header();
    let name = window
        .ui()
        .add(header, Spec::label("").class("document").grow(1).shrink());
    window.ui().set_hidden(name, true);
    let content = window.content();
    let view = window.ui().add(content, Spec::new("terminal").grow(1));
    window.redraw()?;
    Ok((window, view, name))
}

pub fn grid(window: &mut AppWindow, view: NodeId, looks: &Looks) -> (Metrics, usize, usize) {
    let ui = window.ui();
    let Some(style) = ui.style(view).map(|style| looks.dress(style)) else {
        return (Metrics { width: 8, height: 16 }, FALLBACK_GRID.0, FALLBACK_GRID.1);
    };
    let m = metrics(ui.fonts(), &style);
    let area = inner(ui.frame(view), &style);
    let rows = (area.height / m.height).max(1) as usize;
    let columns = (area.width / m.width).max(1) as usize;
    (m, rows, columns)
}

pub fn wear(window: &mut AppWindow, view: NodeId, looks: &Looks, shelf: &mut Option<FontShelf>) {
    let ui = window.ui();
    ui.set_ground(view, looks.background);
    if looks.font != DEFAULT_FONT || shelf.is_some() {
        ui.set_mono(shelf.get_or_insert_with(FontShelf::fill).face(&looks.font));
    }
}

impl Console<'_> {
    fn cell_at(&mut self, x: i32, y: i32) -> Option<(usize, usize)> {
        let ui = self.window.ui();
        let area = inner(ui.frame(self.view), ui.style(self.view)?);
        let (dx, dy) = (x - area.x, y - area.y);
        if dx < 0 || dy < 0 || dx >= area.width as i32 || dy >= area.height as i32 {
            return None;
        }
        let row = (dy as u32 / self.metrics.height) as usize;
        let column = (dx as u32 / self.metrics.width) as usize;
        Some((row, column))
    }

    fn mouse_event(&self, action: MouseAction, button: MouseButton, (row, column): (usize, usize)) -> MouseEvent {
        let keys = self.window.modifiers();
        MouseEvent {
            action,
            button,
            row,
            column,
            shift: keys.shift(),
            control: keys.ctrl(),
        }
    }

    fn held_button(&self) -> MouseButton {
        BUTTON_BITS
            .iter()
            .find(|(bit, _)| self.buttons & bit != 0)
            .map_or(MouseButton::None, |&(_, b)| b)
    }

    fn history_range(&self) -> u32 {
        self.term.history() as u32 * self.metrics.height
    }

    fn page_height(&self) -> u32 {
        self.term.size().0 as u32 * self.metrics.height
    }

    pub fn feel(&mut self, step: ScrollStep) {
        let (now, is_lively) = (hxrt::time::monotonic_ns(), self.window.is_lively());
        let (range, page) = (self.history_range(), self.page_height());
        if range == 0 {
            return;
        }
        let place = range - self.term.view() as u32 * self.metrics.height;
        let roller = self.roller.get_or_insert_with(|| Roller::new(place, range, page));
        match step {
            ScrollStep::Touched => roller.touch(now),
            ScrollStep::Moved(moved) => roller.drag(moved, now),
            ScrollStep::Released { coasts } => roller.let_go(coasts && is_lively, now),
        }
        if !is_lively && roller.stretch() != 0 {
            roller.settle();
        }
    }

    pub fn roll(&mut self) -> bool {
        let (range, page) = (self.history_range(), self.page_height());
        let Some(roller) = self.roller.as_mut() else {
            return false;
        };
        if !roller.is_moving() {
            if !roller.is_held() {
                self.roller = None;
            }
            return false;
        }
        roller.fit(range, page);
        roller.advance(hxrt::time::monotonic_ns());
        let (left, stretch) = (range - roller.place().min(range), roller.stretch());
        let view = left.div_ceil(self.metrics.height) as i32;
        self.term.scroll_view(view - self.term.view() as i32);
        if self.stretch != stretch {
            self.stretch = stretch;
            self.shown = Shown::default();
        }
        self.window.wake_after(FRAME_NS);
        true
    }

    fn lines_of(&mut self, event: &Event) -> i32 {
        if event.kind == WHEEL {
            return event.value as i32;
        }
        let ScrollStep::Moved(moved) = ScrollStep::of(event) else {
            self.rest = 0;
            return 0;
        };
        let line = self.metrics.height as i32 * TOUCH_UNIT;
        self.rest -= moved;
        let lines = self.rest / line;
        self.rest -= lines * line;
        lines
    }

    fn wheel_arrows(&mut self, event: &Event) -> bool {
        if !self.term.alternate_screen() || self.term.mouse_tracking() != MouseTracking::Off {
            return false;
        }
        let value = self.lines_of(event);
        let count = if event.kind == WHEEL { WHEEL_ARROWS } else { 1 };
        let arrow = match (value > 0, self.term.application_cursor()) {
            (true, false) => ARROW_UP,
            (true, true) => ARROW_UP_APPLICATION,
            (false, false) => ARROW_DOWN,
            (false, true) => ARROW_DOWN_APPLICATION,
        };
        for _ in 0..count * value.unsigned_abs() as usize {
            self.send(arrow);
        }
        true
    }

    fn nearest_cell(&mut self, x: i32, y: i32) -> Option<Position> {
        let ui = self.window.ui();
        let area = inner(ui.frame(self.view), ui.style(self.view)?);
        let (rows, columns) = self.term.size();
        let (width, height) = (self.metrics.width as i32, self.metrics.height as i32);
        Some(Position {
            row: ((y - area.y).max(0) / height).min(rows as i32 - 1) as usize,
            column: ((x - area.x).max(0) / width).min(columns as i32) as usize,
        })
    }

    fn boundary(&mut self, x: i32, y: i32) -> Option<Position> {
        self.nearest_cell(x + self.metrics.width as i32 / 2, y)
    }

    fn follow_bar(&mut self, y: i32) {
        let frame = self.window.frame_of(self.view);
        let history = self.term.history() as i64;
        let along = i64::from(y - frame.y).clamp(0, i64::from(frame.height));
        let wanted = history - history * along / i64::from(frame.height.max(1));
        self.term.scroll_view(wanted as i32 - self.term.view() as i32);
    }

    fn bar(&self) -> Option<Rect> {
        let (history, view) = (self.term.history() as u64, self.term.view() as u64);
        if self.hold != Hold::Bar && view == 0 || history == 0 {
            return None;
        }
        let frame = self.window.frame_of(self.view);
        let rows = self.term.size().0 as u64;
        let length = (u64::from(frame.height) * rows / (history + rows)) as u32;
        let length = length.max(LEAST_BAR).min(frame.height);
        let above = u64::from(frame.height - length) * (history - view) / history;
        let x = frame.x + frame.width as i32 - BAR_WIDTH as i32 - 1;
        Some(Rect::new(x, frame.y + above as i32, BAR_WIDTH, length))
    }

    fn select(&mut self, event: &Event) {
        let was = self.buttons;
        let is_down = |buttons: u32, button: u32| buttons & button != 0;
        if event.kind == MOTION {
            match self.hold {
                Hold::Nothing => {}
                Hold::Bar => self.follow_bar(event.y),
                Hold::Text => {
                    let frame = self.window.frame_of(self.view);
                    if event.y < frame.y {
                        self.term.scroll_view(1);
                    } else if i64::from(event.y) >= frame.bottom() {
                        self.term.scroll_view(-1);
                    }
                    let at = match self.clicks.count {
                        1 => self.boundary(event.x, event.y),
                        _ => self.nearest_cell(event.x, event.y),
                    };
                    if let Some(at) = at {
                        self.term.extend_selection(at);
                    }
                }
            }
            return;
        }
        if !is_down(event.value, LEFT) {
            self.hold = Hold::Nothing;
        }
        if is_down(was, LEFT) || !is_down(event.value, LEFT) || self.cell_at(event.x, event.y).is_none() {
            return;
        }
        let frame = self.window.frame_of(self.view);
        if self.term.history() > 0 && i64::from(event.x + BAR_REACH) >= frame.right() {
            self.hold = Hold::Bar;
            self.follow_bar(event.y);
            return;
        }
        let Some(cell) = self.nearest_cell(event.x, event.y) else {
            return;
        };
        self.hold = Hold::Text;
        if self.window.modifiers().shift() && self.term.selected_text().is_some() {
            if let Some(at) = self.boundary(event.x, event.y) {
                self.term.extend_selection(at);
            }
            return;
        }
        let grain = self.clicks.count(cell, hxrt::time::monotonic_ns());
        let at = match grain {
            Grain::Character => self.boundary(event.x, event.y).unwrap_or(cell),
            _ => cell,
        };
        self.term.begin_selection(at, grain);
    }

    pub fn copy(&mut self) {
        let Some(text) = self.term.selected_text() else {
            return;
        };
        match self.window.connection().set_clipboard(text.as_bytes()) {
            Ok(()) => println!("nook-terminal: copied {} bytes", text.len()),
            Err(e) => println!("nook-terminal: cannot copy: {e:?}"),
        }
    }

    pub fn offer(&mut self, x: i32, y: i32) {
        let can_copy = self.term.selected_text().is_some();
        let items = [
            MenuItem::action("Copy", COPY).icon(&icons::COPY).enabled(can_copy),
            MenuItem::action("Paste", PASTE).icon(&icons::PASTE),
            MenuItem::action("Select All", SELECT_ALL),
            MenuItem::Separator,
            MenuItem::action("New Window", NEW_WINDOW).icon(&icons::COMMAND_LINE),
            MenuItem::action("Settings", SETTINGS).icon(&icons::SETTINGS),
        ];
        if let Err(e) = self.window.context_menu(x, y, &items) {
            println!("nook-terminal: cannot show the menu: {e:?}");
        }
    }

    pub fn change_looks(&mut self, looks: Looks) -> Result<(), WindowError> {
        self.looks = looks;
        wear(&mut self.window, self.view, &self.looks, &mut self.shelf);
        self.resize()
    }

    pub fn mouse(&mut self, event: &Event) -> bool {
        if !self.window.is_main(event) {
            return false;
        }
        if !matches!(event.kind, MOTION | BUTTONS | WHEEL | SCROLL) {
            return false;
        }
        let tracking = self.term.mouse_tracking() != MouseTracking::Off && !self.window.modifiers().shift();
        let over = self.cell_at(event.x, event.y);
        let cursor = if tracking { Cursor::Default } else { Cursor::Text };
        self.window.set_cursor_override(over.map(|_| cursor));
        if !tracking && matches!(event.kind, MOTION | BUTTONS) {
            self.select(event);
            let is_middle = event.kind == BUTTONS && event.value & !self.buttons & MIDDLE != 0;
            if is_middle && over.is_some() {
                self.paste();
            }
        }
        let Some(cell) = over else {
            if event.kind == BUTTONS {
                self.buttons = event.value;
            }
            return false;
        };
        if matches!(event.kind, WHEEL | SCROLL) && !tracking {
            return self.wheel_arrows(event);
        }
        if !tracking {
            if event.kind == BUTTONS {
                self.buttons = event.value;
            }
            return false;
        }
        let mut reports = Vec::new();
        match event.kind {
            WHEEL | SCROLL => {
                let lines = self.lines_of(event);
                let button = match lines > 0 {
                    true => MouseButton::WheelUp,
                    false => MouseButton::WheelDown,
                };
                let report = self.mouse_event(MouseAction::Press, button, cell);
                let count = if event.kind == WHEEL { 1 } else { lines.unsigned_abs() };
                reports.extend((0..count).map(|_| report));
            }
            BUTTONS => {
                let (before, now) = (self.buttons, event.value);
                self.buttons = now;
                for &(bit, button) in &BUTTON_BITS {
                    match (before & bit != 0, now & bit != 0) {
                        (false, true) => reports.push(self.mouse_event(MouseAction::Press, button, cell)),
                        (true, false) => reports.push(self.mouse_event(MouseAction::Release, button, cell)),
                        _ => {}
                    }
                }
            }
            _ => reports.push(self.mouse_event(MouseAction::Move, self.held_button(), cell)),
        }
        for report in reports {
            if let Some(bytes) = self.term.encode_mouse(report) {
                self.send(&bytes);
            }
        }
        true
    }

    pub fn redraw(&mut self) -> Result<(), WindowError> {
        if self.window.ui().is_dirty() {
            self.shown = Shown::default();
        }
        let place = (self.hold == Hold::Bar, self.term.view(), self.term.history());
        if self.bar_shown != place && (self.bar().is_some() || self.bar_shown.1 > 0 || self.bar_shown.0) {
            self.shown = Shown::default();
        }
        self.bar_shown = place;
        let Some(rows) = self.shown.changed_rows(&self.term, self.focused) else {
            return Ok(());
        };
        let bar = self.bar();
        let Self {
            window,
            view,
            term,
            metrics,
            focused,
            stretch,
            looks,
            ..
        } = self;
        let (view, metrics, focused, stretch) = (*view, *metrics, *focused, *stretch);
        let frame = window.frame_of(view);
        let top = window.ui().style(view).map_or(0, |style| inner(frame, style).y);
        let pixels = top + (rows.start as u32 * metrics.height) as i32..top + (rows.end as u32 * metrics.height) as i32;
        let pixels = pixels.start.max(0) as u32..pixels.end.max(0) as u32;
        window
            .redraw_rows(pixels, |image, ui: &Ui| {
                let Some(style) = ui.style(view).map(|style| looks.dress(style)) else {
                    return;
                };
                let area = inner(ui.frame(view), &style);
                let painter = Painter::new(ui.fonts(), &style, metrics, (area.x, area.y - stretch));
                let clip = image.set_clip(ui.frame(view).intersect(&image.clip()));
                painter.paint(term, image, focused, rows.clone());
                if let Some(bar) = bar {
                    let shape = Shape::new(bar, Radii::all(BAR_WIDTH / 2));
                    image.fill_shape(shape, None, |_, _| style.color.fade(BAR_ALPHA));
                }
                image.set_clip(clip);
            })
            .map(drop)
    }

    pub fn send(&self, bytes: &[u8]) {
        if !bytes.is_empty() {
            let _ = self.master.write_all(bytes);
        }
    }

    pub fn key(&mut self, key: Key) {
        let modifiers = self.window.modifiers();
        match key {
            Key::Ctrl('c' | 'C') if modifiers.shift() => self.copy(),
            Key::Ctrl('v' | 'V') if modifiers.shift() => self.paste(),
            Key::PageUp if modifiers.shift() => self.term.scroll_view(self.term.size().0 as i32 / 2),
            Key::PageDown if modifiers.shift() => self.term.scroll_view(-(self.term.size().0 as i32) / 2),
            _ => {
                let mut bytes = Vec::new();
                if modifiers.alt() && matches!(key, Key::Char(_)) {
                    bytes.push(ESC);
                }
                key_bytes(key, self.term.application_cursor(), &mut bytes);
                self.term.scroll_view(-(self.term.view() as i32));
                self.send(&bytes);
                if key == Key::Enter && self.window.connection().invite_anyone().is_err() {
                    println!("nook-terminal: a started program opens in the background");
                }
            }
        }
    }

    pub fn feed(&mut self, bytes: &[u8]) {
        if !self.answered {
            self.answered = true;
            println!("nook-terminal: the program answered");
        }
        self.term.feed(bytes);
        let replies = self.term.take_replies();
        self.send(&replies);
        let title = self.term.title().map(String::from);
        if title != self.title {
            self.window.set_title(title.as_deref().unwrap_or(TITLE));
            let ui = self.window.ui();
            ui.set_text(self.name, title.as_deref().unwrap_or_default());
            ui.set_hidden(self.name, title.is_none());
            self.title = title;
        }
    }
}

impl Console<'_> {
    pub fn resize(&mut self) -> Result<(), WindowError> {
        self.window.redraw()?;
        let (metrics, rows, columns) = grid(&mut self.window, self.view, &self.looks);
        self.metrics = metrics;
        if (rows, columns) != self.term.size() {
            self.term.resize(rows, columns);
            if let Err(e) = self.master.terminal_resize(rows as u16, columns as u16) {
                println!("nook-terminal: cannot resize the pseudo-terminal: {e:?}");
            }
            println!("nook-terminal: resized to {columns}x{rows}");
        }
        self.shown = Shown::default();
        Ok(())
    }

    pub fn about(&mut self) {
        let text = "A terminal for HamixOS, built with nook-ui.";
        if let Err(e) = self.window.message(ABOUT_DIALOG, "About Terminal", text, &["Close"]) {
            println!("nook-terminal: cannot show the about box: {e:?}");
        }
    }

    pub fn paste(&mut self) {
        if let Some(text) = self.window.paste_text() {
            let text = text.replace("\r\n", "\r").replace('\n', "\r");
            let text = match self.term.bracketed_paste() {
                true => alloc::format!("{BRACKET_OPEN}{}{BRACKET_CLOSE}", text.replace('\x1b', "")),
                false => text,
            };
            self.term.scroll_view(-(self.term.view() as i32));
            self.send(text.as_bytes());
        }
    }
}
