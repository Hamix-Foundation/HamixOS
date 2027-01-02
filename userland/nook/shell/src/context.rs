use alloc::borrow::Cow;
use alloc::string::String;
use alloc::vec::Vec;

use hxdisplay::{Connection, WindowError};
use hxdraw::Rect;
use hxproto::window::Event;
use nook_ui::LayoutNumber;
use nook_ui::app::{Anchor, AppWindow, Choice, Menu, MenuItem, PopupMenu};
use nook_ui::icons::Icon;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Command {
    NewFolder,
    NewDocument,
    TerminalHere,
    Wallpaper,
    Settings,
    Layout(LayoutNumber),
    KeyboardSettings,
    Open(usize),
    OpenInTerminal(usize),
    Rename(usize),
    Delete(usize),
    Arrange,
    OpenSelected,
    DeleteSelected,
    Panel(PanelCommand),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PanelCommand {
    Launch,
    Pin(usize),
    PutOnDesktop,
    Start(usize),
    Shift { from: usize, to: usize },
    Choose { item: usize, choice: usize },
    Remove(usize),
    Separate(usize),
    AddItems,
    Edit,
    Leave,
    Restart,
    PowerOff,
}

pub enum Entry {
    Action {
        label: &'static str,
        icon: &'static Icon,
        command: Command,
        danger: bool,
    },
    Choice {
        label: &'static str,
        command: Command,
        is_chosen: bool,
    },
    Place {
        label: String,
        command: Command,
    },
    Branch {
        label: Cow<'static, str>,
        entries: Vec<Entry>,
    },
    Separator,
}

impl Entry {
    pub const fn action(label: &'static str, icon: &'static Icon, command: Command) -> Self {
        Self::Action {
            label,
            icon,
            command,
            danger: false,
        }
    }

    pub const fn danger(label: &'static str, icon: &'static Icon, command: Command) -> Self {
        Self::Action {
            label,
            icon,
            command,
            danger: true,
        }
    }
}

pub struct ContextMenu<'c> {
    menu: PopupMenu<'c>,
    commands: Vec<Command>,
    bounds: Rect,
}

impl<'c> ContextMenu<'c> {
    pub fn new(connection: &'c Connection, bounds: Rect) -> Result<Self, WindowError> {
        Ok(Self {
            menu: PopupMenu::new(connection)?,
            commands: Vec::new(),
            bounds,
        })
    }

    pub fn window(&mut self) -> &mut AppWindow<'c> {
        self.menu.window()
    }

    pub fn tick(&mut self) {
        self.menu.tick();
    }

    pub fn owns(&self, event: &Event) -> bool {
        self.menu.owns(event)
    }

    pub fn show(&mut self, x: i32, y: i32, entries: &[Entry]) -> Result<(), WindowError> {
        self.commands.clear();
        let items = self.items(entries);
        self.menu.show(Anchor::Point(x, y), self.bounds, &items)
    }

    pub fn is_open(&self) -> bool {
        self.menu.is_open()
    }

    pub fn set_bounds(&mut self, bounds: Rect) {
        self.bounds = bounds;
    }

    fn items(&mut self, entries: &[Entry]) -> Vec<MenuItem> {
        entries
            .iter()
            .map(|entry| match entry {
                Entry::Action {
                    label,
                    icon,
                    command,
                    danger,
                } => {
                    let item = MenuItem::action(label, self.commands.len() as u32).icon(icon);
                    self.commands.push(*command);
                    if *danger { item.danger() } else { item }
                }
                Entry::Choice {
                    label,
                    command,
                    is_chosen,
                } => {
                    let item = MenuItem::action(label, self.commands.len() as u32).checked(*is_chosen);
                    self.commands.push(*command);
                    item
                }
                Entry::Place { label, command } => {
                    self.commands.push(*command);
                    MenuItem::action(label, self.commands.len() as u32 - 1)
                }
                Entry::Branch { label, entries } => {
                    let menu = Menu::new(label);
                    MenuItem::Submenu(self.items(entries).into_iter().fold(menu, Menu::item))
                }
                Entry::Separator => MenuItem::Separator,
            })
            .collect()
    }

    pub fn hide(&mut self) -> Result<(), WindowError> {
        self.menu.hide()
    }

    pub fn handle(&mut self, event: Event) -> Result<Option<Command>, WindowError> {
        let choice = self.menu.handle(event);
        if self.menu.settle() {
            return Ok(None);
        }
        match choice {
            Some(Choice::Chosen(index)) => {
                self.hide()?;
                Ok(self.commands.get(index as usize).copied())
            }
            Some(Choice::Dismissed) => {
                self.hide()?;
                Ok(None)
            }
            None => Ok(None),
        }
    }
}
