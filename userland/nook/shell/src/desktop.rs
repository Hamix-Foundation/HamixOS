use alloc::string::String;
use alloc::vec::Vec;

use hxdisplay::{Connection, WindowError};
use hxdraw::{Color, ImageMut, Rect};
use hxproto::window::{BUTTONS, Event, LAYER_BACKGROUND};
use hxrt::println;
use nook_ui::app::{
    AppWindow, chosen_wallpaper, config_value, exists, is_directory, list_dir, load_icon, make_dir, read_bytes,
    read_file, remove_tree, rename_path, unique_path, write_file,
};
use nook_ui::desktop::{self, Entry};
use nook_ui::icons::{self, Icon};
use nook_ui::wallpaper::{self, Wallpaper};
use nook_ui::{Key, NodeId, ROOT, Response, Spec};

use crate::context::{self, Command};

const DESKTOP_DIRECTORY: &str = "Desktop";
const FALLBACK_HOME: &str = "/root";
const DESKTOP_SUFFIX: &str = ".desktop";
const TILE_HEIGHT: u32 = 96;
const EDGE: u32 = 12;
const LEFT_BUTTON: u32 = 1;
const SEEDED: [(&str, &str); 3] = [
    ("Terminal.desktop", "/usr/share/applications/nook-terminal.desktop"),
    ("Notepad.desktop", "/usr/share/applications/nook-notepad.desktop"),
    ("Settings.desktop", "/usr/share/applications/nook-settings.desktop"),
];
const TERMINAL: &str = "/bin/nook-terminal";
const FILES: &str = "/bin/nook-files";
const NOTEPAD: &str = "/bin/nook-notepad";
const SETTINGS: &str = "/bin/nook-settings";
const WALLPAPER_PAGE: &str = "wallpaper";
const KEYBOARD_PAGE: &str = "keyboard";

pub enum Request {
    Launch(Entry),
    Run(Vec<String>, Option<String>),
}

enum Kind {
    Launcher(Entry),
    Folder,
    File,
}

struct Item {
    name: String,
    path: String,
    kind: Kind,
    tile: NodeId,
    label: NodeId,
}

struct Renaming {
    item: usize,
    editor: NodeId,
}

pub struct Desktop<'c> {
    pub window: AppWindow<'c>,
    directory: String,
    listing: Vec<String>,
    items: Vec<Item>,
    selected: Option<usize>,
    renaming: Option<Renaming>,
    rows: usize,
    wallpaper: Wallpaper,
    icons_shown: bool,
    size: (u32, u32),
}

fn render_wallpaper(width: u32, height: u32, wallpaper: Wallpaper) -> Vec<u32> {
    let mut pixels = alloc::vec![Color::BLACK.0; width as usize * height as usize];
    if let Ok(mut image) = ImageMut::new(&mut pixels, width, height, width as usize) {
        wallpaper::paint(&mut image, wallpaper);
    }
    pixels
}

fn icons_wanted() -> bool {
    config_value("desktop-icons").is_none_or(|v| v != "no")
}

fn seed(directory: &str) {
    if exists(directory) {
        return;
    }
    if make_dir(directory).is_err() {
        println!("nook: cannot create {directory}");
        return;
    }
    for (name, source) in SEEDED {
        if let Some(bytes) = read_bytes(source) {
            let _ = write_file(&alloc::format!("{directory}/{name}"), &bytes);
        }
    }
}

fn classify(path: &str, name: &str) -> Kind {
    if is_directory(path) {
        return Kind::Folder;
    }
    let launcher = name
        .strip_suffix(DESKTOP_SUFFIX)
        .and_then(|id| desktop::parse(id, &read_file(path)?).ok());
    match launcher {
        Some(entry) => Kind::Launcher(entry),
        None => Kind::File,
    }
}

const fn rank(kind: &Kind) -> u8 {
    match kind {
        Kind::Launcher(_) => 0,
        Kind::Folder => 1,
        Kind::File => 2,
    }
}

impl<'c> Desktop<'c> {
    pub fn new(
        connection: &'c Connection,
        width: u32,
        height: u32,
        panel: u32,
        home: Option<String>,
    ) -> Result<Self, WindowError> {
        let area = Rect::new(0, 0, width, height);
        let mut window = AppWindow::fixed(connection, Spec::new("desktop").row(), area, 0)?;
        window.set_layer(LAYER_BACKGROUND)?;
        let wallpaper = chosen_wallpaper();
        window.set_underlay(render_wallpaper(width, height, wallpaper));
        window.ui().mark_dirty();
        let home = home.unwrap_or_else(|| String::from(FALLBACK_HOME));
        let directory = alloc::format!("{}/{DESKTOP_DIRECTORY}", home.trim_end_matches('/'));
        seed(&directory);
        let usable = height.saturating_sub(panel + 2 * EDGE);
        let mut desktop = Self {
            window,
            directory,
            listing: Vec::new(),
            items: Vec::new(),
            selected: None,
            renaming: None,
            rows: (usable / TILE_HEIGHT).max(1) as usize,
            wallpaper,
            icons_shown: icons_wanted(),
            size: (width, height),
        };
        desktop.refresh(true);
        desktop.window.show()?;
        Ok(desktop)
    }

    pub fn directory(&self) -> &str {
        &self.directory
    }

    pub fn reconfigure(&mut self) {
        let wallpaper = chosen_wallpaper();
        if wallpaper != self.wallpaper {
            self.wallpaper = wallpaper;
            self.window
                .set_underlay(render_wallpaper(self.size.0, self.size.1, wallpaper));
            self.window.ui().mark_dirty();
            println!("nook: wallpaper {}", wallpaper.name());
        }
        let shown = icons_wanted();
        if shown != self.icons_shown {
            self.icons_shown = shown;
            self.refresh(true);
        }
    }

    pub fn refresh(&mut self, force: bool) {
        if self.renaming.is_some() {
            return;
        }
        let mut listing = match self.icons_shown {
            true => list_dir(&self.directory),
            false => Vec::new(),
        };
        listing.sort();
        if !force && listing == self.listing {
            return;
        }
        self.listing = listing;
        self.rebuild();
    }

    fn rebuild(&mut self) {
        let mut found: Vec<(String, String, Kind)> = self
            .listing
            .iter()
            .filter(|n| !n.starts_with('.'))
            .map(|n| {
                let path = alloc::format!("{}/{n}", self.directory);
                let kind = classify(&path, n);
                (n.clone(), path, kind)
            })
            .collect();
        found.sort_by(|a, b| {
            rank(&a.2)
                .cmp(&rank(&b.2))
                .then_with(|| a.0.to_lowercase().cmp(&b.0.to_lowercase()))
        });
        let selected = self.selected.and_then(|i| self.items.get(i)).map(|i| i.path.clone());
        let ui = self.window.ui();
        ui.remove_children(ROOT);
        self.items.clear();
        let mut column = None;
        for (index, (name, path, kind)) in found.into_iter().enumerate() {
            if index % self.rows == 0 {
                column = Some(ui.add(ROOT, Spec::new("box").class("icon-column")));
            }
            let Some(column) = column else { continue };
            let (shown, icon): (String, Icon) = match &kind {
                Kind::Launcher(e) => (e.name.clone(), load_icon(e.icon.as_deref())),
                Kind::Folder => (name.clone(), icons::FOLDER),
                Kind::File => (name.clone(), icons::DOCUMENT),
            };
            let tile = Spec::new("tile").role(nook_ui::Role::Item);
            let tile = match &kind {
                Kind::Folder => tile.class("folder"),
                _ => tile,
            };
            let tile = ui.add(column, tile);
            ui.add(tile, Spec::image(&icon));
            let label = ui.add(tile, Spec::label(&shown).wrap());
            self.items.push(Item {
                name,
                path,
                kind,
                tile,
                label,
            });
        }
        self.selected = selected.and_then(|p| self.items.iter().position(|i| i.path == p));
        self.show_selection();
        println!("nook: {} items on the desktop", self.items.len());
    }

    fn show_selection(&mut self) {
        let tiles: Vec<NodeId> = self.items.iter().map(|i| i.tile).collect();
        for (i, tile) in tiles.into_iter().enumerate() {
            self.window.ui().set_checked(tile, self.selected == Some(i));
        }
    }

    fn select(&mut self, item: Option<usize>) {
        if self.selected != item {
            self.selected = item;
            self.show_selection();
        }
    }

    fn item_of(&self, node: NodeId) -> Option<usize> {
        self.items.iter().position(|i| i.tile == node)
    }

    pub fn tile_centre(&self, name: &str) -> Option<(i32, i32)> {
        let item = self.items.iter().find(|i| i.name == name)?;
        let f = self.window.on_screen(self.window_frame(item.tile));
        Some((f.x + f.width as i32 / 2, f.y + f.height as i32 / 2))
    }

    fn window_frame(&self, node: NodeId) -> Rect {
        self.window.frame_of(node)
    }

    pub fn open(&mut self, index: usize) -> Option<Request> {
        let item = self.items.get(index)?;
        Some(match &item.kind {
            Kind::Launcher(entry) => Request::Launch(entry.clone()),
            Kind::Folder => Request::Run(alloc::vec![String::from(FILES), item.path.clone()], None),
            Kind::File => Request::Run(alloc::vec![String::from(NOTEPAD), item.path.clone()], None),
        })
    }

    pub fn menu_for(&self, index: Option<usize>) -> Vec<context::Entry> {
        use context::Entry as E;
        match index.and_then(|i| self.items.get(i).map(|item| (i, item))) {
            Some((i, item)) => {
                let mut entries = alloc::vec![E::action("Open", &icons::OPEN, Command::Open(i))];
                if matches!(item.kind, Kind::Folder) {
                    entries.push(E::action(
                        "Open in Terminal",
                        &icons::TERMINAL,
                        Command::OpenInTerminal(i),
                    ));
                }
                entries.push(E::Separator);
                entries.push(E::action("Rename", &icons::RENAME, Command::Rename(i)));
                entries.push(E::danger("Delete", &icons::DELETE, Command::Delete(i)));
                entries
            }
            None => alloc::vec![
                E::action("New Folder", &icons::FOLDER_NEW, Command::NewFolder),
                E::action("New Document", &icons::NEW, Command::NewDocument),
                E::Separator,
                E::action("Open Terminal Here", &icons::TERMINAL, Command::TerminalHere),
                E::Separator,
                E::action("Change Wallpaper…", &icons::WALLPAPER, Command::Wallpaper),
                E::action("Settings", &icons::SETTINGS, Command::Settings),
            ],
        }
    }

    pub fn perform(&mut self, command: Command) -> Option<Request> {
        match command {
            Command::Open(i) => self.open(i),
            Command::OpenInTerminal(i) => {
                let path = self.items.get(i)?.path.clone();
                Some(Request::Run(alloc::vec![String::from(TERMINAL)], Some(path)))
            }
            Command::TerminalHere => Some(Request::Run(
                alloc::vec![String::from(TERMINAL)],
                Some(self.directory.clone()),
            )),
            Command::Wallpaper => Some(Request::Run(
                alloc::vec![String::from(SETTINGS), String::from(WALLPAPER_PAGE)],
                None,
            )),
            Command::Layout(_) => None,
            Command::KeyboardSettings => Some(Request::Run(
                alloc::vec![String::from(SETTINGS), String::from(KEYBOARD_PAGE)],
                None,
            )),
            Command::Settings => Some(Request::Run(alloc::vec![String::from(SETTINGS)], None)),
            Command::NewFolder => {
                let path = unique_path(&self.directory, "New Folder", "");
                match make_dir(&path) {
                    Ok(()) => self.created(&path),
                    Err(e) => println!("nook: cannot create {path}: {e:?}"),
                }
                None
            }
            Command::NewDocument => {
                let path = unique_path(&self.directory, "New Document", ".txt");
                match write_file(&path, b"") {
                    Ok(()) => self.created(&path),
                    Err(e) => println!("nook: cannot create {path}: {e:?}"),
                }
                None
            }
            Command::Rename(i) => {
                self.start_rename(i);
                None
            }
            Command::Delete(i) => {
                let path = self.items.get(i)?.path.clone();
                match remove_tree(&path) {
                    Ok(()) => println!("nook: deleted {path}"),
                    Err(e) => println!("nook: cannot delete {path}: {e:?}"),
                }
                self.selected = None;
                self.refresh(true);
                None
            }
        }
    }

    fn created(&mut self, path: &str) {
        println!("nook: created {path}");
        self.refresh(true);
        if let Some(i) = self.items.iter().position(|item| item.path == path) {
            self.start_rename(i);
        }
    }

    fn start_rename(&mut self, index: usize) {
        self.finish_rename(false);
        let Some(item) = self.items.get(index) else {
            return;
        };
        let (tile, label, name) = (item.tile, item.label, item.name.clone());
        let ui = self.window.ui();
        ui.set_hidden(label, true);
        let editor = ui.add(tile, Spec::editor(&name).class("rename"));
        ui.focus(editor);
        self.select(Some(index));
        self.renaming = Some(Renaming { item: index, editor });
    }

    fn finish_rename(&mut self, commit: bool) {
        let Some(renaming) = self.renaming.take() else {
            return;
        };
        let typed = String::from(self.window.ui().text(renaming.editor));
        let wanted = typed.split('\n').next().unwrap_or("").trim();
        let Some(item) = self.items.get(renaming.item) else {
            self.refresh(true);
            return;
        };
        let valid = !wanted.is_empty() && !wanted.contains('/') && wanted != item.name;
        if commit && valid {
            let target = alloc::format!("{}/{wanted}", self.directory);
            match exists(&target) {
                true => println!("nook: {target} already exists"),
                false => match rename_path(&item.path, &target) {
                    Ok(()) => println!("nook: renamed {} to {wanted}", item.name),
                    Err(e) => println!("nook: cannot rename {}: {e:?}", item.path),
                },
            }
        }
        self.refresh(true);
    }

    pub fn handle(&mut self, event: Event) -> Option<Outcome> {
        if event.kind == BUTTONS && event.value & LEFT_BUTTON != 0 {
            let ui = self.window.ui();
            let on_item = ui.node_at(event.x, event.y).and_then(|n| ui.interactive(n)).is_some();
            let on_editor = self
                .renaming
                .as_ref()
                .is_some_and(|r| ui.node_at(event.x, event.y).is_some_and(|n| ui.contains(r.editor, n)));
            if !on_editor && self.renaming.is_some() {
                self.finish_rename(true);
            }
            if !on_item && !on_editor {
                self.select(None);
            }
        }
        let response = self.window.handle(event)?;
        match response {
            Response::Selected(node) => {
                self.select(self.item_of(node));
                None
            }
            Response::Activated(node) => {
                let index = self.item_of(node)?;
                self.select(Some(index));
                self.open(index).map(Outcome::Request)
            }
            Response::Secondary(node, x, y) => {
                let index = node.and_then(|n| self.item_of(n));
                self.select(index);
                let at = self.window.on_screen(Rect::new(x, y, 0, 0));
                Some(Outcome::Menu(self.menu_for(index), at.x, at.y))
            }
            Response::Changed(editor) if self.renaming.as_ref().is_some_and(|r| r.editor == editor) => {
                if self.window.ui().text(editor).contains('\n') {
                    self.finish_rename(true);
                }
                None
            }
            Response::Close => {
                self.finish_rename(false);
                None
            }
            Response::Key(Key::Enter) => self.selected.and_then(|i| self.open(i)).map(Outcome::Request),
            Response::Key(Key::Delete) => self.selected.map(|i| Outcome::Command(Command::Delete(i))),
            _ => None,
        }
    }
}

pub enum Outcome {
    Request(Request),
    Menu(Vec<context::Entry>, i32, i32),
    Command(Command),
}
