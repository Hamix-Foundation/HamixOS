use alloc::string::String;
use alloc::vec::Vec;

use hxdisplay::{Connection, WindowError};
use hxdraw::Rect;
use hxproto::window::LAYER_PANEL;
use hxrt::println;
use nook_ui::app::{APPLICATION_DIRS, AppWindow, applications, list_dir, load_icon};
use nook_ui::desktop::Entry;
use nook_ui::{Key, NodeId, ROOT, Response, Spec, icons};

const WIDTH: u32 = 300;
const HEIGHT: u32 = 420;
const PROMPT: &str = "Type to search";
const NOTHING: &str = "No applications found";

pub enum Choice {
    Launch(Entry),
    Leave,
    Dismiss,
}

pub struct Menu<'c> {
    pub window: AppWindow<'c>,
    search: NodeId,
    list: NodeId,
    empty: NodeId,
    leave: NodeId,
    launchers: Vec<(NodeId, Entry)>,
    query: String,
    catalog: Vec<String>,
    pub open: bool,
}

fn catalog() -> Vec<String> {
    let mut names: Vec<String> = APPLICATION_DIRS
        .iter()
        .flat_map(|dir| list_dir(dir).into_iter().map(move |n| alloc::format!("{dir}/{n}")))
        .collect();
    names.sort();
    names
}

impl<'c> Menu<'c> {
    pub fn new(
        connection: &'c Connection,
        height: u32,
        panel: u32,
        gap: i32,
        margin: u32,
    ) -> Result<Self, WindowError> {
        let outer = (
            WIDTH + 2 * margin,
            HEIGHT.min(height.saturating_sub(panel + 2 * gap as u32)) + 2 * margin,
        );
        let y = height as i32 - panel as i32 - gap - outer.1 as i32 + margin as i32;
        let area = Rect::new(gap - margin as i32, y, outer.0, outer.1);
        let mut window = AppWindow::fixed(connection, Spec::new("menu"), area, margin)?;
        let ui = window.ui();
        ui.set_single_highlight();
        let search = ui.add(ROOT, Spec::label(PROMPT).class("search").icon(&icons::SEARCH));
        let list = ui.add(ROOT, Spec::new("list").class("launchers").scroll().grow(1));
        let empty = ui.add(ROOT, Spec::label(NOTHING).class("muted").class("empty"));
        ui.set_hidden(empty, true);
        ui.add(ROOT, Spec::new("box").class("separator"));
        let leave = ui.add(ROOT, Spec::button("Leave session").icon(&icons::LEAVE));
        window.set_layer(LAYER_PANEL)?;
        window.set_appears(true);
        Ok(Self {
            window,
            search,
            list,
            empty,
            leave,
            launchers: Vec::new(),
            query: String::new(),
            catalog: Vec::new(),
            open: false,
        })
    }

    fn rebuild(&mut self) {
        let catalog = catalog();
        if catalog == self.catalog && !self.launchers.is_empty() {
            return;
        }
        self.catalog = catalog;
        let entries = applications();
        let ui = self.window.ui();
        ui.remove_children(self.list);
        self.launchers = entries
            .into_iter()
            .map(|entry| {
                let icon = load_icon(entry.icon.as_deref());
                let button = Spec::button(&entry.name).class("launcher").icon(&icon);
                (ui.add(self.list, button), entry)
            })
            .collect();
        println!("nook: {} applications in the menu", self.launchers.len());
    }

    fn filter(&mut self) {
        let shown = match self.query.is_empty() {
            true => String::from(PROMPT),
            false => self.query.clone(),
        };
        let ui = self.window.ui();
        ui.clear_highlight();
        ui.set_text(self.search, &shown);
        ui.set_scroll(self.list, 0);
        let mut any = false;
        let is_name = self.launchers.iter().any(|(_, e)| e.is_named(&self.query));
        for (id, entry) in &self.launchers {
            let visible = match is_name {
                true => entry.is_named(&self.query),
                false => entry.matches(&self.query),
            };
            any |= visible;
            ui.set_hidden(*id, !visible);
        }
        ui.set_hidden(self.empty, any);
    }

    pub fn show(&mut self) -> Result<(), WindowError> {
        self.rebuild();
        self.query.clear();
        self.filter();
        self.open = true;
        self.window.show()?;
        if let Some((first, entry)) = self.launchers.first() {
            let frame = self.window.ui().frame(*first);
            let at = self.window.on_screen(frame);
            println!(
                "nook: menu open, {} at {},{}",
                entry.name,
                at.x + at.width as i32 / 2,
                at.y + at.height as i32 / 2
            );
        }
        Ok(())
    }

    pub fn hide(&mut self) -> Result<(), WindowError> {
        self.open = false;
        self.window.hide()
    }

    fn first_visible(&mut self) -> Option<Entry> {
        let ui = self.window.ui();
        self.launchers
            .iter()
            .find(|(id, _)| !ui.is_hidden(*id))
            .map(|(_, e)| e.clone())
    }

    pub fn respond(&mut self, response: Response) -> Option<Choice> {
        match response {
            Response::Clicked(id) if id == self.leave => Some(Choice::Leave),
            Response::Clicked(id) => self
                .launchers
                .iter()
                .find(|(l, _)| *l == id)
                .map(|(_, e)| Choice::Launch(e.clone())),
            Response::Close => Some(Choice::Dismiss),
            Response::Key(Key::Enter) => self.first_visible().map(Choice::Launch),
            Response::Key(Key::Backspace) => {
                self.query.pop();
                self.filter();
                None
            }
            Response::Key(Key::Char(c)) if !c.is_control() => {
                self.query.push(c);
                self.filter();
                None
            }
            _ => None,
        }
    }
}
