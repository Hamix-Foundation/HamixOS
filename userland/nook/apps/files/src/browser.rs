use alloc::format;
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;

use hxdisplay::{Connection, WindowError};

use hxrt::println;
use nook_pictures_view::is_picture;
use nook_ui::app::{
    AppWindow, FileError, Frame, Menu, MenuItem, bring, copy_tree, free_name, home_directory, is_directory, join,
    make_dir, places, read_file, remove_tree, rename_path, resolve_program, write_file,
};
use nook_ui::desktop;
use nook_ui::icons::Icon;
use nook_ui::parcel::can_enter;
use nook_ui::session::{Child, Launch, Session};
use nook_ui::{Key, NodeId, Response, Row, Spec, icons};

use crate::model::{Browser, Item, Transfer, describe, valid_name};

const WIDTH: u32 = 880;
const HEIGHT: u32 = 560;
const SHOWN_CRUMBS: usize = 3;
const SHADOW_MARGIN: u32 = 24;
const TERMINAL: &str = "nook-terminal";
const NOTEPAD: &str = "nook-notepad";
const PICTURES: &str = "nook-pictures";
const DESKTOP_SUFFIX: &str = ".desktop";

const NEW_FOLDER: u32 = 1;
const NEW_DOCUMENT: u32 = 2;
const OPEN: u32 = 3;
const OPEN_TERMINAL: u32 = 4;
const QUIT: u32 = 5;
const CUT: u32 = 6;
const COPY: u32 = 7;
const PASTE: u32 = 8;
const RENAME: u32 = 9;
const DELETE: u32 = 10;
const SHOW_HIDDEN: u32 = 11;
const REFRESH: u32 = 12;
const BACK: u32 = 13;
const FORWARD: u32 = 14;
const UP: u32 = 15;
const HOME: u32 = 16;
const COMPUTER: u32 = 17;
const ABOUT: u32 = 18;
const OPEN_WITH_NOTEPAD: u32 = 19;
const TERMINAL_HERE: u32 = 20;

const CONFIRM_DELETE: u32 = 1;
const ABOUT_DIALOG: u32 = 2;
const DELETE_ANSWER: usize = 1;

pub enum Next {
    Stay,
    Quit,
}

struct Tools {
    back: NodeId,
    forward: NodeId,
    up: NodeId,
    new_folder: NodeId,
}

struct Rename {
    bar: NodeId,
    entry: NodeId,
    target: Option<String>,
}

pub struct Files<'c> {
    pub window: AppWindow<'c>,
    browser: Browser,
    tools: Tools,
    path: NodeId,
    crumbs: Vec<(NodeId, String)>,
    list: NodeId,
    status: NodeId,
    count: NodeId,
    places: Vec<(NodeId, String)>,
    items: Vec<Item>,
    rename: Rename,
    clipboard: Option<(String, Transfer)>,
    deleting: Option<String>,
    session: Option<Session>,
    children: Vec<Child>,
    announce: bool,
}

fn menus(show_hidden: bool) -> Vec<Menu> {
    vec![
        Menu::new("File")
            .item(
                MenuItem::action("New Folder", NEW_FOLDER)
                    .shortcut('n')
                    .icon(&icons::FOLDER_NEW),
            )
            .item(MenuItem::action("New Document", NEW_DOCUMENT).icon(&icons::NEW))
            .separator()
            .item(MenuItem::action("Open", OPEN).shortcut('o').icon(&icons::OPEN))
            .item(
                MenuItem::action("Open Terminal Here", TERMINAL_HERE)
                    .shortcut('t')
                    .icon(&icons::COMMAND_LINE),
            )
            .separator()
            .item(MenuItem::action("Quit", QUIT).shortcut('q')),
        Menu::new("Edit")
            .item(MenuItem::action("Cut", CUT).shortcut('x').icon(&icons::CUT))
            .item(MenuItem::action("Copy", COPY).shortcut('c').icon(&icons::COPY))
            .item(MenuItem::action("Paste", PASTE).shortcut('v').icon(&icons::PASTE))
            .separator()
            .item(MenuItem::action("Rename…", RENAME).shortcut('e').icon(&icons::RENAME))
            .item(MenuItem::action("Delete", DELETE).icon(&icons::DELETE).danger()),
        Menu::new("View")
            .item(
                MenuItem::action("Show Hidden Files", SHOW_HIDDEN)
                    .shortcut('h')
                    .checked(show_hidden),
            )
            .item(MenuItem::action("Refresh", REFRESH).shortcut('r').icon(&icons::REFRESH)),
        Menu::new("Go")
            .item(MenuItem::action("Back", BACK).icon(&icons::BACK))
            .item(MenuItem::action("Forward", FORWARD).icon(&icons::FORWARD))
            .item(MenuItem::action("Parent Folder", UP).shortcut('u').icon(&icons::UP))
            .separator()
            .item(MenuItem::action("Home", HOME).icon(&icons::HOME))
            .item(MenuItem::action("Computer", COMPUTER).icon(&icons::FOLDER)),
        Menu::new("Help").item(MenuItem::action("About Files", ABOUT).icon(&icons::ABOUT)),
    ]
}

fn starting_directory() -> String {
    let given = hxrt::args().nth(1).and_then(|a| core::str::from_utf8(a).ok());
    match given {
        Some(path) if is_directory(path) => String::from(path),
        _ => home_directory().unwrap_or_else(|| String::from("/")),
    }
}

fn place_icon(label: &str) -> &'static nook_ui::icons::Icon {
    match label {
        "Home" => &icons::HOME,
        "Desktop" => &icons::DESKTOP,
        _ => &icons::FOLDER,
    }
}

impl<'c> Files<'c> {
    pub fn open(connection: &'c Connection) -> Result<Self, WindowError> {
        let browser = Browser::new(starting_directory());
        let frame = Frame {
            class: "files",
            title: Some("Files"),
            width: WIDTH,
            height: HEIGHT,
            margin: SHADOW_MARGIN,
            resizable: true,
        };
        let mut window = AppWindow::open(connection, frame)?;
        window.set_brand("Files", &icons::FILES);
        window.set_menu(menus(browser.show_hidden));
        let (content, toolbar) = (window.content(), window.header());
        let ui = window.ui();
        let back = ui.add_tool(toolbar, &icons::BACK, "Back");
        let forward = ui.add_tool(toolbar, &icons::FORWARD, "Forward");
        let up = ui.add_tool(toolbar, &icons::UP, "Parent folder (Ctrl+U)");
        let path = ui.add(toolbar, Spec::new("box").row().class("path").grow(1).shrink());
        let tools = Tools {
            back,
            forward,
            up,
            new_folder: ui.add_tool(toolbar, &icons::FOLDER_NEW, "New folder (Ctrl+N)"),
        };
        let body = ui.add(content, Spec::new("box").row().grow(1).class("files-body"));
        let side = ui.add(body, Spec::new("list").class("places"));
        ui.add(side, Spec::label("Places").class("side-title"));
        let places = places(home_directory().as_deref())
            .into_iter()
            .map(|(label, path)| {
                let node = ui.add(
                    side,
                    Spec::item(label)
                        .icon(place_icon(label))
                        .class("side-item")
                        .drop_target(),
                );
                (node, path)
            })
            .collect();
        let list = Spec::new("list")
            .grow(1)
            .class("files")
            .placeholder("This folder is empty");
        let list = ui.add_virtual_list(body, list);
        let bar = ui.add(content, Spec::new("box").row().class("rename-bar"));
        ui.add(bar, Spec::label("Name").class("field-label"));
        let entry = ui.add(bar, Spec::entry("").single_line().grow(1));
        ui.set_hidden(bar, true);
        let statusbar = ui.add_statusbar(content);
        let status = ui.add(statusbar, Spec::label("").grow(1));
        let count = ui.add(statusbar, Spec::label("").class("position"));
        let mut files = Self {
            window,
            browser,
            tools,
            path,
            crumbs: Vec::new(),
            list,
            status,
            count,
            places,
            items: Vec::new(),
            rename: Rename {
                bar,
                entry,
                target: None,
            },
            clipboard: None,
            deleting: None,
            session: Session::connect(),
            children: Vec::new(),
            announce: true,
        };
        files.reload();
        files.window.ui().focus(files.list);
        Ok(files)
    }

    pub fn directory(&self) -> &str {
        &self.browser.directory
    }

    fn reload(&mut self) {
        let items = self.browser.items();
        let directory = self.browser.directory.clone();
        let ui = self.window.ui();
        let rows = items
            .iter()
            .map(|item| {
                let row = Row::new(&item.name).icon(Self::icon_of(item)).class("file").draggable();
                match item.folder {
                    true => row.class("folder").accepts_drops(),
                    false => row,
                }
            })
            .collect();
        ui.set_rows(self.list, rows);
        self.items = items;
        let count = match self.items.len() {
            1 => String::from("1 item"),
            n => format!("{n} items"),
        };
        ui.set_text(self.count, &count);
        ui.set_text(self.status, "");
        ui.set_disabled(self.tools.back, !self.browser.can_go_back());
        ui.set_disabled(self.tools.forward, !self.browser.can_go_forward());
        ui.set_disabled(self.tools.up, self.browser.at_root());
        let title = match directory.rsplit('/').find(|p| !p.is_empty()) {
            Some(name) => format!("{name} — Files"),
            None => String::from("Computer — Files"),
        };
        self.window.set_title(&title);
        self.show_path(&directory);
        self.sync_menus();
        self.announce = true;
        println!("nook-files: showing {directory} ({} items)", self.items.len());
    }

    fn show_path(&mut self, directory: &str) {
        let names: Vec<&str> = directory.split('/').filter(|p| !p.is_empty()).collect();
        let hidden = names.len().saturating_sub(SHOWN_CRUMBS);
        let mut steps = vec![(String::from("Computer"), String::from("/"))];
        let mut path = String::new();
        for (index, name) in names.iter().enumerate() {
            path = format!("{path}/{name}");
            if index >= hidden {
                steps.push((String::from(*name), path.clone()));
            } else if index + 1 == hidden {
                steps.push((String::from("…"), path.clone()));
            }
        }
        let last = steps.len() - 1;
        let ui = self.window.ui();
        for (node, place) in &self.places {
            ui.set_checked(*node, place == directory);
        }
        ui.remove_children(self.path);
        self.crumbs = steps
            .into_iter()
            .enumerate()
            .map(|(index, (name, path))| {
                if index > 0 {
                    ui.add(self.path, Spec::image(&icons::NEXT_LEVEL).class("crumb-gap"));
                }
                let crumb = Spec::button(&name).class("crumb").checked(index == last).shrink();
                (ui.add(self.path, crumb), path)
            })
            .collect();
    }

    fn sync_menus(&mut self) {
        let selected = self.selected().is_some();
        self.window.set_menu_enabled(BACK, self.browser.can_go_back());
        self.window.set_menu_enabled(FORWARD, self.browser.can_go_forward());
        self.window.set_menu_enabled(UP, !self.browser.at_root());
        for command in [OPEN, CUT, COPY, RENAME, DELETE] {
            self.window.set_menu_enabled(command, selected);
        }
        self.window.set_menu_enabled(PASTE, self.clipboard.is_some());
        self.window.set_menu_checked(SHOW_HIDDEN, self.browser.show_hidden);
    }

    fn navigate(&mut self, moved: bool) {
        if moved {
            self.cancel_rename();
            self.reload();
        }
    }

    fn selected(&mut self) -> Option<Item> {
        let index = self.window.ui().selected_row(self.list)?;
        self.items.get(index).cloned()
    }

    fn item_at(&mut self, node: NodeId) -> Option<Item> {
        let (list, index) = self.window.ui().row_of(node)?;
        (list == self.list).then(|| self.items.get(index).cloned())?
    }

    fn icon_of(item: &Item) -> &'static Icon {
        match item.folder {
            true => &icons::FOLDER,
            false if item.name.ends_with(DESKTOP_SUFFIX) => &icons::APPLICATION,
            false => &icons::DOCUMENT,
        }
    }

    fn folder_of(&mut self, target: NodeId) -> Option<String> {
        let place = self.places.iter().find(|(node, _)| *node == target);
        if let Some((_, path)) = place {
            return Some(path.clone());
        }
        let folder = self.item_at(target).filter(|item| item.folder)?;
        Some(self.browser.path_of(&folder.name))
    }

    fn take_out(&mut self, source: NodeId) {
        let Some(item) = self.item_at(source) else {
            return;
        };
        let path = self.browser.path_of(&item.name);
        match self.window.offer_files(&[path], Self::icon_of(&item), &item.name) {
            Ok(()) => println!("nook-files: carrying {}", item.name),
            Err(e) => println!("nook-files: cannot carry {}: {e:?}", item.name),
        }
    }

    fn drop_item(&mut self, source: NodeId, target: NodeId) {
        let (Some(item), Some(folder)) = (self.item_at(source), self.folder_of(target)) else {
            return;
        };
        let path = self.browser.path_of(&item.name);
        if !can_enter(&path, &folder) {
            return;
        }
        let result = bring(&path, &folder);
        if result.is_ok() {
            println!("nook-files: moved {} into {folder}", item.name);
            self.reload();
        }
        self.report("move", result.map(drop));
    }

    fn receive(&mut self, target: Option<NodeId>) {
        let folder = target.and_then(|target| self.folder_of(target));
        let folder = folder.unwrap_or_else(|| self.browser.directory.clone());
        let mut result = Ok(());
        for path in self.window.received_files() {
            if !can_enter(&path, &folder) {
                continue;
            }
            match bring(&path, &folder) {
                Ok(name) => println!("nook-files: {path} came into {folder} as {name}"),
                Err(e) => result = Err(e),
            }
        }
        self.window.finish_receiving();
        self.reload();
        self.report("move", result);
    }

    fn select_named(&mut self, name: &str) {
        if let Some(index) = self.items.iter().position(|item| item.name == name) {
            self.window.ui().select_row(self.list, Some(index));
            self.show_selection();
        }
    }

    fn show_selection(&mut self) {
        let text = match self.selected() {
            Some(item) => describe(&self.browser.directory, &item),
            None => String::new(),
        };
        self.window.ui().set_text(self.status, &text);
        self.sync_menus();
    }

    fn report(&mut self, what: &str, result: Result<(), FileError>) {
        if let Err(e) = result {
            let text = format!("Cannot {what}: {e:?}");
            println!("nook-files: {text}");
            self.window.ui().set_text(self.status, &text);
        }
    }

    fn spawn(&mut self, command: &[String], directory: Option<&str>) {
        let Some(session) = &self.session else {
            println!("nook-files: no process server");
            return;
        };
        let Some(program) = command.first().and_then(|p| resolve_program(p)) else {
            println!("nook-files: cannot find {:?}", command.first());
            return;
        };
        let environment = session.environment(&[]);
        let launch = Launch {
            path: &program,
            argv: command,
            environment: &environment,
            directory,
            stdio: [None; 3],
        };
        match session.spawn(&launch) {
            Ok(child) => {
                println!("nook-files: started {program} as {}", child.pid);
                if let Err(e) = self.window.connection().invite(child.pid) {
                    println!("nook-files: {program} opens in the background: {e:?}");
                }
                self.children.push(child);
            }
            Err(e) => println!("nook-files: {e}"),
        }
    }

    pub fn announce_layout(&mut self) {
        if !core::mem::take(&mut self.announce) {
            return;
        }
        for (index, item) in self.items.iter().enumerate() {
            let Some(node) = self.window.ui().row_node(self.list, index) else {
                continue;
            };
            let at = self.window.on_screen(self.window.frame_of(node));
            let (x, y) = (at.x + at.width as i32 / 3, at.y + at.height as i32 / 2);
            println!("nook-files: item {} at {x},{y}", item.name);
        }
        let list = self.window.on_screen(self.window.frame_of(self.list));
        let (x, y) = (list.x + list.width as i32 / 2, list.y + list.height as i32 - 12);
        println!("nook-files: background at {x},{y}");
    }

    pub fn reap(&mut self) {
        if let Some(session) = &self.session {
            session.reap(&mut self.children);
        }
    }

    fn launch_entry(&mut self, path: &str) -> bool {
        let Some(entry) = read_file(path).and_then(|text| desktop::parse(path, &text).ok()) else {
            return false;
        };
        let command: Vec<String> = entry.exec.into_iter().filter(|word| !word.starts_with('%')).collect();
        self.spawn(&command, None);
        true
    }

    fn open_item(&mut self, item: &Item) {
        let path = self.browser.path_of(&item.name);
        if item.folder {
            let moved = self.browser.go(path);
            self.navigate(moved);
        } else if !(item.name.ends_with(DESKTOP_SUFFIX) && self.launch_entry(&path)) {
            let program = if is_picture(&item.name) { PICTURES } else { NOTEPAD };
            self.spawn(&[String::from(program), path], None);
        }
    }

    fn open_selected(&mut self) {
        if let Some(item) = self.selected() {
            self.open_item(&item);
        }
    }

    fn new_folder(&mut self) {
        let name = free_name(&self.browser.directory, "New Folder");
        let result = make_dir(&self.browser.path_of(&name));
        let made = result.is_ok();
        self.report("create the folder", result);
        if made {
            self.reload();
            self.select_named(&name);
            self.begin_rename();
        }
    }

    fn new_document(&mut self) {
        let name = free_name(&self.browser.directory, "New Document.txt");
        let result = write_file(&self.browser.path_of(&name), b"");
        let made = result.is_ok();
        self.report("create the document", result);
        if made {
            self.reload();
            self.select_named(&name);
            self.begin_rename();
        }
    }

    fn begin_rename(&mut self) {
        let Some(item) = self.selected() else {
            return;
        };
        let ui = self.window.ui();
        ui.set_text(self.rename.entry, &item.name);
        ui.set_hidden(self.rename.bar, false);
        ui.focus(self.rename.entry);
        self.rename.target = Some(item.name);
    }

    fn cancel_rename(&mut self) {
        if self.rename.target.take().is_some() {
            let ui = self.window.ui();
            ui.set_hidden(self.rename.bar, true);
            ui.focus(self.list);
        }
    }

    fn finish_rename(&mut self) {
        let Some(old) = self.rename.target.clone() else {
            return;
        };
        let new = String::from(self.window.ui().text(self.rename.entry).trim());
        self.cancel_rename();
        if new == old {
            return;
        }
        if !valid_name(&new) {
            self.window
                .ui()
                .set_text(self.status, "A name cannot be empty or contain “/”");
            return;
        }
        let result = rename_path(&self.browser.path_of(&old), &self.browser.path_of(&new));
        let renamed = result.is_ok();
        self.report("rename", result);
        if renamed {
            println!("nook-files: renamed {old} to {new}");
            self.reload();
            self.select_named(&new);
        }
    }

    fn ask_delete(&mut self) {
        let Some(item) = self.selected() else {
            return;
        };
        let text = format!("Delete “{}” permanently? This cannot be undone.", item.name);
        self.deleting = Some(item.name);
        let _ = self
            .window
            .message(CONFIRM_DELETE, "Delete", &text, &["Cancel", "Delete"]);
    }

    fn delete(&mut self, name: &str) {
        let result = remove_tree(&self.browser.path_of(name));
        let removed = result.is_ok();
        self.report("delete", result);
        if removed {
            println!("nook-files: deleted {name}");
            self.reload();
        }
    }

    fn take(&mut self, transfer: Transfer) {
        if let Some(item) = self.selected() {
            let path = self.browser.path_of(&item.name);
            let verb = match transfer {
                Transfer::Copy => "copied",
                Transfer::Move => "cut",
            };
            let text = format!("“{}” {verb} — paste it in another folder", item.name);
            self.window.ui().set_text(self.status, &text);
            self.clipboard = Some((path, transfer));
            self.sync_menus();
        }
    }

    fn paste(&mut self) {
        let Some((source, transfer)) = self.clipboard.clone() else {
            return;
        };
        let Some(name) = source.rsplit('/').find(|p| !p.is_empty()) else {
            return;
        };
        let name = free_name(&self.browser.directory, name);
        let target = join(&self.browser.directory, &name);
        let result = match transfer {
            Transfer::Copy => copy_tree(&source, &target),
            Transfer::Move => rename_path(&source, &target),
        };
        let pasted = result.is_ok();
        self.report("paste", result);
        if pasted {
            if transfer == Transfer::Move {
                self.clipboard = None;
            }
            println!("nook-files: pasted {name}");
            self.reload();
            self.select_named(&name);
        }
    }

    fn terminal_in(&mut self, directory: String) {
        self.spawn(&[String::from(TERMINAL)], Some(&directory));
    }

    fn context_items(&mut self, item: Option<&Item>) -> Vec<MenuItem> {
        let paste = MenuItem::action("Paste", PASTE)
            .icon(&icons::PASTE)
            .enabled(self.clipboard.is_some());
        match item {
            Some(item) => {
                let mut items = vec![MenuItem::action("Open", OPEN).icon(&icons::OPEN)];
                match item.folder {
                    true => items.push(MenuItem::action("Open in Terminal", OPEN_TERMINAL).icon(&icons::COMMAND_LINE)),
                    false => items.push(MenuItem::action("Open with Notepad", OPEN_WITH_NOTEPAD).icon(&icons::NEW)),
                }
                items.extend([
                    MenuItem::Separator,
                    MenuItem::action("Cut", CUT).icon(&icons::CUT),
                    MenuItem::action("Copy", COPY).icon(&icons::COPY),
                    MenuItem::Separator,
                    MenuItem::action("Rename…", RENAME).icon(&icons::RENAME),
                    MenuItem::action("Delete", DELETE).icon(&icons::DELETE).danger(),
                ]);
                items
            }
            None => vec![
                MenuItem::action("New Folder", NEW_FOLDER).icon(&icons::FOLDER_NEW),
                MenuItem::action("New Document", NEW_DOCUMENT).icon(&icons::NEW),
                MenuItem::Separator,
                paste,
                MenuItem::Separator,
                MenuItem::action("Open Terminal Here", TERMINAL_HERE).icon(&icons::COMMAND_LINE),
                MenuItem::action("Show Hidden Files", SHOW_HIDDEN).checked(self.browser.show_hidden),
                MenuItem::action("Refresh", REFRESH).icon(&icons::REFRESH),
            ],
        }
    }

    fn context_menu(&mut self, node: Option<NodeId>, x: i32, y: i32) {
        let item = node.and_then(|n| self.item_at(n));
        match &item {
            Some(item) => self.select_named(&item.name),
            None => {
                self.window.ui().select_row(self.list, None);
                self.show_selection();
            }
        }
        let items = self.context_items(item.as_ref());
        match self.window.context_menu(x, y, &items) {
            Ok(()) => println!(
                "nook-files: context menu for {}",
                item.map_or(String::from("folder"), |i| i.name)
            ),
            Err(e) => println!("nook-files: cannot open the menu: {e:?}"),
        }
    }

    fn command(&mut self, command: u32) -> Next {
        match command {
            NEW_FOLDER => self.new_folder(),
            NEW_DOCUMENT => self.new_document(),
            OPEN => self.open_selected(),
            OPEN_TERMINAL => {
                if let Some(item) = self.selected().filter(|i| i.folder) {
                    self.terminal_in(self.browser.path_of(&item.name));
                }
            }
            OPEN_WITH_NOTEPAD => {
                if let Some(item) = self.selected() {
                    self.spawn(&[String::from(NOTEPAD), self.browser.path_of(&item.name)], None);
                }
            }
            TERMINAL_HERE => self.terminal_in(self.browser.directory.clone()),
            QUIT => return Next::Quit,
            CUT => self.take(Transfer::Move),
            COPY => self.take(Transfer::Copy),
            PASTE => self.paste(),
            RENAME => self.begin_rename(),
            DELETE => self.ask_delete(),
            SHOW_HIDDEN => {
                self.browser.show_hidden = !self.browser.show_hidden;
                self.reload();
            }
            REFRESH => self.reload(),
            BACK => {
                let moved = self.browser.back();
                self.navigate(moved);
            }
            FORWARD => {
                let moved = self.browser.forward();
                self.navigate(moved);
            }
            UP => {
                let moved = self.browser.up();
                self.navigate(moved);
            }
            HOME => {
                let moved = self.browser.go(home_directory().unwrap_or_else(|| String::from("/")));
                self.navigate(moved);
            }
            COMPUTER => {
                let moved = self.browser.go(String::from("/"));
                self.navigate(moved);
            }
            ABOUT => {
                let _ = self.window.message(
                    ABOUT_DIALOG,
                    "About Files",
                    "Files — the HamixOS file manager.",
                    &["Close"],
                );
            }
            _ => {}
        }
        Next::Stay
    }

    fn clicked(&mut self, id: NodeId) -> Option<u32> {
        let t = &self.tools;
        [
            (t.back, BACK),
            (t.forward, FORWARD),
            (t.up, UP),
            (t.new_folder, NEW_FOLDER),
        ]
        .into_iter()
        .find(|&(node, _)| node == id)
        .map(|(_, command)| command)
    }

    fn selected_place(&mut self, id: NodeId) -> bool {
        let Some(path) = self.places.iter().find(|(node, _)| *node == id).map(|(_, p)| p.clone()) else {
            return false;
        };
        let moved = self.browser.go(path);
        self.navigate(moved);
        true
    }

    pub fn respond(&mut self, response: Response) -> Next {
        match response {
            Response::Escaped => self.cancel_rename(),
            Response::Close => return Next::Quit,
            Response::Menu(command) => return self.command(command),
            Response::Clicked(id) => {
                if let Some(command) = self.clicked(id) {
                    return self.command(command);
                }
                if let Some(path) = self.crumbs.iter().find(|(node, _)| *node == id).map(|(_, p)| p.clone()) {
                    let moved = self.browser.go(path);
                    self.navigate(moved);
                }
            }
            Response::Selected(id) if self.selected_place(id) => {}
            Response::Picked(..) => self.show_selection(),
            Response::Activated(id) if id == self.rename.entry => self.finish_rename(),
            Response::Opened(list, index) if list == self.list => {
                if let Some(item) = self.items.get(index).cloned() {
                    self.open_item(&item);
                }
            }
            Response::Dropped(source, target) => self.drop_item(source, target),
            Response::Carried(source) => self.take_out(source),
            Response::Received(target) => self.receive(target),
            Response::Delivered => self.reload(),
            Response::Secondary(node, x, y) => self.context_menu(node, x, y),
            Response::Key(Key::Delete) => self.ask_delete(),
            Response::Key(Key::Backspace) => return self.command(UP),
            Response::Dialog(CONFIRM_DELETE, DELETE_ANSWER) => {
                if let Some(name) = self.deleting.take() {
                    self.delete(&name);
                }
            }
            Response::Dialog(CONFIRM_DELETE, _) => self.deleting = None,
            _ => {}
        }
        Next::Stay
    }
}
