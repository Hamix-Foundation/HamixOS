use alloc::vec::Vec;

use hxrt::println;
use nook_ui::app::{config_value, save_setting};
use nook_ui::{NodeId, Spec, Ui};

pub struct Toggle {
    pub switch: NodeId,
    key: &'static str,
    on_value: &'static str,
    off_value: &'static str,
}

impl Toggle {
    pub fn save(&self, on: bool) {
        let value = if on { self.on_value } else { self.off_value };
        match save_setting(self.key, value) {
            Ok(()) => println!("nook-settings: {} = {value}", self.key),
            Err(e) => println!("nook-settings: cannot save {}: {e:?}", self.key),
        }
    }
}

struct Choice {
    text: &'static str,
    hint: &'static str,
    key: &'static str,
    on_value: &'static str,
    off_value: &'static str,
}

fn add(ui: &mut Ui, rows: NodeId, choice: &Choice) -> Toggle {
    let row = ui.add(rows, Spec::new("box").class("list-row").row());
    let words = ui.add(row, Spec::new("box").grow(1));
    ui.add(words, Spec::label(choice.text));
    ui.add(words, Spec::label(choice.hint).class("hint"));
    let on = config_value(choice.key).is_none_or(|v| v != choice.off_value);
    let switch = ui.add_switch(row, "", on);
    Toggle {
        switch,
        key: choice.key,
        on_value: choice.on_value,
        off_value: choice.off_value,
    }
}

pub fn build(ui: &mut Ui, page: NodeId) -> Vec<Toggle> {
    ui.add(page, Spec::label("Desktop").class("section-title"));
    let rows = ui.add(page, Spec::new("box").class("rows"));
    let icons = add(
        ui,
        rows,
        &Choice {
            text: "Show icons on the desktop",
            hint: "Files, folders and launchers from ~/Desktop",
            key: "desktop-icons",
            on_value: "yes",
            off_value: "no",
        },
    );
    ui.add(page, Spec::label("Panel").class("section-title"));
    let rows = ui.add(page, Spec::new("box").class("rows"));
    let clock = add(
        ui,
        rows,
        &Choice {
            text: "24-hour clock",
            hint: "Show 14:30 instead of 2:30 PM",
            key: "clock",
            on_value: "24h",
            off_value: "12h",
        },
    );
    alloc::vec![icons, clock]
}
