use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use hxproto::battery::Battery;
use hxrt::println;
use nook_ui::app::{config_value, save_setting};
use nook_ui::system::{BATTERY_KEY, BatteryStyle, Charge, POWER_BUTTON_KEY, Power, PowerButton, REST_KEY};
use nook_ui::{NodeId, Response, Spec, Ui};

use super::rows;

const REST_MINUTES: [&str; 5] = ["0", "5", "10", "20", "30"];
const REST_NAMES: [&str; 5] = ["Never", "5 min", "10 min", "20 min", "30 min"];
const MILLIWATT_HOURS: u32 = 1000;

struct Choice {
    key: &'static str,
    values: Vec<&'static str>,
    nodes: Vec<NodeId>,
}

impl Choice {
    fn build(
        ui: &mut Ui,
        rows: NodeId,
        text: &str,
        key: &'static str,
        values: Vec<&'static str>,
        names: &[&str],
    ) -> Self {
        let current = config_value(key);
        let chosen = values.iter().position(|&value| current.as_deref() == Some(value));
        let nodes = rows::choice(ui, rows, text, names, Some(chosen.unwrap_or(0)));
        Self { key, values, nodes }
    }

    fn respond(&self, id: NodeId) -> bool {
        let Some(at) = self.nodes.iter().position(|&node| node == id) else {
            return false;
        };
        match save_setting(self.key, self.values[at]) {
            Ok(()) => println!("nook-settings: {} = {}", self.key, self.values[at]),
            Err(e) => println!("nook-settings: cannot save {}: {e:?}", self.key),
        }
        true
    }

    fn spots(&self) -> impl Iterator<Item = (String, NodeId)> + '_ {
        let named = self.values.iter().zip(&self.nodes);
        named.map(|(value, &node)| (format!("{} {value}", self.key), node))
    }
}

struct Gauges {
    status: NodeId,
    level: NodeId,
    flow: NodeId,
    health: NodeId,
    cycles: NodeId,
}

pub struct PowerPage {
    power: Option<Power>,
    gauges: Option<Gauges>,
    shown: Vec<Battery>,
    choices: Vec<Choice>,
}

impl PowerPage {
    pub fn build(ui: &mut Ui, page: NodeId) -> Self {
        let power = Power::connect();
        let charge = power.as_ref().and_then(Power::charge);
        let mut choices = Vec::new();
        let gauges = charge.map(|_| {
            let rows = rows::group(ui, page);
            let row = rows::row(ui, rows, "Battery", "");
            let level = ui.add_progress(row, 0, 100);
            ui.set_class(level, "wide", true);
            let status = ui.add(row, Spec::label("").class("value"));
            let flow = rows::value(ui, rows, "Now");
            let health = rows::value(ui, rows, "Health");
            let cycles = rows::value(ui, rows, "Charge cycles");
            let values = BatteryStyle::ALL.map(BatteryStyle::name).to_vec();
            let names = ["With percent", "Icon only", "Hidden"];
            let text = "On the taskbar";
            choices.push(Choice::build(ui, rows, text, BATTERY_KEY, values, &names));
            Gauges {
                status,
                level,
                flow,
                health,
                cycles,
            }
        });
        let rows = rows::section(ui, page, "Screen and buttons");
        let text = "Turn the screen off after";
        choices.push(Choice::build(
            ui,
            rows,
            text,
            REST_KEY,
            REST_MINUTES.to_vec(),
            &REST_NAMES,
        ));
        let values = PowerButton::ALL.map(PowerButton::name).to_vec();
        let names = ["Shuts down", "Leaves the session", "Does nothing"];
        choices.push(Choice::build(
            ui,
            rows,
            "The power button",
            POWER_BUTTON_KEY,
            values,
            &names,
        ));
        let mut built = Self {
            power,
            gauges,
            shown: Vec::new(),
            choices,
        };
        built.refresh(ui);
        built
    }

    pub fn refresh(&mut self, ui: &mut Ui) {
        let (Some(power), Some(gauges)) = (&self.power, &self.gauges) else {
            return;
        };
        let Some(supply) = power.supply() else {
            return;
        };
        let batteries = power.batteries(&supply);
        let Some(charge) = Charge::of(&supply, &batteries).filter(|_| batteries != self.shown) else {
            return;
        };
        ui.set_text(gauges.status, &charge.describe());
        ui.set_level(gauges.level, charge.percent.into());
        ui.set_text(gauges.flow, &charge.describe_power());
        let health = batteries.iter().map(|battery| {
            let watt_hours = battery.full / MILLIWATT_HOURS;
            format!("{}% ({watt_hours} Wh)", battery.health)
        });
        ui.set_text(gauges.health, &health.collect::<Vec<_>>().join(", "));
        let cycles = batteries.iter().map(|battery| match battery.cycles {
            0 => String::from("not reported"),
            cycles => format!("{cycles}"),
        });
        ui.set_text(gauges.cycles, &cycles.collect::<Vec<_>>().join(", "));
        self.shown = batteries;
    }

    pub fn spots(&self) -> Vec<(String, NodeId)> {
        self.choices.iter().flat_map(Choice::spots).collect()
    }

    pub fn respond(&self, response: Response) -> bool {
        let Response::Toggled(id, _) = response else {
            return false;
        };
        self.choices.iter().any(|choice| choice.respond(id))
    }
}
