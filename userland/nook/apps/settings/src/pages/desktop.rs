use alloc::string::String;
use alloc::vec::Vec;

use hxproto::window::MAX_DESKTOPS;
use hxrt::println;
use nook_ui::app::{
    chosen_effects, config_value, save_desktops, save_lifting, save_setting, save_snapping, save_switcher,
    snaps_windows,
};
use nook_ui::{NodeId, Response, Spec, Ui};

use super::rows;

const ICONS_KEY: &str = "desktop-icons";
const OFF: &str = "no";
const ON: &str = "yes";
const SHORTCUTS: [(&str, &str); 3] = [
    ("Go to a desktop", "Super + 1…9"),
    ("Take the window along", "Super + Shift + 1…9"),
    ("Show every desktop", "Super + Tab"),
];

pub struct DesktopPage {
    icons: NodeId,
    counts: Vec<NodeId>,
    snaps: NodeId,
    lifts: NodeId,
    scopes: Vec<NodeId>,
}

impl DesktopPage {
    pub fn build(ui: &mut Ui, page: NodeId) -> Self {
        let rows = rows::group(ui, page);
        let is_on = config_value(ICONS_KEY).is_none_or(|value| value != OFF);
        let hint = "Files, folders and launchers from ~/Desktop";
        let icons = rows::switch(ui, rows, "Show icons on the desktop", hint, is_on);
        let rows = rows::section(ui, page, "Windows");
        let hint = "Drag to a side for a half, to the top for the whole screen";
        let snaps = rows::switch(ui, rows, "Snap windows to the edges", hint, snaps_windows());
        let scope = usize::from(chosen_effects().switches_everywhere);
        let names = ["This desktop", "Every desktop"];
        let scopes = rows::choice(ui, rows, "Alt + Tab shows", &names, Some(scope));
        let rows = rows::section(ui, page, "Virtual desktops");
        let names: Vec<String> = (1..=MAX_DESKTOPS).map(|count| alloc::format!("{count}")).collect();
        let names: Vec<&str> = names.iter().map(String::as_str).collect();
        let current = usize::from(chosen_effects().desktops) - 1;
        let counts = rows::choice(ui, rows, "How many", &names, Some(current));
        let hint = "A window under the pointer grows a little and shows its title";
        let lifts = rows::switch(
            ui,
            rows,
            "Highlight windows in the overview",
            hint,
            chosen_effects().lifts_windows,
        );
        for (action, keys) in SHORTCUTS {
            let row = rows::row(ui, rows, action, "");
            ui.add(row, Spec::label(keys).class("value"));
        }
        Self {
            icons,
            counts,
            snaps,
            lifts,
            scopes,
        }
    }

    pub fn spots(&self) -> Vec<(String, NodeId)> {
        let own = [
            ("snapping", self.snaps),
            ("lifting", self.lifts),
            ("switch everywhere", self.scopes[1]),
        ];
        let own = own.map(|(name, node)| (String::from(name), node));
        let counts = (1..).zip(&self.counts);
        let counts = counts.map(|(n, &node)| (alloc::format!("desktops {n}"), node));
        counts.chain(own).collect()
    }

    pub fn respond(&self, response: Response) -> bool {
        let Response::Toggled(id, on) = response else {
            return false;
        };
        if id == self.icons {
            let value = if on { ON } else { OFF };
            match save_setting(ICONS_KEY, value) {
                Ok(()) => println!("nook-settings: {ICONS_KEY} = {value}"),
                Err(e) => println!("nook-settings: cannot save {ICONS_KEY}: {e:?}"),
            }
            return true;
        }
        if id == self.snaps {
            match save_snapping(on) {
                Ok(()) => println!("nook-settings: snapping {on}"),
                Err(e) => println!("nook-settings: cannot save the snapping: {e:?}"),
            }
            return true;
        }
        if id == self.lifts {
            match save_lifting(on) {
                Ok(()) => println!("nook-settings: lifting {on}"),
                Err(e) => println!("nook-settings: cannot save the lifting: {e:?}"),
            }
            return true;
        }
        if let Some(scope) = self.scopes.iter().position(|&scope| scope == id) {
            match save_switcher(scope == 1) {
                Ok(()) => println!("nook-settings: switcher over every desktop {}", scope == 1),
                Err(e) => println!("nook-settings: cannot save the switcher: {e:?}"),
            }
            return true;
        }
        let Some(index) = self.counts.iter().position(|&count| count == id) else {
            return false;
        };
        match save_desktops(index as u8 + 1) {
            Ok(()) => println!("nook-settings: {} desktops", index + 1),
            Err(e) => println!("nook-settings: cannot save the desktops: {e:?}"),
        }
        true
    }
}
