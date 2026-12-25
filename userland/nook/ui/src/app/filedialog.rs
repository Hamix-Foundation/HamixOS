use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec::Vec;

use hxdisplay::{Connection, WindowError};
use hxdraw::Rect;
use hxproto::window::Event;

use super::files::{home_directory, is_directory, list_dir};
use super::window::{AppWindow, Frame};
use crate::icons;
use crate::{NodeId, Response, Spec};

const WIDTH: u32 = 640;
const HEIGHT: u32 = 430;
const MARGIN: u32 = 24;
const ROOT: &str = "/";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FileMode {
    Open,
    Save,
    Folder,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FileChoice {
    Chosen(String),
    Cancelled,
}

struct Shown {
    node: NodeId,
    name: String,
    folder: bool,
}

pub struct FileDialog<'c> {
    window: AppWindow<'c>,
    mode: FileMode,
    directory: String,
    shown: Vec<Shown>,
    places: Vec<(NodeId, String)>,
    location: NodeId,
    list: NodeId,
    name: Option<NodeId>,
    up: NodeId,
    accept: NodeId,
    cancel: NodeId,
}

pub fn join(directory: &str, name: &str) -> String {
    match directory.ends_with('/') {
        true => format!("{directory}{name}"),
        false => format!("{directory}/{name}"),
    }
}

pub fn parent_of(path: &str) -> String {
    let trimmed = path.trim_end_matches('/');
    match trimmed.rfind('/') {
        Some(0) | None => String::from(ROOT),
        Some(at) => String::from(&trimmed[..at]),
    }
}

pub fn sorted_entries(directory: &str, hidden: bool) -> Vec<(String, bool)> {
    let mut entries: Vec<(String, bool)> = list_dir(directory)
        .into_iter()
        .filter(|n| hidden || !n.starts_with('.'))
        .map(|n| {
            let folder = is_directory(&join(directory, &n));
            (n, folder)
        })
        .collect();
    entries.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.to_lowercase().cmp(&b.0.to_lowercase())));
    entries
}

pub fn places(home: Option<&str>) -> Vec<(&'static str, String)> {
    let mut found = Vec::new();
    if let Some(home) = home {
        found.push(("Home", String::from(home)));
        let desktop = join(home, "Desktop");
        if is_directory(&desktop) {
            found.push(("Desktop", desktop));
        }
    }
    found.push(("Computer", String::from(ROOT)));
    found.push(("Temporary", String::from("/tmp")));
    found
}

impl<'c> FileDialog<'c> {
    pub fn open(
        connection: &'c Connection,
        mode: FileMode,
        title: &str,
        start: &str,
        suggested: &str,
    ) -> Result<Self, WindowError> {
        let frame = Frame {
            class: "filedialog",
            title: Some(title),
            width: WIDTH,
            height: HEIGHT,
            margin: MARGIN,
            resizable: true,
        };
        let mut window = AppWindow::open(connection, frame)?;
        window.make_transient();
        let content = window.content();
        let ui = window.ui();
        let toolbar = ui.add_toolbar(content);
        let up = ui.add_tool(toolbar, &icons::UP, "Parent folder");
        let location = ui.add(toolbar, Spec::label("").class("location").grow(1));
        let body = ui.add(content, Spec::new("box").row().grow(1).class("filedialog-body"));
        let side = ui.add(body, Spec::new("list").class("places"));
        let home = home_directory();
        let places = places(home.as_deref())
            .into_iter()
            .map(|(label, path)| {
                let icon = match label {
                    "Home" => &icons::HOME,
                    "Desktop" => &icons::DESKTOP,
                    _ => &icons::FOLDER,
                };
                (ui.add(side, Spec::item(label).icon(icon).class("side-item")), path)
            })
            .collect();
        let list = ui.add(body, Spec::new("list").scroll().grow(1).class("files"));
        let footer = ui.add(content, Spec::new("box").row().class("dialog-buttons"));
        let name = match mode {
            FileMode::Save => {
                ui.add(footer, Spec::label("Name").class("field-label"));
                Some(ui.add(footer, Spec::entry(suggested).single_line().grow(1)))
            }
            _ => {
                ui.add(footer, Spec::new("box").grow(1));
                None
            }
        };
        let cancel = ui.add(footer, Spec::button("Cancel"));
        let verb = match mode {
            FileMode::Open => "Open",
            FileMode::Save => "Save",
            FileMode::Folder => "Choose",
        };
        let accept = ui.add(footer, Spec::button(verb).class("primary"));
        if let Some(entry) = name {
            ui.focus(entry);
        }
        let mut dialog = Self {
            window,
            mode,
            directory: String::new(),
            shown: Vec::new(),
            places,
            location,
            list,
            name,
            up,
            accept,
            cancel,
        };
        let start = match is_directory(start) {
            true => String::from(start),
            false => home.unwrap_or_else(|| String::from(ROOT)),
        };
        dialog.enter(&start);
        Ok(dialog)
    }

    pub fn place_over(&mut self, parent: Rect) -> Result<(), WindowError> {
        let size = self.window.outer();
        let x = parent.x + (parent.width as i32 - size.width as i32) / 2;
        let y = parent.y + (parent.height as i32 - size.height as i32) / 2;
        self.window.reshape(Rect::new(x, y.max(0), size.width, size.height))?;
        self.window.show()
    }

    pub fn window(&mut self) -> &mut AppWindow<'c> {
        &mut self.window
    }

    pub fn window_ref(&self) -> &AppWindow<'c> {
        &self.window
    }

    pub fn directory(&self) -> &str {
        &self.directory
    }

    pub fn owns(&self, event: &Event) -> bool {
        self.window.owns(event)
    }

    fn enter(&mut self, directory: &str) {
        self.directory = String::from(directory);
        let entries = sorted_entries(directory, false);
        let ui = self.window.ui();
        ui.set_text(self.location, directory);
        ui.remove_children(self.list);
        self.shown = entries
            .into_iter()
            .filter(|(_, folder)| *folder || self.mode != FileMode::Folder)
            .map(|(name, folder)| {
                let icon = if folder { &icons::FOLDER } else { &icons::DOCUMENT };
                let spec = Spec::item(&name).icon(icon).class("file");
                let spec = if folder { spec.class("folder") } else { spec };
                let node = ui.add(self.list, spec);
                Shown { node, name, folder }
            })
            .collect();
        if self.shown.is_empty() {
            ui.add(self.list, Spec::label("This folder is empty").class("hint"));
        }
        ui.set_disabled(self.up, directory == ROOT);
    }

    fn selected(&mut self) -> Option<(String, bool)> {
        let ui = self.window.ui();
        self.shown
            .iter()
            .find(|s| ui.is_checked(s.node))
            .map(|s| (s.name.clone(), s.folder))
    }

    fn typed_name(&mut self) -> Option<String> {
        let entry = self.name?;
        let text = self.window.ui().text(entry).trim().to_string();
        (!text.is_empty() && !text.contains('/')).then_some(text)
    }

    fn accept(&mut self) -> Option<FileChoice> {
        let picked = self.selected();
        match (self.mode, picked) {
            (FileMode::Save, Some((name, true))) if self.typed_name().is_none() => {
                self.enter(&join(&self.directory.clone(), &name));
                None
            }
            (FileMode::Save, _) => self
                .typed_name()
                .map(|name| FileChoice::Chosen(join(&self.directory, &name))),
            (FileMode::Open, Some((name, true))) => {
                self.enter(&join(&self.directory.clone(), &name));
                None
            }
            (FileMode::Open, Some((name, false))) => Some(FileChoice::Chosen(join(&self.directory, &name))),
            (FileMode::Open, None) => None,
            (FileMode::Folder, Some((name, _))) => Some(FileChoice::Chosen(join(&self.directory, &name))),
            (FileMode::Folder, None) => Some(FileChoice::Chosen(self.directory.clone())),
        }
    }

    fn activate(&mut self, node: NodeId) -> Option<FileChoice> {
        let shown = self.shown.iter().find(|s| s.node == node)?;
        let path = join(&self.directory, &shown.name);
        match (shown.folder, self.mode) {
            (true, _) => {
                self.enter(&path);
                None
            }
            (false, FileMode::Save) => {
                let name = shown.name.clone();
                if let Some(entry) = self.name {
                    self.window.ui().set_text(entry, &name);
                }
                Some(FileChoice::Chosen(path))
            }
            (false, _) => Some(FileChoice::Chosen(path)),
        }
    }

    fn respond(&mut self, response: Response) -> Option<FileChoice> {
        match response {
            Response::Close => Some(FileChoice::Cancelled),
            Response::Clicked(id) if id == self.cancel => Some(FileChoice::Cancelled),
            Response::Clicked(id) if id == self.accept => self.accept(),
            Response::Clicked(id) if id == self.up => {
                let parent = parent_of(&self.directory);
                self.enter(&parent);
                None
            }
            Response::Selected(id) => {
                if let Some(path) = self.places.iter().find(|(node, _)| *node == id).map(|(_, p)| p.clone()) {
                    self.enter(&path);
                    return None;
                }
                let file = self
                    .shown
                    .iter()
                    .find(|s| s.node == id && !s.folder)
                    .map(|s| s.name.clone());
                if let (Some(name), Some(entry), FileMode::Save) = (file, self.name, self.mode) {
                    self.window.ui().set_text(entry, &name);
                }
                None
            }
            Response::Activated(id) if Some(id) == self.name => self.accept(),
            Response::Activated(id) => self.activate(id),
            _ => None,
        }
    }

    pub fn handle(&mut self, event: Event) -> Option<FileChoice> {
        let response = self.window.handle(event);
        let choice = response.and_then(|r| self.respond(r));
        let _ = self.window.redraw_if_dirty();
        choice
    }

    pub fn close(mut self) {
        let _ = self.window.hide();
    }
}
