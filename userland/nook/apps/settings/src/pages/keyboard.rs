use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use hxrt::println;
use nook_ui::app::{chosen_layouts, chosen_shortcut, save_layouts, save_shortcut};
use nook_ui::{Layout, LayoutNumber, MAX_LAYOUTS, NodeId, Response, Shortcut, Spec, Ui};

use super::Page;
use super::rows::{self, Link};

pub struct KeyboardPage {
    link: Link,
    trial: NodeId,
    shortcuts: Vec<NodeId>,
    switches: Vec<(NodeId, LayoutNumber)>,
    chosen: Vec<LayoutNumber>,
}

fn every_layout() -> impl Iterator<Item = LayoutNumber> {
    (0..Layout::all().len()).filter_map(|n| LayoutNumber::new(n as u8))
}

impl KeyboardPage {
    pub fn build(ui: &mut Ui, page: NodeId, layouts: NodeId) -> Self {
        let (chosen, current) = (chosen_layouts(), chosen_shortcut());
        let rows = rows::group(ui, page);
        let link = rows::link(ui, rows, "Layouts");
        let row = rows::row(ui, rows, "Try them", "");
        let trial = ui.add(row, Spec::entry("").placeholder("Type here").class("trial"));
        let list = rows::section(ui, page, "Switch the layout with");
        let shortcuts = Shortcut::ALL
            .iter()
            .map(|&s| ui.add_radio_row(list, s.name(), "", s == current))
            .collect();
        let list = rows::section(ui, layouts, &format!("{MAX_LAYOUTS} at most"));
        let rest = every_layout().filter(|l| !chosen.contains(l));
        let switches = chosen
            .iter()
            .copied()
            .chain(rest)
            .map(|number| {
                let layout = number.layout();
                let is_on = chosen.contains(&number);
                (rows::switch(ui, list, layout.name, layout.short, is_on), number)
            })
            .collect();
        let built = Self {
            link,
            trial,
            shortcuts,
            switches,
            chosen,
        };
        built.show_chosen(ui);
        built
    }

    fn show_chosen(&self, ui: &mut Ui) {
        let names: Vec<&str> = self.chosen.iter().map(|l| l.layout().name).collect();
        self.link.show(ui, &names.join(", "));
    }

    pub fn leads_to(&self, id: NodeId) -> Option<Page> {
        (id == self.link.row).then_some(Page::Layouts)
    }

    pub fn spots(&self) -> Vec<(String, NodeId)> {
        let shortcuts = Shortcut::ALL.iter().zip(&self.shortcuts);
        let shortcuts = shortcuts.map(|(s, &node)| (format!("switch {}", s.id()), node));
        let own = [
            (String::from("keyboard trial"), self.trial),
            (String::from("layout list"), self.link.row),
        ];
        own.into_iter().chain(shortcuts).collect()
    }

    pub fn layout_spots(&self) -> Vec<(String, NodeId)> {
        let named = |&(node, number): &(NodeId, LayoutNumber)| (format!("layout {}", number.layout().id), node);
        self.switches.iter().map(named).collect()
    }

    fn turn(&mut self, ui: &mut Ui, switch: NodeId, layout: LayoutNumber, on: bool) {
        let mut wanted = self.chosen.clone();
        wanted.retain(|l| *l != layout);
        if on {
            wanted.push(layout);
        }
        if wanted.is_empty() || wanted.len() > MAX_LAYOUTS {
            ui.set_checked(switch, !on);
            return;
        }
        match save_layouts(&wanted) {
            Ok(()) => {
                self.chosen = wanted;
                self.show_chosen(ui);
                let ids: Vec<&str> = self.chosen.iter().map(|l| l.layout().id).collect();
                println!("nook-settings: layouts {}", ids.join(" "));
            }
            Err(e) => {
                println!("nook-settings: cannot save the layouts: {e:?}");
                ui.set_checked(switch, !on);
            }
        }
    }

    pub fn respond(&mut self, ui: &mut Ui, response: Response) -> bool {
        match response {
            Response::Changed(id) if id == self.trial => {
                println!("nook-settings: tried {}", ui.text(id));
                true
            }
            Response::Toggled(id, on) => {
                if let Some(&(switch, layout)) = self.switches.iter().find(|(s, _)| *s == id) {
                    self.turn(ui, switch, layout, on);
                    return true;
                }
                let Some(index) = self.shortcuts.iter().position(|&s| s == id).filter(|_| on) else {
                    return false;
                };
                let shortcut = Shortcut::ALL[index];
                match save_shortcut(shortcut) {
                    Ok(()) => println!("nook-settings: layouts switch with {}", shortcut.id()),
                    Err(e) => println!("nook-settings: cannot save the shortcut: {e:?}"),
                }
                true
            }
            _ => false,
        }
    }
}
