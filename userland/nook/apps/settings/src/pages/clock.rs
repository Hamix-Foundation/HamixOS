use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use hxrt::println;
use nook_ui::app::{config_value, save_setting};
use nook_ui::zones::{DEFAULT_ZONE, ZONE_KEY, ZONES, Zone};
use nook_ui::{NodeId, Response, Ui};

use super::Page;
use super::rows::{self, Link};

const FORMAT_KEY: &str = "clock";
const FORMATS: [&str; 2] = ["24h", "12h"];

pub struct ClockPage {
    zone: Link,
    formats: Vec<NodeId>,
    choices: Vec<NodeId>,
}

impl ClockPage {
    pub fn build(ui: &mut Ui, page: NodeId, zones: NodeId) -> Self {
        let saved = config_value(ZONE_KEY).as_deref().and_then(Zone::named);
        let chosen = saved.unwrap_or(DEFAULT_ZONE);
        let rows = rows::group(ui, page);
        let zone = rows::link(ui, rows, "Time zone");
        zone.show(ui, chosen.title);
        let is_short = usize::from(config_value(FORMAT_KEY).as_deref() == Some(FORMATS[1]));
        let formats = rows::choice(ui, rows, "Clock on the panel", &["14:30", "2:30 PM"], Some(is_short));
        let list = rows::group(ui, zones);
        let choices = ZONES
            .iter()
            .map(|zone| ui.add_radio_row(list, zone.title, zone.hint, zone.id == chosen.id))
            .collect();
        Self { zone, formats, choices }
    }

    pub fn spots(&self) -> Vec<(String, NodeId)> {
        alloc::vec![(String::from("time zone"), self.zone.row)]
    }

    pub fn zone_spots(&self) -> Vec<(String, NodeId)> {
        let zones = ZONES.iter().zip(&self.choices);
        zones.map(|(zone, &node)| (format!("zone {}", zone.id), node)).collect()
    }

    pub fn leads_to(&self, id: NodeId) -> Option<Page> {
        (id == self.zone.row).then_some(Page::Zones)
    }

    pub fn respond(&self, ui: &mut Ui, response: Response) -> bool {
        let Response::Toggled(id, true) = response else {
            return false;
        };
        let place = |nodes: &[NodeId]| nodes.iter().position(|&node| node == id);
        let (key, value) = if let Some(index) = place(&self.formats) {
            (FORMAT_KEY, FORMATS[index])
        } else if let Some(index) = place(&self.choices) {
            self.zone.show(ui, ZONES[index].title);
            (ZONE_KEY, ZONES[index].id)
        } else {
            return false;
        };
        match save_setting(key, value) {
            Ok(()) => println!("nook-settings: {key} = {value}"),
            Err(e) => println!("nook-settings: cannot save {key}: {e:?}"),
        }
        true
    }
}
