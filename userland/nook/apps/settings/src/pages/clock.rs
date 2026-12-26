use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use hxrt::println;
use nook_ui::app::{config_value, save_setting};
use nook_ui::zones::{DEFAULT_ZONE, ZONE_KEY, ZONES, Zone};
use nook_ui::{NodeId, Response, Spec, Ui};

use super::rows;

const NOTE: &str = "The clock is set over the network. Programs that are already open keep the old time zone.";

pub struct ClockPage {
    choices: Vec<NodeId>,
}

impl ClockPage {
    pub fn build(ui: &mut Ui, page: NodeId) -> Self {
        ui.add(page, Spec::label(NOTE).class("hint").wrap());
        let list = rows::section(ui, page, "Time zone");
        let saved = config_value(ZONE_KEY).as_deref().and_then(Zone::named);
        let chosen = saved.unwrap_or(DEFAULT_ZONE).id;
        let choices = ZONES
            .iter()
            .map(|zone| ui.add_radio_row(list, zone.title, zone.hint, zone.id == chosen))
            .collect();
        Self { choices }
    }

    pub fn spots(&self) -> Vec<(String, NodeId)> {
        let zones = ZONES.iter().zip(&self.choices);
        zones.map(|(zone, &node)| (format!("zone {}", zone.id), node)).collect()
    }

    pub fn respond(&self, response: Response) -> bool {
        let Response::Toggled(id, true) = response else {
            return false;
        };
        let Some(index) = self.choices.iter().position(|&choice| choice == id) else {
            return false;
        };
        match save_setting(ZONE_KEY, ZONES[index].id) {
            Ok(()) => println!("nook-settings: timezone = {}", ZONES[index].id),
            Err(e) => println!("nook-settings: cannot save the time zone: {e:?}"),
        }
        true
    }
}
