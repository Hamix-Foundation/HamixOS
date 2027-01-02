use alloc::boxed::Box;
use alloc::string::String;
use alloc::vec::Vec;
use core::ops::Range;

use hxdisplay::{Connection, Window, WindowError};
use hxdraw::{Color, Damage, ImageMut, Rect};
use hxkeymap::{Key, Keymap, LayoutNumber};
use hxproto::window::{
    BUTTONS, CLOSE_ASKED, CURSOR_DEFAULT, CURSOR_HIDDEN, CURSOR_MOVE, CURSOR_RESIZE_NESW, CURSOR_TEXT, DRAG_AWAY,
    DRAG_DONE, DRAG_LEAVE, DRAG_OVER, DROP, ENTER, Event, FOCUS_IN, FOCUS_OUT, KEY, LAYER_NORMAL, LAYER_OVERLAY, LEAVE,
    MOTION, SCREEN, SCROLL, WHEEL,
};

use super::effects::{is_lively, snaps_windows};
use super::filedialog::{FileChoice, FileDialog, FileMode};
use super::files::load_fonts;
use super::menu::{Anchor, Choice, Menu, MenuItem, PopupMenu};
use super::themes::{Look, current_look, load_theme};
use super::timer::Timer;
use crate::cursor::Cursor;
use crate::edit::Modifiers;
use crate::icons::{self, Icon};
use crate::parcel;
use crate::snap::{Zone, attracted, brought_inside};
use crate::ui::{NodeId, ROOT, Response, ScrollStep, Spec, Ui, Wheel};

const CHOICE_COMMANDS: u32 = 0xffff_0000;
const LEFT_BUTTON: u32 = 1;
const RIGHT_BUTTON: u32 = 2;
const DOUBLE_CLICK_NS: u64 = 500_000_000;
const TOOLTIP_DELAY_NS: u64 = 600_000_000;
const TOOLTIP_OFFSET: i32 = 18;
const TOOLTIP_WIDTH: u32 = 320;
const GHOST_OFFSET: i32 = 14;
const GHOST_WIDTH: u32 = 240;
const FRAME_NS: u64 = 16_000_000;
const PULL_FREE: i32 = 8;
const LEAST_PAUSE_NS: u64 = 2_000_000;
const WHEEL_STEP: i32 = 40;
const PRESSED: u32 = 1;
const LETTER_F_KEY: u16 = 33;
const FULL_SCREEN_KEY: u16 = 87;
const MINIMIZE: u32 = u32::MAX;
const MAXIMIZE: u32 = u32::MAX - 1;
const FULL_SCREEN: u32 = u32::MAX - 2;
const CLOSE: u32 = u32::MAX - 3;
const RESIZE_BAND: i32 = 6;
const MENU_INDEX: usize = 2;
const MIN_WIDTH: u32 = 160;
const MIN_HEIGHT: u32 = 100;
const DIALOG_WIDTH: u32 = 400;
const DIALOG_HEIGHT: u32 = 180;
const DIALOG_BRAND: u32 = 60;
const DIALOG_MARGIN: u32 = 24;
const COLOR_DIALOG_WIDTH: u32 = 380;
const COLOR_DIALOG_HEIGHT: u32 = 440;

const _: () = assert!(Cursor::Default.code() == CURSOR_DEFAULT && Cursor::Text.code() == CURSOR_TEXT);
const _: () = assert!(Cursor::Move.code() == CURSOR_MOVE && Cursor::ResizeNesw.code() == CURSOR_RESIZE_NESW);
const _: () = assert!(Cursor::Hidden.code() == CURSOR_HIDDEN);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Published {
    Committed,
    Unchanged,
}

fn publish_rows(window: &mut Window, pixels: &[u32], width: u32, rows: Range<u32>) -> Result<Published, WindowError> {
    let changed = {
        let mut front = window.pixels()?;
        publish(pixels, &mut front, width, rows)
    };
    match changed {
        Some(area) => window.commit(area).map(|()| Published::Committed),
        None => Ok(Published::Unchanged),
    }
}

fn publish(back: &[u32], front: &mut ImageMut, width: u32, rows: Range<u32>) -> Option<Rect> {
    let mut changed: Option<Rect> = None;
    let first_row = rows.start as usize;
    let lines = back.chunks_exact(width as usize).enumerate().skip(first_row);
    for (y, row) in lines.take(rows.end.saturating_sub(rows.start) as usize) {
        let target = front.row_mut(y as u32);
        let Some(first) = row.iter().zip(target.iter()).position(|(b, f)| b != f) else {
            continue;
        };
        let last = row
            .iter()
            .zip(target.iter())
            .rposition(|(b, f)| b != f)
            .unwrap_or(first);
        target[first..=last].copy_from_slice(&row[first..=last]);
        let line = Rect::new(first as i32, y as i32, (last - first + 1) as u32, 1);
        changed = Some(changed.map_or(line, |c| c.union(&line)));
    }
    changed
}

fn rows_of(area: &Rect) -> Range<u32> {
    let first = area.y.max(0) as u32;
    first..first + area.height
}

fn now() -> u64 {
    hxrt::time::monotonic_ns()
}

pub struct Frame<'a> {
    pub class: &'static str,
    pub title: Option<&'a str>,
    pub width: u32,
    pub height: u32,
    pub margin: u32,
    pub resizable: bool,
}

struct Placement {
    area: Rect,
    margin: u32,
    look: Look,
    resizable: bool,
}

struct Titlebar {
    bar: NodeId,
    icon: NodeId,
    header: NodeId,
    branded: bool,
    title: NodeId,
    minimize: Option<NodeId>,
    maximize: Option<NodeId>,
    close: NodeId,
}

struct MainMenu {
    button: NodeId,
    menus: Vec<Menu>,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
struct Edges(u8);

impl Edges {
    const LEFT: u8 = 1;
    const RIGHT: u8 = 2;
    const TOP: u8 = 4;
    const BOTTOM: u8 = 8;

    const fn has(self, edge: u8) -> bool {
        self.0 & edge != 0
    }

    const fn cursor(self) -> Option<Cursor> {
        let (horizontal, vertical) = (self.0 & (Self::LEFT | Self::RIGHT), self.0 & (Self::TOP | Self::BOTTOM));
        match (horizontal, vertical) {
            (0, 0) => None,
            (_, 0) => Some(Cursor::ResizeEw),
            (0, _) => Some(Cursor::ResizeNs),
            (Self::LEFT, Self::TOP) | (Self::RIGHT, Self::BOTTOM) => Some(Cursor::ResizeNwse),
            _ => Some(Cursor::ResizeNesw),
        }
    }
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub struct Sides {
    pub left: bool,
    pub right: bool,
    pub top: bool,
    pub bottom: bool,
}

impl Sides {
    fn edges(self) -> Edges {
        [
            (self.left, Edges::LEFT),
            (self.right, Edges::RIGHT),
            (self.top, Edges::TOP),
            (self.bottom, Edges::BOTTOM),
        ]
        .into_iter()
        .filter(|&(on, _)| on)
        .fold(Edges::default(), |edges, (_, edge)| Edges(edges.0 | edge))
    }
}

struct Resize {
    edges: Edges,
    origin: (i32, i32),
    start: Rect,
}

#[derive(Default)]
struct Tooltip<'c> {
    window: Option<Box<AppWindow<'c>>>,
    owner: Option<NodeId>,
    since: u64,
    at: (i32, i32),
    shown: bool,
}

struct Dialog<'c> {
    id: u32,
    window: AppWindow<'c>,
    buttons: Vec<NodeId>,
    entry: Option<NodeId>,
    picker: Option<NodeId>,
}

pub struct Prompt<'a> {
    pub title: &'a str,
    pub text: &'a str,
    pub placeholder: &'a str,
    pub accept: &'a str,
    pub masked: bool,
}

pub const ACCEPTED: usize = 1;

pub struct AppWindow<'c> {
    connection: &'c Connection,
    window: Window<'c>,
    ui: Ui,
    titlebar: Option<Titlebar>,
    main_menu: Option<MainMenu>,
    content: NodeId,
    area: Rect,
    at: (i32, i32),
    buttons: u32,
    grab: Option<(i32, i32)>,
    resize: Option<Resize>,
    resizable: bool,
    restore: Option<Rect>,
    loose: Option<Rect>,
    zone: Option<Zone>,
    snaps: bool,
    before_fullscreen: Option<Rect>,
    keys: Keymap,
    look: Look,
    back: Vec<u32>,
    base: Vec<u32>,
    underlay: Option<Vec<u32>>,
    frame_began: u64,
    animated: bool,
    app: Option<String>,
    layer: u8,
    visible: bool,
    focused: bool,
    listed: Option<String>,
    raw_input: bool,
    popup: Option<Box<PopupMenu<'c>>>,
    popup_source: Option<NodeId>,
    choosing: Option<NodeId>,
    closed_menu: Option<NodeId>,
    tooltip: Tooltip<'c>,
    dialog: Option<Box<Dialog<'c>>>,
    file_dialog: Option<(u32, Box<FileDialog<'c>>)>,
    chosen_file: Option<String>,
    typed: Option<String>,
    chosen_color: Option<Color>,
    timer: Option<Timer>,
    cursor: Cursor,
    cursor_override: Option<Cursor>,
    last_click: Option<(NodeId, u64)>,
    ghost: Option<Box<AppWindow<'c>>>,
}

impl<'c> AppWindow<'c> {
    pub fn open(connection: &'c Connection, frame: Frame) -> Result<Self, WindowError> {
        hxproto::proc::grow_from_parent();
        let fonts = load_fonts().ok_or(WindowError::NoMemory)?;
        let look = current_look();
        let mut ui = Ui::new(load_theme(&look), fonts, Spec::new("window").class(frame.class));
        let titlebar = frame.title.map(|text| {
            let bar = ui.add(ROOT, Spec::new("titlebar").row());
            let icon = ui.add(bar, Spec::image(&icons::APPLICATION).class("app-icon"));
            ui.set_hidden(icon, true);
            let title = ui.add(bar, Spec::label(text).class("title-text").shrink());
            let header = ui.add(bar, Spec::new("box").row().class("header").grow(1).shrink());
            let minimize = Some(ui.add(bar, Spec::button("").class("minimize").icon(&icons::MINIMIZE)));
            let maximize = frame
                .resizable
                .then(|| ui.add(bar, Spec::button("").class("maximize").icon(&icons::MAXIMIZE)));
            let close = ui.add(bar, Spec::button("").class("close").icon(&icons::CLOSE));
            Titlebar {
                bar,
                icon,
                header,
                branded: false,
                title,
                minimize,
                maximize,
                close,
            }
        });
        let content = ui.add(ROOT, Spec::new("box").class("content").grow(1));
        let work = connection.work_area()?;
        let margin = frame.margin;
        let width = frame.width.min(work.width.saturating_sub(2 * margin)).max(1);
        let height = frame.height.min(work.height.saturating_sub(2 * margin)).max(1);
        let (outer_w, outer_h) = (width + 2 * margin, height + 2 * margin);
        let x = work.x + (work.width as i32 - outer_w as i32) / 2;
        let y = work.y + (work.height as i32 - outer_h as i32) / 2;
        let placed = Placement {
            area: Rect::new(x, y, outer_w, outer_h),
            margin,
            look,
            resizable: frame.resizable,
        };
        let mut window = Self::create(connection, ui, titlebar, content, placed)?;
        if let Some(text) = frame.title {
            window.list_as(text);
        }
        Ok(window)
    }

    fn list_as(&mut self, text: &str) {
        self.listed = Some(String::from(text));
        if let Err(e) = self.window.set_title(text) {
            hxrt::println!("nook-ui: cannot name the window: {e:?}");
        }
    }

    pub const fn set_resizable(&mut self, resizable: bool) {
        self.resizable = resizable;
    }

    pub fn set_brand(&mut self, name: &str, icon: &Icon) {
        if let Some(t) = &mut self.titlebar {
            t.branded = true;
            self.ui.set_text(t.title, name);
            self.ui.set_icon(t.icon, icon);
            self.ui.set_hidden(t.icon, false);
        }
        self.identify(&icon.name);
    }

    pub fn identify(&mut self, app: &str) {
        self.app = Some(String::from(app));
        if let Err(e) = self.window.identify(app) {
            hxrt::println!("nook-ui: cannot identify the window: {e:?}");
        }
    }

    pub fn header(&self) -> NodeId {
        self.titlebar.as_ref().map_or(self.content, |t| t.header)
    }

    pub fn set_animated(&mut self, animated: bool) {
        self.animated = animated;
        self.ui.set_animated(animated && is_lively());
    }

    pub const fn is_lively(&self) -> bool {
        self.ui.is_lively()
    }

    pub(super) fn make_transient(&mut self) {
        self.listed = None;
        let _ = self.window.set_title("");
        if let Some(minimize) = self.titlebar.as_mut().and_then(|t| t.minimize.take()) {
            self.ui.set_hidden(minimize, true);
        }
    }

    pub fn minimize(&mut self) {
        self.hide_tooltip();
        if self.listed.is_some()
            && let Err(e) = self.window.minimize()
        {
            hxrt::println!("nook-ui: cannot minimize: {e:?}");
        }
    }

    pub fn fixed(connection: &'c Connection, root: Spec, area: Rect, margin: u32) -> Result<Self, WindowError> {
        hxproto::proc::grow_from_parent();
        let fonts = load_fonts().ok_or(WindowError::NoMemory)?;
        let look = current_look();
        let ui = Ui::new(load_theme(&look), fonts, root);
        let placed = Placement {
            area,
            margin,
            look,
            resizable: false,
        };
        Self::create(connection, ui, None, ROOT, placed)
    }

    fn create(
        connection: &'c Connection,
        ui: Ui,
        titlebar: Option<Titlebar>,
        content: NodeId,
        placed: Placement,
    ) -> Result<Self, WindowError> {
        let Placement {
            area,
            margin,
            look,
            resizable,
        } = placed;
        let window = connection.create(area.width, area.height)?;
        window.place(area.x, area.y)?;
        let inner = (
            area.width.saturating_sub(2 * margin),
            area.height.saturating_sub(2 * margin),
        );
        Ok(Self {
            connection,
            window,
            ui,
            titlebar,
            main_menu: None,
            content,
            area: Rect::new(margin as i32, margin as i32, inner.0, inner.1),
            at: (area.x, area.y),
            buttons: 0,
            grab: None,
            resize: None,
            resizable,
            restore: None,
            loose: None,
            zone: None,
            snaps: snaps_windows(),
            before_fullscreen: None,
            keys: Keymap::default(),
            look,
            back: Vec::new(),
            base: Vec::new(),
            underlay: None,
            frame_began: 0,
            animated: true,
            app: None,
            layer: LAYER_NORMAL,
            visible: false,
            focused: false,
            listed: None,
            raw_input: false,
            popup: None,
            popup_source: None,
            choosing: None,
            closed_menu: None,
            tooltip: Tooltip::default(),
            dialog: None,
            file_dialog: None,
            chosen_file: None,
            typed: None,
            chosen_color: None,
            timer: None,
            cursor: Cursor::Default,
            cursor_override: None,
            last_click: None,
            ghost: None,
        })
    }

    pub fn ui(&mut self) -> &mut Ui {
        &mut self.ui
    }

    pub const fn content(&self) -> NodeId {
        self.content
    }

    pub const fn connection(&self) -> &'c Connection {
        self.connection
    }

    pub fn set_title(&mut self, text: &str) {
        if let Some(t) = self.titlebar.as_ref().filter(|t| !t.branded) {
            self.ui.set_text(t.title, text);
        }
        if self.listed.as_deref().is_some_and(|old| old != text) {
            self.list_as(text);
        }
    }

    pub fn frame_of(&self, id: NodeId) -> Rect {
        self.ui.frame(id)
    }

    pub fn on_screen(&self, rect: Rect) -> Rect {
        rect.offset(self.at.0, self.at.1)
    }

    pub fn confine_pointer(&self, mode: u8) -> Result<(), WindowError> {
        self.window.confine(mode)
    }

    pub fn close_button(&self) -> Option<Rect> {
        let close = self.titlebar.as_ref()?.close;
        Some(self.on_screen(self.ui.frame(close)))
    }

    pub fn outer(&self) -> Rect {
        let (width, height) = self.window.size();
        Rect::new(self.at.0, self.at.1, width, height)
    }

    pub const fn inner(&self) -> Rect {
        self.area
    }

    pub const fn inner_size(&self) -> (u32, u32) {
        (self.area.width, self.area.height)
    }

    const fn margin(&self) -> u32 {
        if self.area.x > 0 { self.area.x as u32 } else { 0 }
    }

    pub fn set_underlay(&mut self, pixels: Vec<u32>) {
        self.underlay = Some(pixels);
        self.base.clear();
    }

    pub fn reshape(&mut self, area: Rect) -> Result<(), WindowError> {
        let margin = self.margin();
        let replaced = match self.window.size() == (area.width, area.height) {
            true => None,
            false => {
                let fresh = self.connection.create(area.width, area.height)?;
                self.back.clear();
                self.base.clear();
                Some(core::mem::replace(&mut self.window, fresh))
            }
        };
        self.window.place(area.x, area.y)?;
        self.at = (area.x, area.y);
        self.area = Rect::new(
            margin as i32,
            margin as i32,
            area.width.saturating_sub(2 * margin),
            area.height.saturating_sub(2 * margin),
        );
        self.ui.mark_dirty();
        let Some(old) = replaced else {
            return Ok(());
        };
        if self.visible {
            self.redraw()?;
        }
        self.window.succeed(&old)
    }

    pub fn set_layer(&mut self, layer: u8) -> Result<(), WindowError> {
        self.layer = layer;
        self.window.layer(layer)
    }

    pub fn set_raw_input(&mut self, raw: bool) {
        self.raw_input = raw;
    }

    pub fn modifiers(&self) -> Keymap {
        self.keys
    }

    pub fn set_cursor_override(&mut self, cursor: Option<Cursor>) {
        self.cursor_override = cursor;
        if let Some(c) = cursor {
            self.apply_cursor(c);
        }
    }

    fn apply_cursor(&mut self, cursor: Cursor) {
        if cursor != self.cursor && self.window.cursor(cursor.code()).is_ok() {
            self.cursor = cursor;
        }
    }

    fn timer(&mut self) -> Option<&mut Timer> {
        if self.timer.is_none() {
            self.timer = self.connection.waker().ok().and_then(Timer::start);
        }
        self.timer.as_mut()
    }

    pub fn wake_after(&mut self, ns: u64) -> bool {
        self.timer().map(|t| t.after(ns)).is_some()
    }

    pub fn set_menu(&mut self, menus: Vec<Menu>) {
        let button = match self.main_menu.take() {
            Some(old) => old.button,
            None => {
                let spec = Spec::button("").class("main-menu").icon(&icons::MENU).tooltip("Menu");
                match &self.titlebar {
                    Some(t) => self.ui.insert(t.bar, MENU_INDEX, spec),
                    None => self.ui.insert(ROOT, 0, spec),
                }
            }
        };
        self.main_menu = Some(MainMenu { button, menus });
    }

    pub fn set_menu_enabled(&mut self, command: u32, enabled: bool) {
        self.update_action(command, |a| a.enabled = enabled);
    }

    pub fn set_menu_checked(&mut self, command: u32, checked: bool) {
        self.update_action(command, |a| a.checked = Some(checked));
    }

    fn update_action(&mut self, command: u32, change: impl Fn(&mut super::menu::Action)) {
        if let Some(main) = &mut self.main_menu {
            main.menus
                .iter_mut()
                .filter_map(|m| m.action_mut(command))
                .for_each(change);
        }
    }

    fn open_popup(&mut self, anchor: Anchor, items: &[MenuItem], source: Option<NodeId>) -> Result<(), WindowError> {
        self.hide_tooltip();
        let popup = match &mut self.popup {
            Some(p) => p,
            None => self.popup.insert(Box::new(PopupMenu::new(self.connection)?)),
        };
        let bounds = {
            let size = self.connection.screen().unwrap_or_default();
            Rect::new(0, 0, size.width, size.height)
        };
        popup.show(anchor, bounds, items)?;
        self.popup_source = source;
        Ok(())
    }

    pub fn context_menu(&mut self, x: i32, y: i32, items: &[MenuItem]) -> Result<(), WindowError> {
        self.open_popup(Anchor::Point(self.at.0 + x, self.at.1 + y), items, None)
    }

    pub fn popup_below(&mut self, node: NodeId, items: &[MenuItem]) -> Result<(), WindowError> {
        let frame = self.on_screen(self.ui.frame(node));
        let middle = self.at.0 + self.window.size().0 as i32 / 2;
        let anchor = match frame.x + frame.width as i32 / 2 > middle {
            true => Anchor::BelowRight(frame),
            false => Anchor::Below(frame),
        };
        self.open_popup(anchor, items, None)
    }

    fn open_choices(&mut self, id: NodeId) {
        let chosen = self.ui.chosen(id);
        let items: Vec<MenuItem> = self
            .ui
            .choices(id)
            .iter()
            .zip(0u32..)
            .map(|(label, i)| MenuItem::action(label, CHOICE_COMMANDS + i).checked(chosen == Some(i as usize)))
            .collect();
        let frame = self.on_screen(self.ui.frame(id));
        match self.open_popup(Anchor::Below(frame), &items, Some(id)) {
            Ok(()) => {
                self.choosing = Some(id);
                self.ui.set_checked(id, true);
            }
            Err(e) => hxrt::println!("nook-ui: cannot open the choices: {e:?}"),
        }
    }

    fn open_main_menu(&mut self) {
        let Some(main) = &self.main_menu else {
            return;
        };
        let button = main.button;
        let mut items: Vec<MenuItem> = main.menus.iter().cloned().map(MenuItem::Submenu).collect();
        items.extend([MenuItem::Separator, self.fullscreen_item()]);
        let frame = self.on_screen(self.ui.frame(button));
        match self.open_popup(Anchor::Below(frame), &items, Some(button)) {
            Ok(()) => {
                self.ui.set_checked(button, true);
                hxrt::println!("nook-ui: main menu at {},{}", frame.x, frame.y + frame.height as i32);
            }
            Err(e) => hxrt::println!("nook-ui: cannot open the menu: {e:?}"),
        }
    }

    fn close_popup(&mut self) {
        if let Some(popup) = &mut self.popup {
            let _ = popup.hide();
        }
        if let Some(source) = self.popup_source.take() {
            self.ui.set_checked(source, false);
        }
    }

    fn settle_popup(&mut self) {
        if self.popup.as_mut().is_some_and(|p| p.settle()) {
            self.closed_menu = self.popup_source;
            self.close_popup();
            self.ui.set_backdrop(!self.focused);
        }
    }

    pub fn message(&mut self, id: u32, title: &str, text: &str, buttons: &[&str]) -> Result<(), WindowError> {
        self.open_dialog(id, title, text, None, None, buttons)
    }

    pub fn introduce(&mut self, id: u32, icon: &Icon, name: &str, text: &str) -> Result<(), WindowError> {
        let title = alloc::format!("About {name}");
        self.open_dialog(id, &title, text, Some((icon, name)), None, &["Close"])
    }

    pub fn prompt(&mut self, id: u32, prompt: &Prompt) -> Result<(), WindowError> {
        let entry = Spec::entry("").placeholder(prompt.placeholder);
        let entry = match prompt.masked {
            true => entry.masked(),
            false => entry,
        };
        self.typed = None;
        self.open_dialog(
            id,
            prompt.title,
            prompt.text,
            None,
            Some(entry),
            &["Cancel", prompt.accept],
        )
    }

    pub fn dialog_spots(&self) -> Vec<Rect> {
        let Some(dialog) = &self.dialog else {
            return Vec::new();
        };
        let nodes = dialog.entry.iter().chain(&dialog.buttons);
        nodes
            .map(|&node| dialog.window.on_screen(dialog.window.frame_of(node)))
            .collect()
    }

    pub fn dismiss_dialog(&mut self) {
        self.dialog = None;
    }

    pub fn take_typed(&mut self) -> Option<String> {
        self.typed.take()
    }

    fn open_dialog(
        &mut self,
        id: u32,
        title: &str,
        text: &str,
        brand: Option<(&Icon, &str)>,
        entry: Option<Spec>,
        buttons: &[&str],
    ) -> Result<(), WindowError> {
        let frame = Frame {
            class: "dialog",
            title: Some(title),
            width: DIALOG_WIDTH,
            height: DIALOG_HEIGHT + brand.map_or(0, |_| DIALOG_BRAND),
            margin: DIALOG_MARGIN,
            resizable: false,
        };
        let mut window = AppWindow::open(self.connection, frame)?;
        window.make_transient();
        let content = window.content();
        let ui = window.ui();
        if let Some((icon, name)) = brand {
            let head = ui.add(content, Spec::new("box").row().class("dialog-brand"));
            ui.add(head, Spec::image(icon));
            ui.add(head, Spec::label(name));
        }
        ui.add(content, Spec::label(text).wrap().grow(1).class("dialog-text"));
        let entry = entry.map(|entry| ui.add(content, entry));
        let row = ui.add(content, Spec::new("box").row().class("dialog-buttons"));
        ui.add(row, Spec::new("box").grow(1));
        let ids: Vec<NodeId> = buttons.iter().map(|b| ui.add(row, Spec::button(b))).collect();
        if let Some(target) = entry.or(ids.last().copied()) {
            ui.focus(target);
        }
        if let Some(&accept) = ids.last().filter(|_| entry.is_some()) {
            ui.set_class(accept, "primary", true);
        }
        self.show_dialog(Dialog {
            id,
            window,
            buttons: ids,
            entry,
            picker: None,
        })
    }

    fn show_dialog(&mut self, mut dialog: Dialog<'c>) -> Result<(), WindowError> {
        let (parent, size) = (self.outer(), dialog.window.outer());
        let x = parent.x + (parent.width as i32 - size.width as i32) / 2;
        let y = parent.y + (parent.height as i32 - size.height as i32) / 2;
        dialog.window.reshape(Rect::new(x, y.max(0), size.width, size.height))?;
        dialog.window.show()?;
        self.dialog = Some(Box::new(dialog));
        Ok(())
    }

    pub fn choose_color(&mut self, id: u32, title: &str, color: Color) -> Result<(), WindowError> {
        let frame = Frame {
            class: "dialog",
            title: Some(title),
            width: COLOR_DIALOG_WIDTH,
            height: COLOR_DIALOG_HEIGHT,
            margin: DIALOG_MARGIN,
            resizable: false,
        };
        let mut window = AppWindow::open(self.connection, frame)?;
        window.make_transient();
        let content = window.content();
        let ui = window.ui();
        let picker = ui.add_color_picker(content, color);
        ui.add(content, Spec::new("box").grow(1));
        let row = ui.add(content, Spec::new("box").row().class("dialog-buttons"));
        ui.add(row, Spec::new("box").grow(1));
        let cancel = ui.add(row, Spec::button("Cancel"));
        let choose = ui.add(row, Spec::button("Choose").class("primary"));
        ui.focus(choose);
        self.chosen_color = None;
        self.show_dialog(Dialog {
            id,
            window,
            buttons: alloc::vec![cancel, choose],
            entry: None,
            picker: Some(picker),
        })
    }

    pub fn take_chosen_color(&mut self) -> Option<Color> {
        self.chosen_color.take()
    }

    pub fn color_spots(&self) -> Vec<Rect> {
        let Some((dialog, picker)) = self.dialog.as_ref().and_then(|dialog| Some((dialog, dialog.picker?))) else {
            return Vec::new();
        };
        let swatches = dialog.window.ui.swatches_of(picker);
        swatches
            .iter()
            .map(|&node| dialog.window.on_screen(dialog.window.frame_of(node)))
            .collect()
    }

    pub fn choose_file(
        &mut self,
        id: u32,
        mode: FileMode,
        title: &str,
        start: &str,
        suggested: &str,
    ) -> Result<(), WindowError> {
        if let Some((_, open)) = self.file_dialog.take() {
            open.close();
        }
        let mut dialog = FileDialog::open(self.connection, mode, title, start, suggested)?;
        dialog.place_over(self.outer())?;
        self.file_dialog = Some((id, Box::new(dialog)));
        Ok(())
    }

    pub fn take_chosen_file(&mut self) -> Option<String> {
        self.chosen_file.take()
    }

    fn route_file_dialog(&mut self, event: Event) -> Option<Option<Response>> {
        let (id, dialog) = self.file_dialog.as_mut()?;
        if !dialog.owns(&event) {
            return None;
        }
        let id = *id;
        let choice = dialog.handle(event);
        Some(choice.map(|choice| {
            if let Some((_, dialog)) = self.file_dialog.take() {
                dialog.close();
            }
            match choice {
                FileChoice::Chosen(path) => {
                    self.chosen_file = Some(path);
                    Response::Dialog(id, 0)
                }
                FileChoice::Cancelled => Response::Dialog(id, usize::MAX),
            }
        }))
    }

    fn modal(&self) -> Option<&AppWindow<'c>> {
        match (&self.dialog, &self.file_dialog) {
            (Some(dialog), _) => Some(&dialog.window),
            (None, Some((_, file))) => Some(file.window_ref()),
            (None, None) => None,
        }
    }

    fn route_dialog(&mut self, event: Event) -> Option<Option<Response>> {
        let dialog = self.dialog.as_mut()?;
        if dialog.window.window().id() != event.surface {
            return None;
        }
        let response = dialog.window.handle(event);
        if let (Some(Response::Changed(id)), Some(&choose)) = (&response, dialog.buttons.last())
            && dialog.picker == Some(*id)
        {
            let ui = dialog.window.ui();
            if ui.focused().is_some_and(|node| ui.has_class(node, "swatch")) {
                ui.focus(choose);
            }
        }
        let _ = dialog.window.redraw_if_dirty();
        let answer = match response {
            Some(Response::Clicked(id)) => Some(dialog.buttons.iter().position(|&b| b == id)),
            Some(Response::Activated(id)) if dialog.entry == Some(id) => Some(Some(ACCEPTED)),
            Some(Response::Activated(_)) if dialog.picker.is_some() => Some(Some(ACCEPTED)),
            Some(Response::Close | Response::Escaped) => Some(None),
            _ => None,
        };
        let id = dialog.id;
        let typed = dialog.entry.filter(|_| answer == Some(Some(ACCEPTED)));
        if let Some(entry) = typed {
            self.typed = Some(String::from(dialog.window.ui().text(entry)));
        }
        if let Some(picker) = dialog.picker.filter(|_| answer == Some(Some(ACCEPTED))) {
            self.chosen_color = dialog.window.ui().picked_color(picker);
        }
        Some(answer.map(|chosen| {
            self.dialog = None;
            Response::Dialog(id, chosen.unwrap_or(usize::MAX))
        }))
    }

    fn route_popup(&mut self, event: Event) -> Option<Option<Response>> {
        let popup = self.popup.as_mut().filter(|p| p.owns(&event))?;
        let choice = popup.handle(event);
        Some(match choice {
            Some(Choice::Chosen(command)) => {
                self.close_popup();
                self.obey(command)
            }
            Some(Choice::Dismissed) => {
                self.close_popup();
                None
            }
            None => None,
        })
    }

    fn route_tooltip(&self, event: &Event) -> bool {
        self.tooltip
            .window
            .as_ref()
            .is_some_and(|t| t.window.id() == event.surface)
    }

    fn hide_tooltip(&mut self) {
        if self.tooltip.shown
            && let Some(t) = &mut self.tooltip.window
        {
            let _ = t.hide();
        }
        self.tooltip.shown = false;
        self.tooltip.owner = None;
    }

    fn track_tooltip(&mut self, x: i32, y: i32) {
        let owner = self.ui.tooltip_at(x, y).map(|(id, _)| id);
        if owner == self.tooltip.owner {
            return;
        }
        self.hide_tooltip();
        self.tooltip.owner = owner;
        self.tooltip.since = now();
        self.tooltip.at = (x, y);
        if owner.is_some() {
            self.wake_after(TOOLTIP_DELAY_NS);
        }
    }

    fn show_tooltip(&mut self) -> Result<(), WindowError> {
        let Some(owner) = self.tooltip.owner else {
            return Ok(());
        };
        let Some((_, text)) = self.ui.tooltip_at(self.tooltip.at.0, self.tooltip.at.1) else {
            return Ok(());
        };
        let text = String::from(text);
        let tip = match &mut self.tooltip.window {
            Some(t) => t,
            None => {
                let mut window = AppWindow::fixed(self.connection, Spec::new("tooltip"), Rect::new(0, 0, 1, 1), 0)?;
                window.set_layer(LAYER_OVERLAY)?;
                self.tooltip.window.insert(Box::new(window))
            }
        };
        let ui = tip.ui();
        ui.remove_children(ROOT);
        ui.add(ROOT, Spec::label(&text).wrap());
        let (width, height) = ui.measure_root(TOOLTIP_WIDTH);
        let (x, y) = (
            self.at.0 + self.tooltip.at.0 + TOOLTIP_OFFSET,
            self.at.1 + self.tooltip.at.1 + TOOLTIP_OFFSET,
        );
        let screen = self.connection.screen().unwrap_or_default();
        let x = x.min(screen.width as i32 - width as i32).max(0);
        let above = self.at.1 + self.tooltip.at.1 - height as i32 - TOOLTIP_OFFSET / 2;
        let y = match y + height as i32 <= screen.height as i32 {
            true => y,
            false => above.max(0),
        };
        tip.reshape(Rect::new(x, y, width.max(1), height.max(1)))?;
        tip.show()?;
        self.tooltip.shown = true;
        self.tooltip.owner = Some(owner);
        Ok(())
    }

    fn repaint_base(&mut self, area: Rect) -> Result<Rect, WindowError> {
        let (width, height) = self.window.size();
        let area = area.intersect(&Rect::sized(width, height));
        let stride = width as usize;
        for y in area.y..area.y + area.height as i32 {
            let from = y as usize * stride + area.x as usize;
            let row = from..from + area.width as usize;
            match &self.underlay {
                Some(under) if under.len() == self.base.len() => {
                    self.base[row.clone()].copy_from_slice(&under[row]);
                }
                _ => self.base[row].fill(Color::TRANSPARENT.0),
            }
        }
        let mut base = ImageMut::new(&mut self.base, width, height, stride).map_err(|_| WindowError::NoMemory)?;
        self.ui.repaint(&mut base, area);
        Ok(area)
    }

    fn repaint(&mut self, area: Rect) -> Result<(), WindowError> {
        let area = self.repaint_base(area)?;
        self.present(rows_of(&area)).map(drop)
    }

    fn present(&mut self, rows: Range<u32>) -> Result<Published, WindowError> {
        let width = self.window.size().0;
        let source = match self.back.is_empty() {
            true => &self.base,
            false => &self.back,
        };
        let published = publish_rows(&mut self.window, source, width, rows);
        if self.ui.is_animating() {
            let spent = now().saturating_sub(self.frame_began);
            self.wake_after(FRAME_NS.saturating_sub(spent).max(LEAST_PAUSE_NS));
        }
        published
    }

    fn animate(&mut self) -> Result<(), WindowError> {
        if !self.visible || self.ui.is_dirty() {
            return Ok(());
        }
        if self.ui.is_animating() {
            let since = now().saturating_sub(self.frame_began);
            if since + LEAST_PAUSE_NS < FRAME_NS {
                self.wake_after(FRAME_NS - since);
                return Ok(());
            }
            self.frame_began += since;
            if !self.back.is_empty() {
                self.ui.restate();
                return Ok(());
            }
            let area = self.ui.animate(now());
            return self.repaint(area);
        }
        Ok(())
    }

    fn tick_children(&mut self) {
        if let Some(popup) = &mut self.popup {
            popup.tick();
        }
        if let Some(dialog) = &mut self.dialog {
            dialog.window.tick();
        }
        if let Some((_, dialog)) = &mut self.file_dialog {
            dialog.window().tick();
        }
        if let Some(tooltip) = &mut self.tooltip.window {
            tooltip.tick();
        }
    }

    pub fn tick(&mut self) {
        if let Some(timer) = &mut self.timer {
            timer.arm();
        }
        if let Err(e) = self.animate() {
            hxrt::println!("nook-ui: cannot animate: {e:?}");
            self.set_animated(false);
        }
        self.tick_children();
        let due = self.tooltip.owner.is_some()
            && !self.tooltip.shown
            && self.buttons == 0
            && now().saturating_sub(self.tooltip.since) >= TOOLTIP_DELAY_NS;
        if due && let Err(e) = self.show_tooltip() {
            hxrt::println!("nook-ui: cannot show a tooltip: {e:?}");
            self.tooltip.owner = None;
        }
    }

    fn render_base(&mut self) -> Result<Damage, WindowError> {
        let (width, height) = self.window.size();
        let pixels = width as usize * height as usize;
        self.ui.set_time(now());
        if self.base.len() != pixels {
            self.ui.mark_dirty();
        }
        if !self.ui.is_dirty() {
            return Ok(Damage::new());
        }
        if let Some(changed) = self.ui.update(self.area) {
            for &area in changed.rects() {
                self.repaint_base(area)?;
            }
            return Ok(changed);
        }
        self.base.clear();
        match &self.underlay {
            Some(under) if under.len() == pixels => self.base.extend_from_slice(under),
            _ => self.base.resize(pixels, Color::TRANSPARENT.0),
        }
        let mut base =
            ImageMut::new(&mut self.base, width, height, width as usize).map_err(|_| WindowError::NoMemory)?;
        self.ui.render(&mut base, self.area);
        let mut whole = Damage::new();
        whole.add(Rect::sized(width, height));
        Ok(whole)
    }

    fn present_all(&mut self, changed: &Damage) -> Result<Published, WindowError> {
        let (width, height) = self.window.size();
        let bounds = Rect::sized(width, height);
        let areas = changed.rects().iter().map(|area| area.intersect(&bounds));
        let changed = areas
            .filter(|area| !area.is_empty())
            .reduce(|all, area| all.union(&area));
        self.present(changed.as_ref().map_or(0..0, rows_of))
    }

    pub fn redraw(&mut self) -> Result<(), WindowError> {
        let mut changed = self.render_base()?;
        if !self.back.is_empty() {
            self.back.clear();
            let (width, height) = self.window.size();
            changed.add(Rect::sized(width, height));
        }
        self.present_all(&changed).map(drop)
    }

    pub fn redraw_if_dirty(&mut self) -> Result<(), WindowError> {
        match self.ui.is_dirty() {
            true => self.redraw(),
            false => Ok(()),
        }
    }

    pub fn redraw_with(&mut self, overlay: impl FnMut(&mut ImageMut, &Ui)) -> Result<Published, WindowError> {
        let changed = self.render_base()?;
        self.lay_over(changed, overlay)
    }

    fn lay_over(
        &mut self,
        mut changed: Damage,
        mut overlay: impl FnMut(&mut ImageMut, &Ui),
    ) -> Result<Published, WindowError> {
        let (width, height) = self.window.size();
        let bounds = Rect::sized(width, height);
        if self.back.len() != self.base.len() {
            self.back.clear();
            self.back.extend_from_slice(&self.base);
            changed.add(bounds);
        }
        for area in changed.rects().iter().map(|area| area.intersect(&bounds)) {
            let rows = rows_of(&area);
            let span = rows.start as usize * width as usize..rows.end as usize * width as usize;
            self.back[span.clone()].copy_from_slice(&self.base[span]);
            let mut back =
                ImageMut::new(&mut self.back, width, height, width as usize).map_err(|_| WindowError::NoMemory)?;
            back.set_clip(Rect::new(0, area.y, width, area.height));
            overlay(&mut back, &self.ui);
        }
        self.present_all(&changed)
    }

    pub fn needs_redraw(&self) -> bool {
        let (width, height) = self.window.size();
        self.ui.is_dirty() || self.base.len() != width as usize * height as usize
    }

    pub fn publish_node(
        &mut self,
        node: NodeId,
        paint: impl FnOnce(&mut ImageMut, Rect) -> Option<Rect>,
    ) -> Result<Published, WindowError> {
        let frame = self.ui.frame(node);
        let changed = paint(&mut self.window.pixels()?, frame);
        match changed {
            Some(area) => self.window.commit(area).map(|()| Published::Committed),
            None => Ok(Published::Unchanged),
        }
    }

    pub fn redraw_rows(
        &mut self,
        rows: Range<u32>,
        overlay: impl FnMut(&mut ImageMut, &Ui),
    ) -> Result<Published, WindowError> {
        let mut changed = self.render_base()?;
        let height = rows.end.saturating_sub(rows.start);
        changed.add(Rect::new(0, rows.start as i32, self.window.size().0, height));
        self.lay_over(changed, overlay)
    }

    pub fn show(&mut self) -> Result<(), WindowError> {
        if self.animated && !self.visible {
            self.ui.set_animated(is_lively());
        }
        self.redraw()?;
        self.window.show(true)?;
        self.visible = true;
        Ok(())
    }

    pub fn hide(&mut self) -> Result<(), WindowError> {
        self.visible = false;
        self.ui.leave();
        self.ui.set_animated(false);
        self.window.show(false)
    }

    pub const fn is_visible(&self) -> bool {
        self.visible
    }

    pub fn window(&self) -> &Window<'c> {
        &self.window
    }

    pub fn is_main(&self, event: &Event) -> bool {
        event.surface == self.window.id()
    }

    pub fn owns(&self, event: &Event) -> bool {
        event.surface == self.window.id()
            || self.popup.as_ref().is_some_and(|p| p.owns(event))
            || self.file_dialog.as_ref().is_some_and(|(_, d)| d.owns(event))
            || self
                .dialog
                .as_ref()
                .is_some_and(|d| d.window.window().id() == event.surface)
            || self.route_tooltip(event)
    }

    pub fn refresh_theme(&mut self) {
        self.snaps = snaps_windows();
        let look = current_look();
        self.ui.set_lively(self.animated && self.visible && is_lively());
        if look != self.look {
            self.ui.set_theme(load_theme(&look));
            self.look = look;
        }
    }

    fn on_titlebar(&self, x: i32, y: i32) -> bool {
        let Some(t) = &self.titlebar else {
            return false;
        };
        self.ui
            .node_at(x, y)
            .is_some_and(|n| self.ui.contains(t.bar, n) && self.ui.interactive(n).is_none())
    }

    fn edges_at(&self, x: i32, y: i32) -> Edges {
        if !self.resizable || self.restore.is_some() || self.is_fullscreen() {
            return Edges::default();
        }
        let f = self.area;
        let (right, bottom) = (f.x + f.width as i32, f.y + f.height as i32);
        let near = |value: i32, edge: i32| (value - edge).abs() < RESIZE_BAND;
        let within_x = x > f.x - RESIZE_BAND && x < right + RESIZE_BAND;
        let within_y = y > f.y - RESIZE_BAND && y < bottom + RESIZE_BAND;
        let mut edges = 0;
        if within_y && near(x, f.x) {
            edges |= Edges::LEFT;
        }
        if within_y && near(x, right) {
            edges |= Edges::RIGHT;
        }
        if within_x && near(y, f.y) {
            edges |= Edges::TOP;
        }
        if within_x && near(y, bottom) {
            edges |= Edges::BOTTOM;
        }
        Edges(edges)
    }

    fn frame_at(&self, at: (i32, i32)) -> Rect {
        let margin = self.margin() as i32;
        Rect::new(at.0 + margin, at.1 + margin, self.area.width, self.area.height)
    }

    fn around(&self, frame: Rect) -> Rect {
        let margin = self.margin();
        Rect::new(
            frame.x - margin as i32,
            frame.y - margin as i32,
            frame.width + 2 * margin,
            frame.height + 2 * margin,
        )
    }

    fn work_area(&self) -> Option<Rect> {
        let work = self.connection.work_area().ok()?;
        Some(Rect::new(work.x, work.y, work.width, work.height))
    }

    fn drag(&mut self) -> Option<Response> {
        let ((gx, gy), pointer) = (self.grab?, self.connection.pointer().ok()?);
        let mut at = (pointer.x - gx, pointer.y - gy);
        if self.restore.is_some() || self.loose.is_some() {
            let moved = (at.0 - self.at.0).abs() + (at.1 - self.at.1).abs();
            return (moved > PULL_FREE)
                .then(|| self.pull_free((pointer.x, pointer.y)))
                .flatten();
        }
        if self.snaps
            && let Some(work) = self.work_area()
        {
            let margin = self.margin() as i32;
            let (x, y) = attracted(self.frame_at(at), work);
            at = (x - margin, y - margin);
            self.mark_zone((pointer.x, pointer.y), work);
        }
        if at != self.at && self.window.place(at.0, at.1).is_ok() {
            self.at = at;
        }
        None
    }

    fn mark_zone(&mut self, pointer: (i32, i32), work: Rect) {
        let screen = self.connection.screen().unwrap_or_default();
        let zone = Zone::under(pointer, (screen.width, screen.height), work).filter(|_| self.resizable);
        if zone != self.zone {
            self.zone = zone;
            let _ = self
                .window
                .outline(zone.map_or(Rect::default(), |zone| zone.area(work)));
        }
    }

    fn pull_free(&mut self, pointer: (i32, i32)) -> Option<Response> {
        let (gx, gy) = self.grab?;
        let previous = self.restore.take().or(self.loose.take())?;
        self.loose = None;
        self.show_maximized();
        let gx = (i64::from(gx) * i64::from(previous.width) / i64::from(self.window.size().0.max(1))) as i32;
        let target = Rect::new(pointer.0 - gx, pointer.1 - gy, previous.width, previous.height);
        self.reshape(target).ok()?;
        self.grab = Some((gx, gy));
        hxrt::println!("nook-ui: window is {}x{}", self.area.width, self.area.height);
        Some(Response::Resized(self.area.width, self.area.height))
    }

    fn drop_in_zone(&mut self) -> Option<Response> {
        let zone = self.zone.take()?;
        self.hide_outline();
        match zone {
            Zone::Whole if self.restore.is_none() => self.toggle_maximize(),
            zone => self.tile(zone),
        }
    }

    fn tile(&mut self, zone: Zone) -> Option<Response> {
        let target = self.around(zone.area(self.work_area()?));
        let previous = self.restore.take().or(self.loose).unwrap_or_else(|| self.outer());
        self.loose = Some(previous);
        self.show_maximized();
        self.reshape(target).ok()?;
        hxrt::println!("nook-ui: window sits {zone:?}");
        Some(Response::Resized(self.area.width, self.area.height))
    }

    fn untile(&mut self) -> Option<Response> {
        let previous = self.loose.take()?;
        self.reshape(previous).ok()?;
        hxrt::println!("nook-ui: window is {}x{}", self.area.width, self.area.height);
        Some(Response::Resized(self.area.width, self.area.height))
    }

    fn show_maximized(&mut self) {
        if let Some(maximize) = self.titlebar.as_ref().and_then(|t| t.maximize) {
            let icon = match self.restore {
                Some(_) => &icons::RESTORE,
                None => &icons::MAXIMIZE,
            };
            self.ui.set_icon(maximize, icon);
        }
    }

    fn finish_resize(&mut self, resize: Resize, x: i32, y: i32) -> Option<Response> {
        self.hide_outline();
        let target = self.resized(&resize, x, y);
        if target == resize.start {
            return None;
        }
        self.reshape(target).ok()?;
        hxrt::println!("nook-ui: window is {}x{}", self.area.width, self.area.height);
        Some(Response::Resized(self.area.width, self.area.height))
    }

    fn preview_resize(&self, x: i32, y: i32) {
        if let Some(resize) = &self.resize {
            let margin = self.margin();
            let target = self.resized(resize, x, y);
            let frame = Rect::new(
                target.x + margin as i32,
                target.y + margin as i32,
                target.width.saturating_sub(2 * margin),
                target.height.saturating_sub(2 * margin),
            );
            let _ = self.window.outline(frame);
        }
    }

    fn hide_outline(&self) {
        let _ = self.window.outline(Rect::new(0, 0, 0, 0));
    }

    fn resized(&self, resize: &Resize, x: i32, y: i32) -> Rect {
        let (dx, dy) = (self.at.0 + x - resize.origin.0, self.at.1 + y - resize.origin.1);
        let start = resize.start;
        let margin = 2 * self.margin();
        let (min_w, min_h) = (MIN_WIDTH + margin, MIN_HEIGHT + margin);
        let grow = |size: u32, delta: i32, min: u32| (size as i64 + i64::from(delta)).max(i64::from(min)) as u32;
        let width = match (resize.edges.has(Edges::LEFT), resize.edges.has(Edges::RIGHT)) {
            (true, _) => grow(start.width, -dx, min_w),
            (_, true) => grow(start.width, dx, min_w),
            _ => start.width,
        };
        let height = match (resize.edges.has(Edges::TOP), resize.edges.has(Edges::BOTTOM)) {
            (true, _) => grow(start.height, -dy, min_h),
            (_, true) => grow(start.height, dy, min_h),
            _ => start.height,
        };
        let left = match resize.edges.has(Edges::LEFT) {
            true => start.x + start.width as i32 - width as i32,
            false => start.x,
        };
        let top = match resize.edges.has(Edges::TOP) {
            true => start.y + start.height as i32 - height as i32,
            false => start.y,
        };
        Rect::new(left, top, width, height)
    }

    pub const fn is_maximized(&self) -> bool {
        self.restore.is_some()
    }

    pub const fn is_focused(&self) -> bool {
        self.focused
    }

    pub const fn is_dragging(&self) -> bool {
        self.grab.is_some() || self.resize.is_some()
    }

    pub fn grips_edge(&self, x: i32, y: i32) -> bool {
        self.edges_at(x, y) != Edges::default()
    }

    pub const fn track_buttons(&mut self, buttons: u32) {
        self.buttons = buttons;
    }

    pub fn begin_move(&mut self, x: i32, y: i32) {
        if self.buttons & LEFT_BUTTON != 0 && !self.is_fullscreen() {
            self.grab = Some((x, y));
            self.update_cursor(x, y);
        }
    }

    pub fn begin_resize(&mut self, sides: Sides, x: i32, y: i32) {
        let edges = sides.edges();
        if self.buttons & LEFT_BUTTON != 0 && self.resizable && self.restore.is_none() && edges != Edges::default() {
            self.resize = Some(Resize {
                edges,
                origin: (self.at.0 + x, self.at.1 + y),
                start: self.outer(),
            });
            self.update_cursor(x, y);
        }
    }

    pub const fn is_fullscreen(&self) -> bool {
        self.before_fullscreen.is_some()
    }

    pub fn set_fullscreen(&mut self, fullscreen: bool) -> Result<(), WindowError> {
        if fullscreen == self.is_fullscreen() {
            return Ok(());
        }
        let target = match self.before_fullscreen.take() {
            Some(previous) => previous,
            None => {
                let screen = self.connection.screen()?;
                let margin = self.margin();
                self.before_fullscreen = Some(self.outer());
                Rect::new(
                    -(margin as i32),
                    -(margin as i32),
                    screen.width + 2 * margin,
                    screen.height + 2 * margin,
                )
            }
        };
        if let Some(bar) = self.titlebar.as_ref().map(|t| t.bar) {
            self.ui.set_hidden(bar, fullscreen);
        }
        self.ui.set_class(ROOT, "fullscreen", fullscreen);
        self.window.fill_screen(fullscreen)?;
        self.reshape(target)?;
        hxrt::println!("nook-ui: window is {}x{}", self.area.width, self.area.height);
        Ok(())
    }

    pub fn follow_screen(&mut self) -> Option<Response> {
        self.titlebar.as_ref()?;
        self.close_popup();
        let target = if self.is_fullscreen() {
            let screen = self.connection.screen().ok()?;
            self.around(Rect::sized(screen.width, screen.height))
        } else {
            let work = self.work_area()?;
            match self.restore {
                Some(_) => self.around(work),
                None => {
                    self.loose = None;
                    self.around(brought_inside(self.frame_at(self.at), work, self.resizable))
                }
            }
        };
        if target == self.outer() {
            return None;
        }
        let old = self.window.size();
        self.reshape(target).ok()?;
        (self.window.size() != old).then(|| {
            hxrt::println!("nook-ui: window is {}x{}", self.area.width, self.area.height);
            Response::Resized(self.area.width, self.area.height)
        })
    }

    fn toggle_fullscreen(&mut self) -> Option<Response> {
        if let Err(e) = self.set_fullscreen(!self.is_fullscreen()) {
            hxrt::println!("nook-ui: cannot fill the screen: {e:?}");
            return None;
        }
        Some(Response::Resized(self.area.width, self.area.height))
    }

    fn fullscreen_item(&self) -> MenuItem {
        MenuItem::action("Full Screen", FULL_SCREEN)
            .hint("F11")
            .checked(self.is_fullscreen())
    }

    fn open_window_menu(&mut self, x: i32, y: i32) {
        let size = if self.is_maximized() { "Restore" } else { "Maximize" };
        let items = [
            MenuItem::action("Minimize", MINIMIZE).hint("Super+Down"),
            MenuItem::action(size, MAXIMIZE)
                .hint("Super+Up")
                .enabled(self.resizable),
            self.fullscreen_item(),
            MenuItem::Separator,
            MenuItem::action("Close", CLOSE),
        ];
        if let Err(e) = self.context_menu(x, y, &items) {
            hxrt::println!("nook-ui: cannot open the menu: {e:?}");
        }
    }

    fn obey(&mut self, command: u32) -> Option<Response> {
        match command {
            command if command >= CHOICE_COMMANDS => {
                let id = self.choosing.take()?;
                let index = (command - CHOICE_COMMANDS) as usize;
                self.ui.choose(id, index).then_some(Response::Changed(id))
            }
            MINIMIZE => {
                self.minimize();
                None
            }
            MAXIMIZE => self.toggle_maximize(),
            FULL_SCREEN => self.toggle_fullscreen(),
            CLOSE => Some(Response::Close),
            command => Some(Response::Menu(command)),
        }
    }

    pub fn toggle_maximize(&mut self) -> Option<Response> {
        let target = match self.restore.take() {
            Some(previous) => previous,
            None => {
                let work = self.connection.work_area().ok()?;
                let m = self.margin();
                self.restore = Some(self.outer());
                Rect::new(
                    work.x - m as i32,
                    work.y - m as i32,
                    work.width + 2 * m,
                    work.height + 2 * m,
                )
            }
        };
        self.reshape(target).ok()?;
        hxrt::println!("nook-ui: window is {}x{}", self.area.width, self.area.height);
        self.show_maximized();
        Some(Response::Resized(self.area.width, self.area.height))
    }

    fn double_click(&mut self, id: NodeId) -> bool {
        let time = now();
        let repeated = self
            .last_click
            .is_some_and(|(last, at)| last == id && time.saturating_sub(at) < DOUBLE_CLICK_NS);
        self.last_click = (!repeated).then_some((id, time));
        repeated
    }

    fn update_cursor(&mut self, x: i32, y: i32) {
        let wanted = self
            .cursor_override
            .or_else(|| self.resize.as_ref().and_then(|r| r.edges.cursor()))
            .or_else(|| self.grab.map(|_| Cursor::Move))
            .or_else(|| self.edges_at(x, y).cursor())
            .unwrap_or_else(|| self.ui.cursor_at(x, y));
        self.apply_cursor(wanted);
    }

    fn after_release(&mut self, response: Option<Response>) -> Option<Response> {
        let closed = self.closed_menu.take();
        let titlebar = self.titlebar.as_ref().map(|t| (t.close, t.maximize));
        let minimize = self.titlebar.as_ref().and_then(|t| t.minimize);
        match response? {
            Response::Clicked(id) if minimize == Some(id) => {
                self.minimize();
                None
            }
            Response::Clicked(id) if titlebar.is_some_and(|(close, _)| close == id) => Some(Response::Close),
            Response::Clicked(id) if titlebar.is_some_and(|(_, max)| max == Some(id)) => self.toggle_maximize(),
            Response::Clicked(id) if self.main_menu.as_ref().is_some_and(|m| m.button == id) => {
                if closed != Some(id) {
                    self.open_main_menu();
                }
                None
            }
            Response::Clicked(id) if self.ui.is_dropdown(id) => {
                if closed != Some(id) {
                    self.open_choices(id);
                }
                None
            }
            Response::Selected(id) if self.double_click(id) => Some(Response::Activated(id)),
            Response::Picked(list, index) => {
                let is_repeated = self.ui.row_node(list, index).is_some_and(|row| self.double_click(row));
                Some(match is_repeated {
                    true => Response::Opened(list, index),
                    false => Response::Picked(list, index),
                })
            }
            other => Some(other),
        }
    }

    fn button(&mut self, event: &Event) -> Option<Response> {
        let previous = self.buttons;
        self.buttons = event.value;
        let (x, y) = (event.x, event.y);
        if previous & RIGHT_BUTTON == 0 && event.value & RIGHT_BUTTON != 0 && self.grab.is_none() {
            if self.listed.is_some() && self.on_titlebar(x, y) {
                self.open_window_menu(x, y);
                return None;
            }
            self.ui.pointer(x, y);
            let target = self.ui.node_at(x, y).and_then(|n| self.ui.interactive(n));
            return Some(Response::Secondary(target, x, y));
        }
        let pressed = previous & LEFT_BUTTON == 0 && event.value & LEFT_BUTTON != 0;
        let released = previous & LEFT_BUTTON != 0 && event.value & LEFT_BUTTON == 0;
        if pressed {
            let edges = self.edges_at(x, y);
            if edges != Edges::default() {
                self.resize = Some(Resize {
                    edges,
                    origin: (self.at.0 + x, self.at.1 + y),
                    start: self.outer(),
                });
                return None;
            }
            if self.on_titlebar(x, y) {
                let bar = self.titlebar.as_ref().map_or(ROOT, |t| t.bar);
                if self.resizable && self.double_click(bar) {
                    return self.toggle_maximize();
                }
                self.grab = Some((x, y));
                self.update_cursor(x, y);
                return None;
            }
            let extend = self.keys.shift();
            self.ui.set_time(now());
            return self.ui.press_with(x, y, extend);
        }
        if released {
            if let Some(resize) = self.resize.take() {
                return self.finish_resize(resize, x, y);
            }
            if self.grab.take().is_some() {
                self.update_cursor(x, y);
                return self.drop_in_zone();
            }
            self.ui.pointer(x, y);
            let response = self.ui.release();
            return self.after_release(response);
        }
        None
    }

    fn motion(&mut self, event: &Event) -> Option<Response> {
        let (x, y) = (event.x, event.y);
        if self.resize.is_some() {
            self.update_cursor(x, y);
            self.preview_resize(x, y);
            return None;
        }
        if self.grab.is_some() {
            return self.drag();
        }
        let was_carrying = self.ui.is_carrying();
        let response = self.ui.pointer(x, y);
        self.update_cursor(x, y);
        if self.ui.is_carrying() {
            self.hide_tooltip();
            self.move_ghost((x, y));
            return self.ui.carried_node().filter(|_| !was_carrying).map(Response::Carried);
        }
        self.track_tooltip(x, y);
        response
    }

    fn clipboard_key(&mut self, letter: char) -> Option<Option<Response>> {
        let focus = self.ui.focused().filter(|&f| self.ui.is_editor(f))?;
        match letter {
            'c' | 'x' => {
                if let Some(text) = self.ui.selected_text(focus) {
                    let _ = self.connection.set_clipboard(text.as_bytes());
                }
                let cut = letter == 'x' && self.ui.delete_selection(focus);
                Some(cut.then_some(Response::Changed(focus)))
            }
            'v' => {
                let bytes = self.connection.clipboard().ok()?;
                let text = core::str::from_utf8(&bytes).ok()?;
                self.ui.insert_text(focus, text);
                Some(Some(Response::Changed(focus)))
            }
            'a' => {
                self.ui.select_all(focus);
                Some(None)
            }
            'z' => Some(self.ui.undo(focus).then_some(Response::Changed(focus))),
            'y' => Some(self.ui.redo(focus).then_some(Response::Changed(focus))),
            _ => None,
        }
    }

    pub fn clipboard_command(&mut self, letter: char) -> Option<Response> {
        self.clipboard_key(letter).flatten()
    }

    pub fn paste_text(&self) -> Option<String> {
        let bytes = self.connection.clipboard().ok()?;
        core::str::from_utf8(&bytes).ok().map(String::from)
    }

    fn key(&mut self, event: &Event) -> Option<Response> {
        self.keys
            .set_layout(LayoutNumber::new(event.layout()).unwrap_or_default());
        let key = self.keys.translate(event.code, event.value as u8);
        self.hide_tooltip();
        let is_fill_key = event.code == FULL_SCREEN_KEY || (self.keys.logo() && event.code == LETTER_F_KEY);
        if is_fill_key && self.listed.is_some() {
            return (event.value == PRESSED).then(|| self.toggle_fullscreen()).flatten();
        }
        if self.keys.logo() {
            return self.window_key(key);
        }
        match (self.raw_input, key) {
            (_, Key::None) => None,
            (true, key) => Some(Response::Key(key)),
            (false, Key::Ctrl(letter)) => {
                if let Some(handled) = self.clipboard_key(letter) {
                    return handled.map(|response| self.ui.follow_color(response));
                }
                let command = self
                    .main_menu
                    .as_ref()
                    .and_then(|m| m.menus.iter().find_map(|menu| menu.shortcut(letter)));
                match command {
                    Some(c) => Some(Response::Menu(c)),
                    None => self.ui.key(key, self.keys.shift()),
                }
            }
            (false, key) => {
                let modifiers = Modifiers {
                    shift: self.keys.shift(),
                    ctrl: self.keys.ctrl(),
                };
                match self.ui.key_with(key, modifiers) {
                    Some(Response::Clicked(id)) if self.ui.is_dropdown(id) => {
                        self.open_choices(id);
                        None
                    }
                    other => other,
                }
            }
        }
    }

    fn window_key(&mut self, key: Key) -> Option<Response> {
        let maximized = self.restore.is_some();
        match key {
            Key::Down if self.is_fullscreen() => self.toggle_fullscreen(),
            Key::Up if self.is_fullscreen() => None,
            Key::Up if self.resizable && !maximized => self.toggle_maximize(),
            Key::Down if maximized => self.toggle_maximize(),
            Key::Down if self.loose.is_some() => self.untile(),
            Key::Left if self.resizable && self.snaps => self.tile(Zone::Left),
            Key::Right if self.resizable && self.snaps => self.tile(Zone::Right),
            Key::Down => {
                self.minimize();
                None
            }
            _ => None,
        }
    }

    fn wheel(&mut self, event: &Event) -> Option<Response> {
        let wheel = Wheel::of(event);
        if self.raw_input {
            return Some(Response::Wheel(wheel));
        }
        self.ui.set_time(now());
        self.ui.wheel_by(wheel.pixels(WHEEL_STEP), wheel.glides);
        None
    }

    fn scroll(&mut self, event: &Event) -> Option<Response> {
        let step = ScrollStep::of(event);
        if self.raw_input {
            return Some(Response::Scroll(step));
        }
        self.ui.set_time(now());
        self.ui.scroll(step);
        None
    }

    pub fn offer_files(&mut self, paths: &[String], icon: &Icon, name: &str) -> Result<(), WindowError> {
        self.window.offer(&parcel::pack(paths.iter().map(String::as_str)))?;
        let root = Spec::new("tooltip").class("carried").row();
        let mut ghost = Self::fixed(self.connection, root, Rect::sized(1, 1), 0)?;
        ghost.set_layer(LAYER_OVERLAY)?;
        let ui = ghost.ui();
        ui.add(ROOT, Spec::image(icon));
        ui.add(ROOT, Spec::label(name).shrink());
        let (width, height) = ui.measure_root(GHOST_WIDTH);
        let at = self.connection.pointer()?;
        let at = (at.x + GHOST_OFFSET, at.y + GHOST_OFFSET);
        ghost.reshape(Rect::new(at.0, at.1, width.max(1), height.max(1)))?;
        ghost.show()?;
        self.ghost = Some(Box::new(ghost));
        Ok(())
    }

    pub fn received_files(&self) -> Vec<String> {
        self.connection
            .dropped()
            .map_or_else(|_| Vec::new(), |packed| parcel::unpack(&packed))
    }

    pub fn finish_receiving(&self) {
        if let Err(e) = self.connection.finish_drop() {
            hxrt::println!("nook-ui: cannot tell that the files have come: {e:?}");
        }
    }

    pub fn move_to(&mut self, x: i32, y: i32) -> Result<(), WindowError> {
        self.window.place(x, y)?;
        self.at = (x, y);
        Ok(())
    }

    fn move_ghost(&mut self, (x, y): (i32, i32)) {
        if let Some(ghost) = &mut self.ghost {
            let _ = ghost.move_to(self.at.0 + x + GHOST_OFFSET, self.at.1 + y + GHOST_OFFSET);
        }
    }

    fn settle_ghost(&mut self) {
        if !self.ui.is_carrying() && self.ghost.take().is_some() {
            let _ = self.window.offer(&[]);
        }
    }

    pub fn handle(&mut self, event: Event) -> Option<Response> {
        let response = self.dispatch(event);
        self.settle_ghost();
        response
    }

    fn dispatch(&mut self, event: Event) -> Option<Response> {
        if let Some(routed) = self.route_popup(event) {
            return routed;
        }
        if let Some(routed) = self.route_dialog(event) {
            return routed;
        }
        if let Some(routed) = self.route_file_dialog(event) {
            return routed;
        }
        if self.route_tooltip(&event) {
            return None;
        }
        if !matches!(event.kind, FOCUS_IN | FOCUS_OUT) {
            self.settle_popup();
        }
        if let Some(modal) = self.modal()
            && matches!(
                event.kind,
                BUTTONS | KEY | WHEEL | SCROLL | CLOSE_ASKED | DRAG_OVER | DROP
            )
        {
            if matches!(event.kind, BUTTONS | CLOSE_ASKED) && event.value != 0 {
                let _ = modal.window().show(true);
            }
            return None;
        }
        match event.kind {
            MOTION | ENTER => self.motion(&event),
            LEAVE => {
                self.ui.cancel_drag();
                self.ui.leave();
                self.hide_tooltip();
                None
            }
            BUTTONS => {
                self.hide_tooltip();
                self.button(&event)
            }
            WHEEL => self.wheel(&event),
            SCROLL => self.scroll(&event),
            FOCUS_IN => {
                self.focused = true;
                self.refresh_theme();
                self.ui.set_backdrop(false);
                None
            }
            FOCUS_OUT => {
                self.focused = false;
                self.grab = None;
                self.ui.cancel_drag();
                if self.resize.take().is_some() | self.zone.take().is_some() {
                    self.hide_outline();
                }
                self.hide_tooltip();
                let popup_open = self.popup.as_ref().is_some_and(|p| p.is_open());
                self.ui.set_backdrop(!popup_open);
                None
            }
            KEY => self.key(&event),
            CLOSE_ASKED => Some(Response::Close),
            SCREEN => self.follow_screen(),
            DRAG_AWAY => {
                self.ui.carry_away(event.value != 0);
                None
            }
            DRAG_OVER => {
                self.ui.carry_from_outside(event.x, event.y);
                None
            }
            DRAG_LEAVE => {
                self.ui.cancel_drag();
                None
            }
            DROP => Some(Response::Received(self.ui.receive())),
            DRAG_DONE => Some(Response::Delivered),
            _ => None,
        }
    }

    pub fn pump(&mut self) -> Result<Vec<Response>, WindowError> {
        let mut responses = Vec::new();
        while let Some(event) = self.connection.event() {
            responses.extend(self.handle(event));
        }
        self.settle_popup();
        self.tick();
        self.redraw_if_dirty()?;
        Ok(responses)
    }
}
