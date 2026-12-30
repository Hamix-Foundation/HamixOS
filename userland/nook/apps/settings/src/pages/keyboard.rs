use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use hxrt::println;
use nook_ui::app::{chosen_layouts, chosen_shortcut, save_layouts, save_shortcut};
use nook_ui::{Layout, LayoutNumber, MAX_LAYOUTS, NodeId, Response, Shortcut, Spec, Ui};

use super::rows;

const NOTE: &str = "The button on the panel shows the current layout and switches it too.";

pub struct KeyboardPage {
    trial: NodeId,
    shortcuts: Vec<NodeId>,
    switches: Vec<(NodeId, LayoutNumber)>,
    chosen: Vec<LayoutNumber>,
}

fn every_layout() -> impl Iterator<Item = LayoutNumber> {
    (0..Layout::all().len()).filter_map(|n| LayoutNumber::new(n as u8))
}

impl KeyboardPage {
    pub fn build(ui: &mut Ui, page: NodeId) -> Self {
        let (chosen, current) = (chosen_layouts(), chosen_shortcut());
        ui.add(page, Spec::label(NOTE).class("hint").wrap());
        let trial = ui.add(page, Spec::entry("").placeholder("Type here to try the layouts"));
        let list = rows::section(ui, page, "Switch the layout with");
        let shortcuts = Shortcut::ALL
            .iter()
            .map(|&s| ui.add_radio_row(list, s.name(), "", s == current))
            .collect();
        let list = rows::section(ui, page, &format!("Layouts, {MAX_LAYOUTS} at most"));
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
        Self {
            trial,
            shortcuts,
            switches,
            chosen,
        }
    }

    pub fn spots(&self) -> Vec<(String, NodeId)> {
        let shortcuts = Shortcut::ALL.iter().zip(&self.shortcuts);
        let shortcuts = shortcuts.map(|(s, &node)| (format!("switch {}", s.id()), node));
        let trial = [(String::from("keyboard trial"), self.trial)];
        trial.into_iter().chain(shortcuts).collect()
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
            Ok(()) => self.chosen = wanted,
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
