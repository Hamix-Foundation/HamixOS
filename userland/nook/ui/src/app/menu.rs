use alloc::boxed::Box;
use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use hxdisplay::{Connection, WindowError};
use hxdraw::Rect;
use hxkeymap::Key;
use hxproto::window::{BUTTONS, ENTER, Event, FOCUS_IN, FOCUS_OUT, KEY, LAYER_PANEL, LEAVE, MOTION};

use super::window::AppWindow;
use crate::icons::{self, Icon};
use crate::ui::{NodeId, ROOT, Response, Role, Spec};

const MIN_WIDTH: u32 = 150;
const MAX_WIDTH: u32 = 340;
const MARGIN: u32 = 16;
const BUTTON_GAP: i32 = 2;
const BRANCH_OVERLAP: i32 = 2;
const SWITCH_DELAY_NS: u64 = 180_000_000;
const AIM_SLOPE: i32 = 2;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Action {
    pub label: String,
    pub command: u32,
    pub shortcut: Option<char>,
    pub hint: String,
    pub icon: Option<Icon>,
    pub enabled: bool,
    pub checked: Option<bool>,
    pub danger: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MenuItem {
    Action(Action),
    Submenu(Menu),
    Separator,
}

impl MenuItem {
    pub fn action(label: &str, command: u32) -> Self {
        Self::Action(Action {
            label: String::from(label),
            command,
            shortcut: None,
            hint: String::new(),
            icon: None,
            enabled: true,
            checked: None,
            danger: false,
        })
    }

    fn with(mut self, change: impl FnOnce(&mut Action)) -> Self {
        if let Self::Action(action) = &mut self {
            change(action);
        }
        self
    }

    pub fn shortcut(self, key: char) -> Self {
        self.with(|a| {
            a.shortcut = Some(key.to_ascii_lowercase());
            a.hint = format!("Ctrl+{}", key.to_ascii_uppercase());
        })
    }

    pub fn hint(self, hint: &str) -> Self {
        self.with(|a| a.hint = hint.into())
    }

    pub fn icon(self, icon: &Icon) -> Self {
        self.with(|a| a.icon = Some(icon.clone()))
    }

    pub fn enabled(self, enabled: bool) -> Self {
        self.with(|a| a.enabled = enabled)
    }

    pub fn checked(self, checked: bool) -> Self {
        self.with(|a| a.checked = Some(checked))
    }

    pub fn danger(self) -> Self {
        self.with(|a| a.danger = true)
    }

    fn action_mut(&mut self, command: u32) -> Option<&mut Action> {
        match self {
            Self::Action(a) if a.command == command => Some(a),
            Self::Submenu(menu) => menu.action_mut(command),
            _ => None,
        }
    }

    fn has_picture(&self) -> bool {
        matches!(self, Self::Action(a) if a.icon.is_some() || a.checked.is_some())
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Menu {
    pub title: String,
    pub items: Vec<MenuItem>,
}

impl Menu {
    pub fn new(title: &str) -> Self {
        Self {
            title: String::from(title),
            items: Vec::new(),
        }
    }

    pub fn item(mut self, item: MenuItem) -> Self {
        self.items.push(item);
        self
    }

    pub fn separator(self) -> Self {
        self.item(MenuItem::Separator)
    }

    pub(crate) fn shortcut(&self, key: char) -> Option<u32> {
        self.items.iter().find_map(|item| match item {
            MenuItem::Action(a) if a.enabled && a.shortcut == Some(key) => Some(a.command),
            MenuItem::Submenu(menu) => menu.shortcut(key),
            _ => None,
        })
    }

    pub(crate) fn action_mut(&mut self, command: u32) -> Option<&mut Action> {
        self.items.iter_mut().find_map(|item| item.action_mut(command))
    }
}

pub enum Choice {
    Chosen(u32),
    Dismissed,
}

enum Entry {
    Command(u32),
    Branch(Vec<MenuItem>),
}

#[derive(Clone, Copy)]
pub enum Anchor {
    Point(i32, i32),
    Below(Rect),
    BelowRight(Rect),
    Beside(Rect),
}

impl Anchor {
    fn place(self, width: u32, height: u32, bounds: Rect) -> (i32, i32) {
        let (width, height) = (width as i32, height as i32);
        let (right, bottom) = (bounds.x + bounds.width as i32, bounds.y + bounds.height as i32);
        match self {
            Self::Point(x, y) => {
                let top = if y + height <= bottom { y } else { y - height };
                (x.min(right - width).max(bounds.x), top.max(bounds.y))
            }
            Self::Below(button) | Self::BelowRight(button) => {
                let button_right = button.x + button.width as i32;
                let hangs_left = matches!(self, Self::BelowRight(_)) || button.x + width > right;
                let left = if hangs_left { button_right - width } else { button.x };
                let under = button.y + button.height as i32 + BUTTON_GAP;
                let above = button.y - BUTTON_GAP - height;
                let top = if under + height <= bottom { under } else { above };
                (left.min(right - width).max(bounds.x), top.max(bounds.y))
            }
            Self::Beside(row) => {
                let after = row.x + row.width as i32 - BRANCH_OVERLAP;
                let left = match after + width <= right {
                    true => after,
                    false => (row.x + BRANCH_OVERLAP - width).max(bounds.x),
                };
                (left, row.y.min(bottom - height).max(bounds.y))
            }
        }
    }
}

struct Branch<'c> {
    row: NodeId,
    menu: Box<PopupMenu<'c>>,
}

pub struct PopupMenu<'c> {
    window: AppWindow<'c>,
    entries: Vec<(NodeId, Entry)>,
    branch: Option<Branch<'c>>,
    spare: Option<Box<PopupMenu<'c>>>,
    nested: bool,
    pointer: (i32, i32),
    switching: Option<u64>,
    bounds: Rect,
    open: bool,
    lost_focus: bool,
}

impl<'c> PopupMenu<'c> {
    pub fn new(connection: &'c Connection) -> Result<Self, WindowError> {
        let area = Rect::new(0, 0, 2 * MARGIN + 1, 2 * MARGIN + 1);
        let mut window = AppWindow::fixed(connection, Spec::new("popup"), area, MARGIN)?;
        window.set_layer(LAYER_PANEL)?;
        window.ui().set_single_highlight();
        Ok(Self {
            window,
            entries: Vec::new(),
            branch: None,
            spare: None,
            nested: false,
            pointer: (0, 0),
            switching: None,
            bounds: Rect::default(),
            open: false,
            lost_focus: false,
        })
    }

    pub fn window(&mut self) -> &mut AppWindow<'c> {
        &mut self.window
    }

    pub const fn is_open(&self) -> bool {
        self.open
    }

    pub fn owns(&self, event: &Event) -> bool {
        self.window.window().id() == event.surface || self.branch.as_ref().is_some_and(|b| b.menu.owns(event))
    }

    fn build(&mut self, items: &[MenuItem]) {
        let pictured = items.iter().any(MenuItem::has_picture);
        let ui = self.window.ui();
        ui.clear_highlight();
        ui.remove_children(ROOT);
        self.entries.clear();
        for item in items {
            let spec = Spec::new("button").row().role(Role::Button).class("menu-item");
            let (row, entry) = match item {
                MenuItem::Separator => {
                    ui.add(ROOT, Spec::new("box").class("separator"));
                    continue;
                }
                MenuItem::Submenu(menu) => {
                    let row = ui.add(ROOT, spec.disabled(menu.items.is_empty()));
                    if pictured {
                        ui.add(row, Spec::new("box").class("menu-icon"));
                    }
                    ui.add(row, Spec::label(&menu.title).grow(1));
                    ui.add(row, Spec::image(&icons::NEXT_LEVEL).class("menu-arrow"));
                    (row, Entry::Branch(menu.items.clone()))
                }
                MenuItem::Action(action) => {
                    let spec = spec.disabled(!action.enabled);
                    let row = ui.add(ROOT, if action.danger { spec.class("danger") } else { spec });
                    let icon = match action.checked {
                        Some(true) => Some(icons::CHECK),
                        Some(false) => None,
                        None => action.icon.clone(),
                    };
                    if pictured {
                        let slot = icon.map_or_else(|| Spec::new("box"), |i| Spec::image(&i));
                        ui.add(row, slot.class("menu-icon"));
                    }
                    ui.add(row, Spec::label(&action.label).grow(1));
                    if !action.hint.is_empty() {
                        ui.add(row, Spec::label(&action.hint).class("accel"));
                    }
                    (row, Entry::Command(action.command))
                }
            };
            self.entries.push((row, entry));
        }
    }

    pub fn show(&mut self, anchor: Anchor, bounds: Rect, items: &[MenuItem]) -> Result<(), WindowError> {
        self.close_branch()?;
        self.build(items);
        let (natural, height) = self.window.ui().measure_root(MAX_WIDTH);
        let width = natural.clamp(MIN_WIDTH, MAX_WIDTH);
        let (left, top) = anchor.place(width, height, bounds);
        let area = Rect::new(
            left - MARGIN as i32,
            top - MARGIN as i32,
            width + 2 * MARGIN,
            height + 2 * MARGIN,
        );
        self.window.reshape(area)?;
        self.window.show()?;
        self.bounds = bounds;
        self.nested = matches!(anchor, Anchor::Beside(_));
        self.open = true;
        self.lost_focus = false;
        Ok(())
    }

    pub fn hide(&mut self) -> Result<(), WindowError> {
        self.close_branch()?;
        if self.open {
            self.open = false;
            self.window.hide()?;
        }
        Ok(())
    }

    fn close_branch(&mut self) -> Result<(), WindowError> {
        self.switching = None;
        let Some(mut branch) = self.branch.take() else {
            return Ok(());
        };
        self.window.ui().set_checked(branch.row, false);
        self.lost_focus = false;
        let hidden = branch.menu.hide();
        self.spare = Some(branch.menu);
        hidden
    }

    fn open_branch(&mut self, row: NodeId) -> Result<(), WindowError> {
        if self.branch.as_ref().is_some_and(|b| b.row == row) {
            return Ok(());
        }
        self.close_branch()?;
        let Some((_, Entry::Branch(items))) = self.entries.iter().find(|(n, _)| *n == row) else {
            return Ok(());
        };
        let mut menu = match self.spare.take() {
            Some(spare) => spare,
            None => Box::new(PopupMenu::new(self.window.connection())?),
        };
        let anchor = self.window.on_screen(self.branch_anchor(row));
        menu.show(Anchor::Beside(anchor), self.bounds, items)?;
        self.branch = Some(Branch { row, menu });
        self.mark_branch();
        Ok(())
    }

    fn branch_anchor(&self, row: NodeId) -> Rect {
        let panel = self.window.inner();
        let frame = self.window.frame_of(row);
        let inset = self
            .entries
            .first()
            .map_or(0, |&(n, _)| self.window.frame_of(n).y - panel.y);
        Rect::new(panel.x, frame.y - inset, panel.width, frame.height)
    }

    fn enter_branch(&mut self, row: NodeId) -> Result<(), WindowError> {
        self.open_branch(row)?;
        if let Some(branch) = &mut self.branch {
            branch.menu.window.ui().key(Key::Tab, false);
            branch.menu.window.redraw_if_dirty()?;
        }
        Ok(())
    }

    fn is_branch(&self, row: NodeId) -> bool {
        self.entries
            .iter()
            .any(|(n, entry)| *n == row && matches!(entry, Entry::Branch(_)))
    }

    fn mark_branch(&mut self) {
        let Some(row) = self.branch.as_ref().map(|b| b.row) else {
            return;
        };
        let ui = self.window.ui();
        let lit = ui.highlighted().is_none_or(|n| n == row);
        if ui.is_checked(row) != lit {
            ui.set_checked(row, lit);
        }
    }

    fn hovered_row(&mut self) -> Option<NodeId> {
        let ui = self.window.ui();
        ui.hovered().and_then(|n| ui.interactive(n))
    }

    fn heads_to_branch(&self, from: (i32, i32), to: (i32, i32)) -> bool {
        let Some(branch) = &self.branch else {
            return false;
        };
        let side = (branch.menu.window.outer().x - self.window.outer().x).signum();
        let (across, along) = ((to.0 - from.0) * side, (to.1 - from.1).abs());
        across > 0 && across * AIM_SLOPE >= along
    }

    fn follow_pointer(&mut self, to: (i32, i32)) -> Result<(), WindowError> {
        let from = core::mem::replace(&mut self.pointer, to);
        let Some(row) = self.hovered_row() else {
            self.switching = None;
            return Ok(());
        };
        match &self.branch {
            Some(open) if open.row == row => {
                self.switching = None;
                Ok(())
            }
            Some(_) if self.heads_to_branch(from, to) => {
                self.switching = Some(hxrt::time::monotonic_ns() + SWITCH_DELAY_NS);
                self.window.wake_after(SWITCH_DELAY_NS);
                Ok(())
            }
            _ => self.switch_to(row),
        }
    }

    fn follow_keys(&mut self) -> Result<(), WindowError> {
        let lit = self.window.ui().highlighted();
        match &self.branch {
            Some(open) if lit.is_some_and(|row| row != open.row) => self.close_branch(),
            _ => Ok(()),
        }
    }

    fn switch_to(&mut self, row: NodeId) -> Result<(), WindowError> {
        self.close_branch()?;
        self.open_branch(row)
    }

    fn switch_branch(&mut self) -> Result<(), WindowError> {
        let Some(due) = self.switching else {
            return Ok(());
        };
        let left = due.saturating_sub(hxrt::time::monotonic_ns());
        if left > 0 {
            self.window.wake_after(left);
            return Ok(());
        }
        self.switching = None;
        match self.hovered_row() {
            Some(row) => self.switch_to(row),
            None => Ok(()),
        }
    }

    pub fn tick(&mut self) {
        self.window.tick();
        if let Err(e) = self.switch_branch() {
            hxrt::println!("nook-ui: cannot switch the submenu: {e:?}");
        }
        if let Some(branch) = &mut self.branch {
            branch.menu.tick();
        }
        self.mark_branch();
        let _ = self.window.redraw_if_dirty();
    }

    fn over_parent(&self, event: &Event) -> Option<Event> {
        let branch = self.branch.as_ref()?;
        let menu = &branch.menu.window;
        if !matches!(event.kind, MOTION | ENTER | BUTTONS)
            || event.surface != menu.window().id()
            || menu.inner().contains(event.x, event.y)
        {
            return None;
        }
        let (from, to) = (menu.outer(), self.window.outer());
        let (x, y) = (event.x + from.x - to.x, event.y + from.y - to.y);
        self.window.inner().contains(x, y).then_some(Event {
            surface: self.window.window().id(),
            x,
            y,
            ..*event
        })
    }

    fn handle_branch(&mut self, event: Event) -> Option<Choice> {
        let branch = self.branch.as_mut()?;
        match branch.menu.handle(event)? {
            Choice::Dismissed => {
                let row = branch.row;
                let _ = self.close_branch();
                self.window.ui().highlight(row);
                let _ = self.window.redraw_if_dirty();
                None
            }
            chosen => Some(chosen),
        }
    }

    pub fn handle(&mut self, event: Event) -> Option<Choice> {
        let event = match self.over_parent(&event) {
            Some(own) => {
                if let Some(branch) = &mut self.branch {
                    branch.menu.window.ui().clear_highlight();
                    let _ = branch.menu.window.redraw_if_dirty();
                }
                own
            }
            None => event,
        };
        if event.surface != self.window.window().id() {
            if matches!(event.kind, MOTION | ENTER) {
                self.switching = None;
                self.window.ui().leave();
            }
            let choice = self.handle_branch(event);
            self.mark_branch();
            let _ = self.window.redraw_if_dirty();
            return choice;
        }
        match event.kind {
            FOCUS_OUT => self.lost_focus = true,
            FOCUS_IN => self.lost_focus = false,
            _ => {}
        }
        let choice = self.respond(event);
        let followed = match event.kind {
            MOTION | ENTER => self.follow_pointer((event.x, event.y)),
            KEY => self.follow_keys(),
            LEAVE => {
                self.switching = None;
                Ok(())
            }
            _ => Ok(()),
        };
        if let Err(e) = followed {
            hxrt::println!("nook-ui: cannot switch the submenu: {e:?}");
        }
        self.mark_branch();
        let _ = self.window.redraw_if_dirty();
        choice
    }

    fn respond(&mut self, event: Event) -> Option<Choice> {
        let response = match self.window.handle(event) {
            Some(Response::Key(Key::Down)) => self.window.ui().key(Key::Tab, false),
            Some(Response::Key(Key::Up)) => self.window.ui().key(Key::Tab, true),
            Some(Response::Key(Key::Left)) if self.nested => return Some(Choice::Dismissed),
            Some(Response::Key(Key::Right)) => {
                let row = self.window.ui().focused().filter(|&n| self.is_branch(n))?;
                Some(Response::Clicked(row))
            }
            other => other,
        };
        match response? {
            Response::Clicked(row) => match self.entries.iter().find(|(n, _)| *n == row)? {
                (_, Entry::Command(command)) => Some(Choice::Chosen(*command)),
                (_, Entry::Branch(_)) => {
                    let opened = match event.kind {
                        KEY => self.enter_branch(row),
                        _ => self.open_branch(row),
                    };
                    if let Err(e) = opened {
                        hxrt::println!("nook-ui: cannot open the submenu: {e:?}");
                    }
                    None
                }
            },
            Response::Close | Response::Escaped => Some(Choice::Dismissed),
            _ => None,
        }
    }

    fn has_focus(&self) -> bool {
        self.open && (!self.lost_focus || self.branch.as_ref().is_some_and(|b| b.menu.has_focus()))
    }

    pub fn settle(&mut self) -> bool {
        if self.open && !self.has_focus() {
            let _ = self.hide();
            return true;
        }
        false
    }
}
