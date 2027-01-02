use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use hxrt::println;
use nook_ui::app::{
    FileError, applications, chosen_edge, chosen_panel, chosen_size, load_icon, panel_hides, save_edge, save_hiding,
    save_panel, save_size,
};
use nook_ui::desktop::Entry;
use nook_ui::panel::{Edge, Item, Panel, Size};
use nook_ui::{NodeId, Response, Role, Spec, Ui, icons};

use super::Page;
use super::rows::{self, Link};

struct Row {
    row: NodeId,
    style: NodeId,
    up: NodeId,
    down: NodeId,
    remove: NodeId,
}

pub struct PanelPage {
    panel: Panel,
    programs: Vec<Entry>,
    edges: Vec<NodeId>,
    sizes: Vec<NodeId>,
    hides: NodeId,
    add: Link,
    reset: NodeId,
    list: NodeId,
    rows: Vec<Row>,
    offers: NodeId,
    offered: Vec<(NodeId, Item)>,
}

fn report<T>(saved: Result<(), FileError>, what: &str, value: T)
where
    T: core::fmt::Display,
{
    match saved {
        Ok(()) => println!("nook-settings: {what} {value}"),
        Err(e) => println!("nook-settings: cannot save the {what}: {e:?}"),
    }
}

impl PanelPage {
    pub fn build(ui: &mut Ui, page: NodeId, offers: NodeId) -> Self {
        let group = rows::group(ui, page);
        let names = Edge::ALL.map(Edge::name);
        let current = Edge::ALL.iter().position(|&edge| edge == chosen_edge());
        let edges = rows::choice(ui, group, "Position", &names, current);
        let names = Size::ALL.map(Size::name);
        let current = Size::ALL.iter().position(|&size| size == chosen_size());
        let sizes = rows::choice(ui, group, "Thickness", &names, current);
        let hint = "It slides away and comes back when the pointer touches the edge";
        let hides = rows::switch(ui, group, "Hide when not in use", hint, panel_hides());
        let add = rows::link(ui, group, "Add an item");
        let defaults = rows::row(ui, group, "Put the usual items back", "");
        let reset = ui.add(defaults, Spec::button("Restore Defaults"));
        ui.add(page, Spec::label("Items, in order").class("section-title"));
        let list = ui.add(page, Spec::new("box").class("rows"));
        let mut built = Self {
            panel: chosen_panel(),
            programs: applications(),
            edges,
            sizes,
            hides,
            add,
            reset,
            list,
            rows: Vec::new(),
            offers,
            offered: Vec::new(),
        };
        built.rebuild(ui);
        built
    }

    fn program(&self, item: &Item) -> Option<&Entry> {
        self.programs.iter().find(|known| item.is_program(&known.id))
    }

    fn rebuild(&mut self, ui: &mut Ui) {
        ui.remove_children(self.list);
        let count = self.panel.items().len();
        let rows = self.panel.items().iter().enumerate().map(|(index, item)| {
            let (name, about, icon) = match (self.program(item), item) {
                (Some(program), _) => {
                    let about = program.comment.as_deref().unwrap_or(item.about());
                    (program.name.as_str().into(), about, load_icon(program.icon.as_deref()))
                }
                (None, Item::Program(_)) => (item.name(), "Not installed", item.icon().clone()),
                _ => (item.name(), item.about(), item.icon().clone()),
            };
            let row = Spec::new("box").class("list-row").class("panel-item").row();
            let row = ui.add(self.list, row.draggable().drop_target());
            ui.add(row, Spec::image(&icon));
            let words = ui.add(row, Spec::new("box").class("words").grow(1).shrink());
            ui.add(words, Spec::label(&name));
            ui.add(words, Spec::label(about).class("hint").shrink());
            let choices = item.choices();
            let style = match choices.is_empty() {
                true => NodeId::NONE,
                false => {
                    let middle = ui.add(row, Spec::new("box"));
                    ui.add(middle, Spec::new("box").grow(1));
                    let style = ui.add_dropdown(middle, &choices, item.choice());
                    ui.add(middle, Spec::new("box").grow(1));
                    style
                }
            };
            let mut tool = |icon, tip: &str, is_on: bool| {
                let spec = Spec::button("").class("tool").icon(icon).tooltip(tip);
                ui.add(row, spec.disabled(!is_on))
            };
            Row {
                row,
                style,
                up: tool(&icons::UP, "Move towards the start", index > 0),
                down: tool(&icons::EXPAND, "Move towards the end", index + 1 < count),
                remove: tool(&icons::DELETE, "Remove", count > 1),
            }
        });
        self.rows = rows.collect();
        self.offer(ui);
    }

    fn offer(&mut self, ui: &mut Ui) {
        ui.remove_children(self.offers);
        self.offered.clear();
        let parts = rows::section(ui, self.offers, "Parts");
        let absent = self.panel.absent();
        for item in absent {
            let node = add_offer(ui, parts, item.icon(), &item.name(), item.about());
            self.offered.push((node, item));
        }
        let programs = rows::section(ui, self.offers, "Programs");
        for program in &self.programs {
            let item = Item::program(&program.id);
            if self.panel.holds(&item) {
                continue;
            }
            let icon = load_icon(program.icon.as_deref());
            let about = program.comment.as_deref().unwrap_or("");
            self.offered
                .push((add_offer(ui, programs, &icon, &program.name, about), item));
        }
    }

    pub fn refresh(&mut self, ui: &mut Ui) -> bool {
        let chosen = chosen_panel();
        let has_changed = chosen != self.panel;
        if has_changed {
            self.panel = chosen;
            self.rebuild(ui);
        }
        has_changed
    }

    pub fn spots(&self) -> Vec<(String, NodeId)> {
        let edges = Edge::ALL.iter().zip(&self.edges);
        let edges = edges.map(|(edge, &node)| (format!("taskbar {}", edge.id()), node));
        let sizes = Size::ALL.iter().zip(&self.sizes);
        let sizes = sizes.map(|(size, &node)| (format!("taskbar {}", size.id()), node));
        let rows = self.panel.items().iter().zip(&self.rows);
        let rows = rows.flat_map(|(item, row)| {
            [
                (format!("item {}", item.name()), row.row),
                (format!("raise {}", item.name()), row.up),
            ]
        });
        let own = [
            (String::from("taskbar add"), self.add.row),
            (String::from("taskbar reset"), self.reset),
            (String::from("taskbar hiding"), self.hides),
        ];
        edges.chain(sizes).chain(own).chain(rows).collect()
    }

    pub fn item_spots(&self) -> Vec<(String, NodeId)> {
        let offered = self.offered.iter();
        offered
            .map(|(node, item)| (format!("offer {}", item.name()), *node))
            .collect()
    }

    fn keep(&mut self, ui: &mut Ui) -> Option<Page> {
        report(save_panel(&self.panel), "taskbar", self.panel.text());
        self.rebuild(ui);
        Some(Page::Panel)
    }

    fn respond_to_row(&mut self, ui: &mut Ui, response: Response) -> Option<bool> {
        let index_of = |id: NodeId, part: fn(&Row) -> NodeId| self.rows.iter().position(|row| part(row) == id);
        match response {
            Response::Dropped(from, to) => {
                let (from, to) = (index_of(from, |row| row.row)?, index_of(to, |row| row.row)?);
                Some(self.panel.carry(from, to))
            }
            Response::Changed(id) => {
                let index = index_of(id, |row| row.style)?;
                Some(self.panel.choose(index, ui.chosen(id)?))
            }
            Response::Clicked(id) => {
                if let Some(index) = index_of(id, |row| row.up) {
                    return Some(self.panel.carry(index, index.checked_sub(1)?));
                }
                if let Some(index) = index_of(id, |row| row.down) {
                    return Some(self.panel.carry(index, index + 1));
                }
                let index = index_of(id, |row| row.remove)?;
                Some(self.panel.remove(index))
            }
            _ => None,
        }
    }

    pub fn respond(&mut self, ui: &mut Ui, response: Response) -> Option<Page> {
        if let Some(has_changed) = self.respond_to_row(ui, response) {
            return match has_changed {
                true => self.keep(ui),
                false => Some(Page::Panel),
            };
        }
        match response {
            Response::Toggled(id, hides) if id == self.hides => {
                report(save_hiding(hides), "taskbar hiding", hides);
                Some(Page::Panel)
            }
            Response::Toggled(id, _) => {
                if let Some(index) = self.edges.iter().position(|&edge| edge == id) {
                    let edge = Edge::ALL[index];
                    report(save_edge(edge), "taskbar edge", edge.id());
                    return Some(Page::Panel);
                }
                let size = Size::ALL[self.sizes.iter().position(|&size| size == id)?];
                report(save_size(size), "taskbar size", size.id());
                Some(Page::Panel)
            }
            Response::Clicked(id) if id == self.add.row => Some(Page::PanelItems),
            Response::Clicked(id) if id == self.reset => {
                self.panel = Panel::default();
                self.keep(ui)
            }
            Response::Clicked(id) => {
                let (_, item) = self.offered.iter().find(|(node, _)| *node == id)?;
                let item = item.clone();
                let place = self.panel.usual_place(&item);
                match self.panel.insert(place, item) {
                    true => self.keep(ui),
                    false => Some(Page::PanelItems),
                }
            }
            _ => None,
        }
    }
}

fn add_offer(ui: &mut Ui, rows: NodeId, icon: &icons::Icon, name: &str, about: &str) -> NodeId {
    let row = Spec::new("button")
        .role(Role::Button)
        .class("list-row")
        .class("panel-item");
    let row = ui.add(rows, row.row());
    ui.add(row, Spec::image(icon));
    let words = ui.add(row, Spec::new("box").class("words").grow(1).shrink());
    ui.add(words, Spec::label(name));
    if !about.is_empty() {
        ui.add(words, Spec::label(about).class("hint").shrink());
    }
    row
}
