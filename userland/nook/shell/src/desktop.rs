use alloc::string::String;
use alloc::vec::Vec;

use hxdisplay::{Connection, WindowError};
use hxdraw::Rect;
use hxproto::window::{
    BUTTONS, DRAG_AWAY, DRAG_DONE, DRAG_LEAVE, DRAG_OVER, DROP, Event, KEY, LAYER_BACKGROUND, LAYER_OVERLAY, MOTION,
};
use hxrt::println;
use nook_ui::app::{
    APPLICATION_DIRS, AppWindow, bring, chosen_wallpaper, config_value, exists, icon_places, is_directory, list_dir,
    load_icon, make_dir, read_bytes, read_file, remove_tree, rename_path, save_icon_places, unique_path,
    wallpaper_pixels, write_file,
};
use nook_ui::desktop::{self, Entry};
use nook_ui::icons::{self, Icon};
use nook_ui::parcel::{can_enter, pack, unpack};
use nook_ui::places::{Cell, Grid, Places, neighbour};
use nook_ui::wallpaper::Wallpaper;
use nook_ui::{Key, NodeId, ROOT, Response, Role, Spec, Ui};

use crate::context::{self, Command};

const DESKTOP_DIRECTORY: &str = "Desktop";
const FALLBACK_HOME: &str = "/root";
const DESKTOP_SUFFIX: &str = ".desktop";
const PITCH: (u32, u32) = (110, 96);
const TILE: (u32, u32) = (104, 90);
const CORNER: (u32, u32) = (12, 14);
const LEFT_BUTTON: u32 = 1;
const RIGHT_BUTTON: u32 = 2;
const ESCAPE: u16 = 1;
const PULL: i32 = 6;
const SELECT_ALL: char = 'a';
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
    shown: String,
    icon: Icon,
    tile: NodeId,
    label: NodeId,
}

struct Press {
    at: (i32, i32),
    item: Option<usize>,
}

enum Drag {
    Icons { from: (i32, i32), over: Option<usize> },
    Band { from: (i32, i32), before: Vec<usize> },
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
    cells: Vec<Cell>,
    places: Places,
    usable: Rect,
    selected: Vec<usize>,
    renaming: Option<Renaming>,
    press: Option<Press>,
    drag: Option<Drag>,
    is_away: bool,
    incoming: Option<usize>,
    ghost: AppWindow<'c>,
    pointed: Option<Cell>,
    wallpaper: Wallpaper,
    icons_shown: bool,
    size: (u32, u32),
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

fn add_tile(ui: &mut Ui, column: NodeId, kind: &Kind, icon: &Icon, name: &str) -> (NodeId, NodeId) {
    let tile = Spec::new("tile").role(Role::Item);
    let tile = match kind {
        Kind::Folder => tile.class("folder"),
        _ => tile,
    };
    let tile = ui.add(column, tile);
    ui.add(tile, Spec::image(icon));
    (tile, ui.add(tile, Spec::label(name).wrap()))
}

fn add_gap(ui: &mut Ui, column: NodeId) {
    ui.add(column, Spec::new("box").height(TILE.1));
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
        (width, height): (u32, u32),
        usable: Rect,
        home: Option<String>,
    ) -> Result<Self, WindowError> {
        let area = Rect::new(0, 0, width, height);
        let mut window = AppWindow::fixed(connection, Spec::new("desktop").row(), area, 0)?;
        window.set_layer(LAYER_BACKGROUND)?;
        let wallpaper = chosen_wallpaper();
        window.set_underlay(wallpaper_pixels(wallpaper, width, height));
        window.ui().mark_dirty();
        let home = home.unwrap_or_else(|| String::from(FALLBACK_HOME));
        let directory = alloc::format!("{}/{DESKTOP_DIRECTORY}", home.trim_end_matches('/'));
        seed(&directory);
        let mut ghost = AppWindow::fixed(connection, Spec::new("icons").row(), Rect::sized(TILE.0, TILE.1), 0)?;
        ghost.set_layer(LAYER_OVERLAY)?;
        let mut desktop = Self {
            window,
            directory,
            listing: Vec::new(),
            items: Vec::new(),
            cells: Vec::new(),
            places: icon_places(),
            usable,
            selected: Vec::new(),
            renaming: None,
            press: None,
            drag: None,
            is_away: false,
            incoming: None,
            ghost,
            pointed: None,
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
                .set_underlay(wallpaper_pixels(wallpaper, self.size.0, self.size.1));
            self.window.ui().mark_dirty();
            println!("nook: wallpaper {}", wallpaper.id);
        }
        let shown = icons_wanted();
        if shown != self.icons_shown {
            self.icons_shown = shown;
            self.refresh(true);
        }
    }

    pub fn settle(&mut self, size: (u32, u32), usable: Rect) -> Result<(), WindowError> {
        self.usable = usable;
        if size != self.size {
            self.press = None;
            self.drag = None;
            self.ghost.hide()?;
            self.window
                .set_underlay(wallpaper_pixels(self.wallpaper, size.0, size.1));
            self.window.reshape(Rect::sized(size.0, size.1))?;
            self.size = size;
        }
        self.refresh(true);
        Ok(())
    }

    pub const fn ghost(&mut self) -> &mut AppWindow<'c> {
        &mut self.ghost
    }

    pub fn refresh(&mut self, force: bool) {
        if self.renaming.is_some() || self.press.is_some() {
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
        let selected: Vec<String> = self.chosen_paths();
        self.items = found
            .into_iter()
            .map(|(name, path, kind)| {
                let (shown, icon) = match &kind {
                    Kind::Launcher(e) => (e.name.clone(), load_icon(e.icon.as_deref())),
                    Kind::Folder => (name.clone(), icons::FOLDER),
                    Kind::File => (name.clone(), icons::DOCUMENT),
                };
                Item {
                    name,
                    path,
                    kind,
                    shown,
                    icon,
                    tile: NodeId::NONE,
                    label: NodeId::NONE,
                }
            })
            .collect();
        let names: Vec<&str> = self.items.iter().map(|item| item.name.as_str()).collect();
        self.cells = self.grid().settle(&names, &self.places);
        self.lay_out();
        self.selected = (0..self.items.len())
            .filter(|&index| selected.contains(&self.items[index].path))
            .collect();
        self.show_selection();
        println!("nook: {} items on the desktop", self.items.len());
    }

    fn grid(&self) -> Grid {
        let gaps = (PITCH.0 - TILE.0, PITCH.1 - TILE.1);
        let room = (
            (self.usable.width + gaps.0).saturating_sub(2 * CORNER.0),
            (self.usable.height + gaps.1).saturating_sub(2 * CORNER.1),
        );
        Grid::fitting(room, PITCH)
    }

    const fn cell_area(&self, cell: Cell) -> Rect {
        Rect::new(
            self.usable.x + (CORNER.0 + cell.column * PITCH.0) as i32,
            self.usable.y + (CORNER.1 + cell.row * PITCH.1) as i32,
            TILE.0,
            TILE.1,
        )
    }

    fn lay_out(&mut self) {
        let mut order: Vec<usize> = (0..self.items.len()).collect();
        order.sort_by_key(|&index| self.cells[index]);
        let (beside, head) = (self.usable.x as u32, self.usable.y as u32);
        let ui = self.window.ui();
        ui.remove_children(ROOT);
        if beside > 0 {
            ui.add(ROOT, Spec::new("box").width(beside.saturating_sub(PITCH.0 - TILE.0)));
        }
        let mut order = order.into_iter().peekable();
        let last = self.cells.iter().map(|cell| cell.column).max();
        for column in 0..last.map_or(0, |last| last + 1) {
            let node = ui.add(ROOT, Spec::new("box").class("icon-column"));
            if head > 0 {
                ui.add(node, Spec::new("box").height(head.saturating_sub(PITCH.1 - TILE.1)));
            }
            let mut row = 0;
            while let Some(index) = order.next_if(|&index| self.cells[index].column == column) {
                for _ in row..self.cells[index].row {
                    add_gap(ui, node);
                }
                row = self.cells[index].row + 1;
                let item = &mut self.items[index];
                (item.tile, item.label) = add_tile(ui, node, &item.kind, &item.icon, &item.shown);
            }
        }
    }

    fn keep_places(&mut self) {
        for (item, &cell) in self.items.iter().zip(&self.cells) {
            self.places.put(&item.name, cell);
        }
        self.save_places();
    }

    fn save_places(&self) {
        if let Err(e) = save_icon_places(&self.places) {
            println!("nook: cannot save the places of the icons: {e:?}");
        }
    }

    fn chosen_paths(&self) -> Vec<String> {
        let chosen = self.selected.iter().filter_map(|&index| self.items.get(index));
        chosen.map(|item| item.path.clone()).collect()
    }

    fn show_selection(&mut self) {
        let ui = self.window.ui();
        for (index, item) in self.items.iter().enumerate() {
            let is_chosen = self.selected.contains(&index);
            if ui.is_checked(item.tile) != is_chosen {
                ui.set_checked(item.tile, is_chosen);
            }
        }
    }

    fn select(&mut self, item: Option<usize>) {
        self.selected = item.into_iter().collect();
        self.show_selection();
    }

    fn toggle(&mut self, item: usize) {
        match self.selected.iter().position(|&own| own == item) {
            Some(at) => {
                self.selected.remove(at);
            }
            None => self.selected.push(item),
        }
        self.show_selection();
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
            Some(_) if self.selected.len() > 1 => alloc::vec![
                E::action("Open", &icons::OPEN, Command::OpenSelected),
                E::Separator,
                E::danger("Delete", &icons::DELETE, Command::DeleteSelected),
            ],
            Some((i, item)) => {
                let mut entries = alloc::vec![E::action("Open", &icons::OPEN, Command::Open(i))];
                if matches!(item.kind, Kind::Folder) {
                    entries.push(E::action(
                        "Open in Terminal",
                        &icons::COMMAND_LINE,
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
                E::action("Open Terminal Here", &icons::COMMAND_LINE, Command::TerminalHere),
                E::action("Arrange Icons", &icons::APPLICATIONS, Command::Arrange),
                E::Separator,
                E::action("Change Wallpaper…", &icons::WALLPAPER, Command::Wallpaper),
                E::action("Settings", &icons::PREFERENCES, Command::Settings),
            ],
        }
    }

    fn delete(&mut self, paths: &[String]) {
        for path in paths {
            match remove_tree(path) {
                Ok(()) => println!("nook: deleted {path}"),
                Err(e) => println!("nook: cannot delete {path}: {e:?}"),
            }
        }
        self.selected.clear();
        self.refresh(true);
    }

    pub fn perform(&mut self, command: Command) -> Vec<Request> {
        if command == Command::OpenSelected {
            let chosen = core::mem::take(&mut self.selected);
            let requests = chosen.iter().filter_map(|&index| self.open(index)).collect();
            self.selected = chosen;
            return requests;
        }
        self.perform_one(command).into_iter().collect()
    }

    fn perform_one(&mut self, command: Command) -> Option<Request> {
        match command {
            Command::Arrange => {
                self.places.clear();
                self.save_places();
                self.refresh(true);
                println!("nook: icons arranged");
                None
            }
            Command::DeleteSelected => {
                self.delete(&self.chosen_paths());
                None
            }
            Command::Panel(_) | Command::OpenSelected => None,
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
                self.delete(&[path]);
                None
            }
        }
    }

    fn created(&mut self, path: &str) {
        println!("nook: created {path}");
        if let Some(cell) = self.pointed.take().filter(|_| !self.places.is_empty()) {
            let name = path.rsplit('/').next().unwrap_or(path);
            self.places.put(name, cell);
            self.save_places();
        }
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
                    Ok(()) => {
                        println!("nook: renamed {} to {wanted}", item.name);
                        self.places.rename(&item.name, wanted);
                        self.save_places();
                    }
                    Err(e) => println!("nook: cannot rename {}: {e:?}", item.path),
                },
            }
        }
        self.refresh(true);
    }

    fn item_under(&mut self, x: i32, y: i32) -> Option<usize> {
        let ui = self.window.ui();
        let tile = ui.node_at(x, y).and_then(|node| ui.interactive(node))?;
        self.item_of(tile)
    }

    fn folder_under(&mut self, x: i32, y: i32) -> Option<usize> {
        self.item_under(x, y)
            .filter(|&index| matches!(self.items[index].kind, Kind::Folder))
    }

    fn cell_under(&self, x: i32, y: i32) -> Cell {
        let along = |at: i32, start: i32, corner: u32, pitch: u32| {
            u32::try_from(at - start - corner as i32).unwrap_or(0) / pitch
        };
        Cell::new(
            along(x, self.usable.x, CORNER.0, PITCH.0),
            along(y, self.usable.y, CORNER.1, PITCH.1),
        )
    }

    fn begin_drag(&mut self, press: &Press) {
        let Some(index) = press.item else {
            let before = match self.window.modifiers().ctrl() {
                true => self.selected.clone(),
                false => Vec::new(),
            };
            self.drag = Some(Drag::Band { from: press.at, before });
            return;
        };
        if !self.selected.contains(&index) {
            self.select(Some(index));
        }
        self.drag = Some(Drag::Icons {
            from: press.at,
            over: None,
        });
        self.is_away = false;
        let paths = self.chosen_paths();
        let offered = self.window.window().offer(&pack(paths.iter().map(String::as_str)));
        if let Err(e) = offered {
            println!("nook: the icons cannot leave the desktop: {e:?}");
        }
        if let Err(e) = self.show_ghost() {
            println!("nook: cannot show the dragged icons: {e:?}");
        }
    }

    fn ghost_area(&self) -> Option<Rect> {
        let chosen = self.selected.iter().filter_map(|&index| self.cells.get(index));
        chosen.map(|&cell| self.cell_area(cell)).reduce(|a, b| a.union(&b))
    }

    fn show_ghost(&mut self) -> Result<(), WindowError> {
        let Some(area) = self.ghost_area() else {
            return Ok(());
        };
        let first = self.cell_under(area.x, area.y);
        let mut order = self.selected.clone();
        order.sort_by_key(|&index| self.cells[index]);
        let ui = self.ghost.ui();
        ui.remove_children(ROOT);
        let mut order = order.into_iter().peekable();
        let columns = (area.width + PITCH.0 - TILE.0) / PITCH.0;
        for column in first.column..first.column + columns {
            let node = ui.add(ROOT, Spec::new("box").class("icon-column"));
            let mut row = first.row;
            while let Some(index) = order.next_if(|&index| self.cells[index].column == column) {
                for _ in row..self.cells[index].row {
                    add_gap(ui, node);
                }
                row = self.cells[index].row + 1;
                let item = &self.items[index];
                add_tile(ui, node, &item.kind, &item.icon, &item.shown);
            }
        }
        self.ghost.reshape(area)?;
        self.fade_chosen(true);
        self.ghost.show()
    }

    fn fade_chosen(&mut self, is_faded: bool) {
        let ui = self.window.ui();
        for &index in &self.selected {
            if let Some(item) = self.items.get(index) {
                ui.set_class(item.tile, "dragging", is_faded);
            }
        }
    }

    fn mark_target(&mut self, old: Option<usize>, new: Option<usize>) {
        let ui = self.window.ui();
        for (index, is_target) in [(old, false), (new, true)] {
            if let Some(item) = index.and_then(|index| self.items.get(index)) {
                ui.set_class(item.tile, "drop-target", is_target);
            }
        }
    }

    fn drag_to(&mut self, x: i32, y: i32) {
        let Some(mut drag) = self.drag.take() else {
            return;
        };
        match &mut drag {
            Drag::Icons { from, over } => {
                if let Some(area) = self.ghost_area() {
                    let _ = self.ghost.reshape(area.offset(x - from.0, y - from.1));
                }
                let folder = self
                    .folder_under(x, y)
                    .filter(|index| !self.is_away && !self.selected.contains(index));
                if folder != *over {
                    self.mark_target(*over, folder);
                    *over = folder;
                }
            }
            Drag::Band { from, before } => {
                let band = Rect::new(
                    from.0.min(x),
                    from.1.min(y),
                    (x - from.0).unsigned_abs().max(1),
                    (y - from.1).unsigned_abs().max(1),
                );
                let _ = self.window.window().outline(band);
                let is_inside = |index: &usize| !self.cell_area(self.cells[*index]).intersect(&band).is_empty();
                let wanted: Vec<usize> = (0..self.items.len())
                    .filter(|index| before.contains(index) || is_inside(index))
                    .collect();
                if wanted != self.selected {
                    self.selected = wanted;
                    self.show_selection();
                }
            }
        }
        self.drag = Some(drag);
    }

    fn end_drag(&mut self) -> Option<Drag> {
        let drag = self.drag.take()?;
        match &drag {
            Drag::Icons { over, .. } => {
                self.mark_target(*over, None);
                self.fade_chosen(false);
                let _ = self.ghost.hide();
                let _ = self.window.window().offer(&[]);
            }
            Drag::Band { .. } => {
                let _ = self.window.window().outline(Rect::default());
                println!("nook: {} icons chosen", self.selected.len());
            }
        }
        Some(drag)
    }

    fn drop_at(&mut self, x: i32, y: i32) -> Option<Outcome> {
        let Drag::Icons { from, over } = self.end_drag()? else {
            return None;
        };
        if let Some(folder) = over {
            self.move_into(folder);
            return None;
        }
        if self.is_away || !self.usable.contains(x, y) {
            let index = *self.selected.first().filter(|_| self.selected.len() == 1)?;
            return match &self.items.get(index)?.kind {
                Kind::Launcher(entry) => Some(Outcome::Dropped(entry.clone(), x, y)),
                _ => None,
            };
        }
        let steps = |delta: i32, pitch: u32| (delta + pitch as i32 / 2).div_euclid(pitch as i32);
        let by = (steps(x - from.0, PITCH.0), steps(y - from.1, PITCH.1));
        let moved = self.grid().moved(&self.cells, &self.selected, by);
        if moved != self.cells {
            self.cells = moved;
            self.keep_places();
            self.lay_out();
            self.show_selection();
            for &index in &self.selected {
                let Cell { column, row } = self.cells[index];
                println!("nook: {} moved to column {column}, row {row}", self.items[index].name);
            }
        }
        None
    }

    fn move_into(&mut self, folder: usize) {
        let Some(folder) = self.items.get(folder).map(|item| item.path.clone()) else {
            return;
        };
        for &index in &self.selected {
            let Some(item) = self.items.get(index) else {
                continue;
            };
            match bring(&item.path, &folder) {
                Ok(_) => println!("nook: moved {} to {folder}", item.path),
                Err(e) => println!("nook: cannot move {}: {e:?}", item.path),
            }
        }
        self.selected.clear();
        self.refresh(true);
    }

    pub fn receive(&mut self, program: &Entry) {
        let sources = APPLICATION_DIRS
            .iter()
            .map(|directory| alloc::format!("{directory}/{}", program.id));
        let Some(bytes) = sources.into_iter().find_map(|path| read_bytes(&path)) else {
            println!("nook: cannot read {}", program.id);
            return;
        };
        let path = alloc::format!("{}/{}", self.directory, program.id);
        if exists(&path) {
            println!("nook: {path} already exists");
            return;
        }
        match write_file(&path, &bytes) {
            Ok(()) => println!("nook: put {} on the desktop", program.id),
            Err(e) => println!("nook: cannot write {path}: {e:?}"),
        }
        self.refresh(true);
    }

    fn mark_incoming(&mut self, folder: Option<usize>) {
        if folder != self.incoming {
            self.mark_target(self.incoming, folder);
            self.incoming = folder;
        }
    }

    fn take_in(&mut self, connection: &Connection, x: i32, y: i32) {
        let folder = self.folder_under(x, y).map(|index| self.items[index].path.clone());
        self.mark_incoming(None);
        let is_loose = folder.is_none();
        let folder = folder.unwrap_or_else(|| self.directory.clone());
        let cell = self.cell_under(x, y);
        for path in unpack(&connection.dropped().unwrap_or_default()) {
            if !can_enter(&path, &folder) {
                continue;
            }
            match bring(&path, &folder) {
                Ok(name) => {
                    println!("nook: {path} came into {folder} as {name}");
                    if is_loose {
                        self.places.put(&name, cell);
                    }
                }
                Err(e) => println!("nook: cannot bring {path}: {e:?}"),
            }
        }
        if let Err(e) = connection.finish_drop() {
            println!("nook: cannot tell that the files have come: {e:?}");
        }
        self.save_places();
        self.refresh(true);
    }

    fn follow_parcel(&mut self, connection: &Connection, event: &Event) -> bool {
        match event.kind {
            DRAG_AWAY => self.is_away = event.value != 0,
            DRAG_OVER => {
                let folder = self.folder_under(event.x, event.y);
                self.mark_incoming(folder);
            }
            DRAG_LEAVE => self.mark_incoming(None),
            DROP => self.take_in(connection, event.x, event.y),
            DRAG_DONE => self.refresh(true),
            _ => return false,
        }
        true
    }

    fn step(&mut self, by: (i32, i32)) {
        let next = match self.selected.last() {
            Some(&from) => neighbour(&self.cells, from, by),
            None => (!self.items.is_empty()).then_some(0),
        };
        if next.is_some() {
            self.select(next);
        }
    }

    fn follow_drag(&mut self, event: &Event) -> bool {
        match event.kind {
            MOTION => {
                let Some(press) = &self.press else {
                    return false;
                };
                let pulled = (event.x - press.at.0).abs().max((event.y - press.at.1).abs());
                if self.drag.is_none() {
                    if pulled <= PULL || self.renaming.is_some() {
                        return false;
                    }
                    if let Some(press) = self.press.take() {
                        self.begin_drag(&press);
                        self.press = Some(press);
                    }
                }
                self.drag_to(event.x, event.y);
                true
            }
            KEY if event.code == ESCAPE && self.drag.is_some() => {
                self.end_drag();
                true
            }
            _ => false,
        }
    }

    pub fn handle(&mut self, connection: &Connection, event: Event) -> Option<Outcome> {
        if self.follow_parcel(connection, &event) || self.follow_drag(&event) {
            return None;
        }
        if event.kind == BUTTONS && event.value & LEFT_BUTTON == 0 {
            let was_pressed = self.press.take();
            if self.drag.is_some() {
                let _ = self.window.handle(event);
                self.window.ui().leave();
                return self.drop_at(event.x, event.y);
            }
            if let Some(press) = was_pressed {
                let pulled = (event.x - press.at.0).abs().max((event.y - press.at.1).abs());
                if pulled > PULL {
                    let _ = self.window.handle(event);
                    return None;
                }
            }
        }
        if event.kind == BUTTONS && event.value & RIGHT_BUTTON != 0 {
            self.pointed = Some(self.cell_under(event.x, event.y));
        }
        if event.kind == BUTTONS && event.value & LEFT_BUTTON != 0 && self.press.is_none() {
            let item = self.item_under(event.x, event.y);
            self.press = Some(Press {
                at: (event.x, event.y),
                item,
            });
            let ui = self.window.ui();
            let on_item = ui.node_at(event.x, event.y).and_then(|n| ui.interactive(n)).is_some();
            let on_editor = self
                .renaming
                .as_ref()
                .is_some_and(|r| ui.node_at(event.x, event.y).is_some_and(|n| ui.contains(r.editor, n)));
            if !on_editor && self.renaming.is_some() {
                self.finish_rename(true);
            }
            if !on_item && !on_editor && !self.window.modifiers().ctrl() {
                self.select(None);
            }
        }
        let response = self.window.handle(event)?;
        match response {
            Response::Selected(node) => {
                match self.item_of(node) {
                    Some(item) if self.window.modifiers().ctrl() => self.toggle(item),
                    item => self.select(item),
                }
                None
            }
            Response::Activated(node) => {
                let index = self.item_of(node)?;
                self.select(Some(index));
                self.open(index).map(Outcome::Request)
            }
            Response::Secondary(node, x, y) => {
                let index = node.and_then(|n| self.item_of(n));
                if index.is_none_or(|index| !self.selected.contains(&index)) {
                    self.select(index);
                }
                let at = self.window.on_screen(Rect::new(x, y, 0, 0));
                let program = index
                    .and_then(|index| self.items.get(index))
                    .filter(|_| self.selected.len() == 1);
                let program = program.and_then(|item| match &item.kind {
                    Kind::Launcher(entry) => Some(entry.clone()),
                    _ => None,
                });
                Some(Outcome::Menu(self.menu_for(index), program, at.x, at.y))
            }
            Response::Changed(editor) if self.renaming.as_ref().is_some_and(|r| r.editor == editor) => {
                if self.window.ui().text(editor).contains('\n') {
                    self.finish_rename(true);
                }
                None
            }
            Response::Close | Response::Escaped => {
                self.finish_rename(false);
                None
            }
            Response::Command(SELECT_ALL) => {
                self.selected = (0..self.items.len()).collect();
                self.show_selection();
                None
            }
            Response::Key(Key::Left) => {
                self.step((-1, 0));
                None
            }
            Response::Key(Key::Right) => {
                self.step((1, 0));
                None
            }
            Response::Key(Key::Up) => {
                self.step((0, -1));
                None
            }
            Response::Key(Key::Down) => {
                self.step((0, 1));
                None
            }
            Response::Key(Key::Enter) => Some(Outcome::Command(Command::OpenSelected)),
            Response::Key(Key::Delete) if !self.selected.is_empty() => Some(Outcome::Command(Command::DeleteSelected)),
            _ => None,
        }
    }
}

pub enum Outcome {
    Request(Request),
    Menu(Vec<context::Entry>, Option<Entry>, i32, i32),
    Dropped(Entry, i32, i32),
    Command(Command),
}
