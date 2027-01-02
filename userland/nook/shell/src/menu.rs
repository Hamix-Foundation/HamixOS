use alloc::string::String;
use alloc::vec::Vec;

use hxdisplay::{Connection, WindowError};
use hxdraw::Rect;
use hxproto::window::LAYER_PANEL;
use hxrt::println;
use nook_ui::app::{
    APPLICATION_DIRS, AppWindow, LauncherStyle, applications, chosen_launcher, chosen_launcher_size, home_directory,
    list_dir, load_icon, save_launcher_size,
};
use nook_ui::desktop::Entry;
use nook_ui::icons::Icon;
use nook_ui::strip::Strip;
use nook_ui::{Key, NodeId, ROOT, Response, Spec, Ui, icons};

const TILE_WIDTH: u32 = 100;
const PROMPT: &str = "Type to search";
const NOTHING: &str = "No applications found";
const EVERYTHING: &str = "All applications";
const GROUPS: [(&str, &Icon, &[&str]); 8] = [
    (
        "Internet",
        &icons::CATEGORY_INTERNET,
        &["Network", "WebBrowser", "Email"],
    ),
    ("Office", &icons::CATEGORY_OFFICE, &["Office"]),
    ("Graphics", &icons::CATEGORY_GRAPHICS, &["Graphics"]),
    (
        "Sound & Video",
        &icons::CATEGORY_MEDIA,
        &["AudioVideo", "Audio", "Video"],
    ),
    ("Games", &icons::CATEGORY_GAMES, &["Game"]),
    ("Development", &icons::CATEGORY_DEVELOPMENT, &["Development"]),
    ("Accessories", &icons::CATEGORY_ACCESSORIES, &["Utility", "TextEditor"]),
    ("System", &icons::CATEGORY_SYSTEM, &["System", "Settings"]),
];
const OTHER: &str = "Other";

pub enum Choice {
    Launch(Entry),
    Leave,
    Restart,
    PowerOff,
    Dismiss,
    Offer(Entry, i32, i32),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Ending {
    Restart,
    PowerOff,
}

impl Ending {
    const fn question(self) -> &'static str {
        match self {
            Self::Restart => "Restart the computer?",
            Self::PowerOff => "Shut down the computer?",
        }
    }

    const fn verb(self) -> &'static str {
        match self {
            Self::Restart => "Restart",
            Self::PowerOff => "Shut Down",
        }
    }
}

struct Launcher {
    node: NodeId,
    entry: Entry,
    group: &'static str,
}

struct Footer {
    actions: NodeId,
    leave: NodeId,
    restart: NodeId,
    power: NodeId,
    confirm: NodeId,
    question: NodeId,
    cancel: NodeId,
    agree: NodeId,
}

struct Parts {
    search: NodeId,
    list: NodeId,
    empty: NodeId,
    categories: Vec<(NodeId, &'static str)>,
    footer: Footer,
}

#[derive(Clone, Copy)]
struct Place {
    strip: Strip,
    gap: i32,
    margin: u32,
}

impl Place {
    fn area(self, size: (u32, u32)) -> Rect {
        let room = self.strip.clear().height.saturating_sub(2 * self.gap as u32);
        let outer = (size.0 + 2 * self.margin, size.1.min(room) + 2 * self.margin);
        let along = self.gap - self.margin as i32;
        self.strip.beside(outer, self.margin, self.gap, along)
    }
}

pub struct Menu<'c> {
    pub window: AppWindow<'c>,
    place: Place,
    style: LauncherStyle,
    size: (u32, u32),
    parts: Parts,
    launchers: Vec<Launcher>,
    group: &'static str,
    asking: Option<Ending>,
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

fn group_of(entry: &Entry) -> &'static str {
    GROUPS
        .iter()
        .find(|(_, _, names)| entry.categories.iter().any(|c| names.contains(&c.as_str())))
        .map_or(OTHER, |&(group, _, _)| group)
}

fn person() -> String {
    let home = home_directory().unwrap_or_default();
    let name = home.rsplit('/').find(|part| !part.is_empty()).unwrap_or("root");
    let mut letters = name.chars();
    letters
        .next()
        .map(|first| first.to_uppercase().chain(letters).collect())
        .unwrap_or_default()
}

fn footer(ui: &mut Ui) -> Footer {
    ui.add(ROOT, Spec::new("box").class("separator"));
    let actions = ui.add(ROOT, Spec::new("box").row().class("menu-footer"));
    ui.add(actions, Spec::label(&person()).class("person").grow(1).shrink());
    let action = |ui: &mut Ui, text: &str, icon| ui.add(actions, Spec::button(text).class("session").icon(icon));
    let leave = action(ui, "Log Out", &icons::LEAVE);
    let restart = action(ui, "Restart", &icons::REFRESH);
    let power = action(ui, "Shut Down", &icons::SHUT_DOWN);
    let confirm = ui.add(ROOT, Spec::new("box").row().class("menu-footer"));
    let question = ui.add(confirm, Spec::label("").class("person").grow(1).shrink());
    let cancel = ui.add(confirm, Spec::button("Cancel").class("session"));
    let agree = ui.add(confirm, Spec::button("").class("session").class("primary"));
    ui.set_hidden(confirm, true);
    Footer {
        actions,
        leave,
        restart,
        power,
        confirm,
        question,
        cancel,
        agree,
    }
}

fn build(ui: &mut Ui, style: LauncherStyle) -> Parts {
    ui.remove_children(ROOT);
    let search = ui.add(ROOT, Spec::label(PROMPT).class("search").icon(&icons::SEARCH));
    let (list, empty) = match style {
        LauncherStyle::Categories => {
            let body = ui.add(ROOT, Spec::new("box").row().class("menu-body").grow(1));
            ui.add(body, Spec::new("box").class("categories"));
            let side = ui.add(body, Spec::new("box").class("results").grow(1).shrink());
            let list = ui.add(side, Spec::new("list").class("launchers").scroll().grow(1));
            (list, ui.add(side, Spec::label(NOTHING).class("muted").class("empty")))
        }
        LauncherStyle::Grid => {
            let list = Spec::new("list").class("tiles").grid(TILE_WIDTH).scroll().grow(1);
            let list = ui.add(ROOT, list);
            (list, ui.add(ROOT, Spec::label(NOTHING).class("muted").class("empty")))
        }
    };
    ui.set_hidden(empty, true);
    Parts {
        search,
        list,
        empty,
        categories: Vec::new(),
        footer: footer(ui),
    }
}

fn add_launcher(ui: &mut Ui, style: LauncherStyle, list: NodeId, entry: &Entry) -> NodeId {
    let icon = load_icon(entry.icon.as_deref());
    match style {
        LauncherStyle::Categories => {
            let button = ui.add(list, Spec::button("").class("launcher").row());
            ui.add(button, Spec::image(&icon));
            let words = ui.add(button, Spec::new("box").class("words").grow(1).shrink());
            ui.add(words, Spec::label(&entry.name).shrink());
            let about = entry.comment.as_deref().or(entry.generic_name.as_deref());
            if let Some(about) = about {
                ui.add(words, Spec::label(about).class("hint").shrink());
            }
            button
        }
        LauncherStyle::Grid => {
            let button = ui.add(list, Spec::button("").class("tile"));
            ui.add(button, Spec::image(&icon));
            ui.add(button, Spec::label(&entry.name).wrap());
            button
        }
    }
}

impl<'c> Menu<'c> {
    pub fn new(connection: &'c Connection, strip: Strip, gap: i32, margin: u32) -> Result<Self, WindowError> {
        let place = Place { strip, gap, margin };
        let style = chosen_launcher();
        let size = chosen_launcher_size(style);
        let mut window = AppWindow::fixed(connection, Spec::new("menu"), place.area(size), margin)?;
        window.set_resizable(true);
        let ui = window.ui();
        ui.set_single_highlight();
        let parts = build(ui, style);
        window.set_layer(LAYER_PANEL)?;
        Ok(Self {
            window,
            place,
            style,
            size,
            parts,
            launchers: Vec::new(),
            group: EVERYTHING,
            asking: None,
            query: String::new(),
            catalog: Vec::new(),
            open: false,
        })
    }

    pub fn settle(&mut self, strip: Strip) -> Result<(), WindowError> {
        self.place.strip = strip;
        self.window.reshape(self.place.area(self.size))
    }

    fn rebuild(&mut self) -> Result<(), WindowError> {
        let style = chosen_launcher();
        let size = chosen_launcher_size(style);
        if size != self.size {
            self.size = size;
            self.window.reshape(self.place.area(size))?;
        }
        let catalog = catalog();
        if style == self.style && catalog == self.catalog && !self.launchers.is_empty() {
            return Ok(());
        }
        self.style = style;
        self.catalog = catalog;
        let mut entries = applications();
        entries.sort_by_key(|entry| entry.name.to_lowercase());
        let ui = self.window.ui();
        self.parts = build(ui, style);
        self.launchers = entries
            .into_iter()
            .map(|entry| Launcher {
                node: add_launcher(ui, style, self.parts.list, &entry),
                group: group_of(&entry),
                entry,
            })
            .collect();
        if style == LauncherStyle::Categories {
            self.list_categories();
        }
        println!("nook: {} applications in the menu", self.launchers.len());
        Ok(())
    }

    fn list_categories(&mut self) {
        let used = GROUPS
            .iter()
            .map(|&(group, icon, _)| (group, icon))
            .chain([(OTHER, &icons::CATEGORY_OTHER)])
            .filter(|&(group, _)| self.launchers.iter().any(|l| l.group == group));
        let names: Vec<(&'static str, &Icon)> = [(EVERYTHING, &icons::APPLICATIONS)].into_iter().chain(used).collect();
        let ui = self.window.ui();
        let body = ui.parent(self.parts.list).and_then(|side| ui.parent(side));
        let Some(column) = body.and_then(|body| ui.children(body).first().copied()) else {
            return;
        };
        self.parts.categories = names
            .into_iter()
            .map(|(name, icon)| (ui.add(column, Spec::item(name).icon(icon).class("category")), name))
            .collect();
    }

    fn filter(&mut self) {
        let shown = match self.query.is_empty() {
            true => String::from(PROMPT),
            false => self.query.clone(),
        };
        let group = match self.query.is_empty() {
            true => self.group,
            false => EVERYTHING,
        };
        let is_name = self.launchers.iter().any(|l| l.entry.is_named(&self.query));
        let ui = self.window.ui();
        ui.clear_highlight();
        ui.set_text(self.parts.search, &shown);
        ui.set_scroll(self.parts.list, 0);
        for &(node, name) in &self.parts.categories {
            ui.set_checked(node, name == group);
        }
        let mut any = false;
        for launcher in &self.launchers {
            let matches = match is_name {
                true => launcher.entry.is_named(&self.query),
                false => launcher.entry.matches(&self.query),
            };
            let visible = matches && (group == EVERYTHING || group == launcher.group);
            any |= visible;
            ui.set_hidden(launcher.node, !visible);
        }
        ui.set_hidden(self.parts.empty, any);
    }

    fn ask(&mut self, ending: Option<Ending>) {
        self.asking = ending;
        let footer = &self.parts.footer;
        let ui = self.window.ui();
        ui.clear_highlight();
        if let Some(ending) = ending {
            ui.set_text(footer.question, ending.question());
            ui.set_text(footer.agree, ending.verb());
        }
        ui.set_hidden(footer.actions, ending.is_some());
        ui.set_hidden(footer.confirm, ending.is_none());
    }

    pub fn show(&mut self) -> Result<(), WindowError> {
        self.rebuild()?;
        self.query.clear();
        self.group = EVERYTHING;
        self.ask(None);
        self.filter();
        self.open = true;
        self.window.show()?;
        if let Some(first) = self.launchers.first() {
            let frame = self.window.ui().frame(first.node);
            let at = self.window.on_screen(frame);
            println!(
                "nook: menu open, {} at {},{}",
                first.entry.name,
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

    fn visible(&mut self) -> Vec<NodeId> {
        let ui = self.window.ui();
        self.launchers
            .iter()
            .map(|l| l.node)
            .filter(|&node| !ui.is_hidden(node))
            .collect()
    }

    fn entry_of(&self, node: NodeId) -> Option<Entry> {
        self.launchers.iter().find(|l| l.node == node).map(|l| l.entry.clone())
    }

    fn step(&mut self, key: Key) {
        let nodes = self.visible();
        let ui = self.window.ui();
        let Some(first) = nodes.first() else {
            return;
        };
        let top = ui.frame(*first).y;
        let columns = nodes.iter().take_while(|&&n| ui.frame(n).y == top).count().max(1);
        let current = ui.highlighted().and_then(|at| nodes.iter().position(|&n| n == at));
        let next = match (current, key) {
            (None, _) => 0,
            (Some(i), Key::Left) => i.saturating_sub(1),
            (Some(i), Key::Right) => (i + 1).min(nodes.len() - 1),
            (Some(i), Key::Up) => i.checked_sub(columns).unwrap_or(i),
            (Some(i), _) => (i + columns).min(nodes.len() - 1),
        };
        ui.highlight(nodes[next]);
        ui.reveal(nodes[next]);
    }

    fn switch_group(&mut self, forward: bool) {
        let count = self.parts.categories.len();
        let Some(at) = self.parts.categories.iter().position(|&(_, name)| name == self.group) else {
            return;
        };
        let next = match forward {
            true => (at + 1) % count,
            false => (at + count - 1) % count,
        };
        self.group = self.parts.categories[next].1;
        self.query.clear();
        self.filter();
    }

    fn resize(&mut self, width: u32, height: u32) {
        self.size = (width, height);
        if let Err(e) = save_launcher_size(self.size) {
            println!("nook: cannot save the menu size: {e:?}");
        }
        self.size = chosen_launcher_size(self.style);
        if let Err(e) = self.window.reshape(self.place.area(self.size)) {
            println!("nook: cannot resize the menu: {e:?}");
        }
        println!("nook: menu is {}x{}", self.size.0, self.size.1);
    }

    fn clicked(&mut self, id: NodeId) -> Option<Choice> {
        let footer = &self.parts.footer;
        let (leave, restart, power) = (footer.leave, footer.restart, footer.power);
        let (cancel, agree) = (footer.cancel, footer.agree);
        if id == leave {
            return Some(Choice::Leave);
        }
        if id == restart {
            self.ask(Some(Ending::Restart));
        } else if id == power {
            self.ask(Some(Ending::PowerOff));
        } else if id == cancel {
            self.ask(None);
        } else if id == agree {
            return self.asking.map(|ending| match ending {
                Ending::Restart => Choice::Restart,
                Ending::PowerOff => Choice::PowerOff,
            });
        }
        self.entry_of(id).map(Choice::Launch)
    }

    pub fn respond(&mut self, response: Response) -> Option<Choice> {
        match response {
            Response::Clicked(id) => self.clicked(id),
            Response::Secondary(node, x, y) => {
                let entry = self.entry_of(node?)?;
                let at = self.window.on_screen(Rect::new(x, y, 0, 0));
                Some(Choice::Offer(entry, at.x, at.y))
            }
            Response::Resized(width, height) => {
                self.resize(width, height);
                None
            }
            Response::Selected(id) => {
                let chosen = self.parts.categories.iter().find(|&&(node, _)| node == id);
                if let Some(&(_, name)) = chosen {
                    self.group = name;
                    self.query.clear();
                    self.filter();
                }
                None
            }
            Response::Close | Response::Escaped if self.asking.is_some() => {
                self.ask(None);
                None
            }
            Response::Close | Response::Escaped => Some(Choice::Dismiss),
            Response::Key(Key::Enter) => {
                let first = self.visible().first().copied()?;
                self.entry_of(first).map(Choice::Launch)
            }
            Response::Key(Key::Left) if self.style == LauncherStyle::Categories => {
                self.switch_group(false);
                None
            }
            Response::Key(Key::Right) if self.style == LauncherStyle::Categories => {
                self.switch_group(true);
                None
            }
            Response::Key(key @ (Key::Up | Key::Down | Key::Left | Key::Right)) => {
                self.step(key);
                None
            }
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
