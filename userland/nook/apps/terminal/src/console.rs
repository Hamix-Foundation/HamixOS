use alloc::string::String;
use alloc::vec::Vec;

use hxdisplay::{Connection, WindowError};
use hxproto::vfs;
use hxproto::window::{BUTTONS, Event, MOTION, WHEEL};
use hxrt::println;
use nook_ui::app::{AppWindow, Frame, Menu, MenuItem};
use nook_ui::fonts::Text;
use nook_ui::terminal::{MouseAction, MouseButton, MouseEvent, MouseTracking, Terminal, key_bytes};
use nook_ui::{Cursor, Key, NodeId, Spec, Ui, icons};

use crate::painter::{Metrics, Painter, Shown, background_of, inner, metrics};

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
const ARROW_UP: &[u8] = b"\x1b[A";
const ARROW_DOWN: &[u8] = b"\x1b[B";
const ARROW_UP_APPLICATION: &[u8] = b"\x1bOA";
const ARROW_DOWN_APPLICATION: &[u8] = b"\x1bOB";

fn menus() -> Vec<Menu> {
    alloc::vec![
        Menu::new("File")
            .item(MenuItem::action("New Window", NEW_WINDOW).icon(&icons::TERMINAL))
            .separator()
            .item(MenuItem::action("Close", CLOSE).icon(&icons::CLOSE)),
        Menu::new("Edit").item(MenuItem::action("Paste", PASTE).icon(&icons::PASTE)),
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

pub fn grid(window: &mut AppWindow, view: NodeId) -> (Metrics, usize, usize) {
    let ui = window.ui();
    let Some(style) = ui.style(view) else {
        return (Metrics { width: 8, height: 16 }, FALLBACK_GRID.0, FALLBACK_GRID.1);
    };
    let m = metrics(ui.fonts(), style);
    let area = inner(ui.frame(view), style);
    let rows = (area.height / m.height).max(1) as usize;
    let columns = (area.width / m.width).max(1) as usize;
    (m, rows, columns)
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

    fn wheel_arrows(&self, value: i32) -> bool {
        if !self.term.alternate_screen() || self.term.mouse_tracking() != MouseTracking::Off {
            return false;
        }
        let arrow = match (value > 0, self.term.application_cursor()) {
            (true, false) => ARROW_UP,
            (true, true) => ARROW_UP_APPLICATION,
            (false, false) => ARROW_DOWN,
            (false, true) => ARROW_DOWN_APPLICATION,
        };
        for _ in 0..WHEEL_ARROWS * value.unsigned_abs() as usize {
            self.send(arrow);
        }
        true
    }

    pub fn mouse(&mut self, event: &Event) -> bool {
        if !matches!(event.kind, MOTION | BUTTONS | WHEEL) {
            return false;
        }
        let tracking = self.term.mouse_tracking() != MouseTracking::Off && !self.window.modifiers().shift();
        let over = self.cell_at(event.x, event.y);
        self.window
            .set_cursor_override((tracking && over.is_some()).then_some(Cursor::Default));
        let Some(cell) = over else {
            if event.kind == BUTTONS {
                self.buttons = event.value;
            }
            return false;
        };
        if event.kind == WHEEL && !tracking {
            return self.wheel_arrows(event.value as i32);
        }
        if !tracking {
            if event.kind == BUTTONS {
                self.buttons = event.value;
            }
            return false;
        }
        let mut reports = Vec::new();
        match event.kind {
            WHEEL => {
                let button = match (event.value as i32) > 0 {
                    true => MouseButton::WheelUp,
                    false => MouseButton::WheelDown,
                };
                reports.push(self.mouse_event(MouseAction::Press, button, cell));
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
        let Some(rows) = self.shown.changed_rows(&self.term, self.focused) else {
            return Ok(());
        };
        let Self {
            window,
            view,
            term,
            metrics,
            focused,
            ..
        } = self;
        let (view, metrics, focused) = (*view, *metrics, *focused);
        let frame = window.frame_of(view);
        let top = window.ui().style(view).map_or(0, |style| inner(frame, style).y);
        let pixels = top + (rows.start as u32 * metrics.height) as i32..top + (rows.end as u32 * metrics.height) as i32;
        let pixels = pixels.start.max(0) as u32..pixels.end.max(0) as u32;
        window
            .redraw_rows(pixels, |image, ui: &Ui| {
                let Some(style) = ui.style(view) else {
                    return;
                };
                let mut bold_style = style.clone();
                bold_style.bold = true;
                let area = inner(ui.frame(view), style);
                let painter = Painter {
                    regular: Text::of(ui.fonts(), style, ""),
                    bold: Text::of(ui.fonts(), &bold_style, ""),
                    foreground: style.color,
                    background: background_of(style),
                    metrics,
                    origin: (area.x, area.y),
                };
                painter.paint(term, image, focused, rows.clone());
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
        let (metrics, rows, columns) = grid(&mut self.window, self.view);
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
            self.send(text.replace('\n', "\r").as_bytes());
        }
    }
}
