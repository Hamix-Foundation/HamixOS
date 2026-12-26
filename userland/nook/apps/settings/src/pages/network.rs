use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use hxproto::net::{LINK_WIRELESS, Link, RADIO_SCANNING, SECURITY_OPEN, SECURITY_UNSUPPORTED, Station};
use hxrt::println;
use nook_ui::app::{config_value, save_setting};
use nook_ui::system::{self, Mode, Network, Scan};
use nook_ui::{NodeId, Response, Spec, Ui};

use super::rows;

const KIB: u64 = 1024;
const MODE_KEY: &str = "network-mode";
const WIRELESS_CHOSEN: &str = "wireless";
const MODES: [(Mode, &str, &str); 3] = [
    (Mode::Wireless, "Wi-Fi", "Connect to a wireless network"),
    (Mode::Wired, "Ethernet", "Use a network cable"),
    (Mode::Off, "Off", "Disconnect from every network"),
];
const NO_ADAPTER: &str = "No wireless adapter was found. Wi-Fi needs a supported adapter; this computer has none.";
const SCAN_FAILED: &str = "The wireless adapter could not search for networks.";
const JOIN_FAILED: &str = "Could not connect. A password has 8 to 63 characters.";
const LEAVE_FAILED: &str = "Could not disconnect.";
const QUALITY_STEP: u8 = 10;
const NOTHING_FOUND: &str = "No wireless networks are in range.";
const OFF_TEXT: &str = "Networking is off. Programs cannot reach other computers until you choose Wi-Fi or Ethernet.";

struct Wired {
    panel: NodeId,
    interface: NodeId,
    hardware: NodeId,
    address: NodeId,
    gateway: NodeId,
    dns: NodeId,
    received: NodeId,
    sent: NodeId,
}

struct Wireless {
    panel: NodeId,
    search: NodeId,
    message: NodeId,
    list: NodeId,
    stations: Vec<(NodeId, Station)>,
    join: NodeId,
    join_title: NodeId,
    passphrase: NodeId,
    connect: NodeId,
    chosen: Option<Station>,
    trouble: &'static str,
    count: Option<usize>,
    has_moved: bool,
}

pub struct NetworkPage {
    network: Option<Network>,
    shown: Option<(Mode, Option<Link>)>,
    status: NodeId,
    modes: Vec<(NodeId, Mode)>,
    wired: Wired,
    wireless: Wireless,
    off: NodeId,
}

fn amount(bytes: u64) -> String {
    match bytes {
        b if b < KIB => format!("{b} B"),
        b if b < KIB * KIB => format!("{:.1} KiB", b as f64 / KIB as f64),
        b => format!("{:.1} MiB", b as f64 / (KIB * KIB) as f64),
    }
}

fn build_wired(ui: &mut Ui, page: NodeId) -> Wired {
    let panel = ui.add(page, Spec::new("box").class("group"));
    let rows = rows::section(ui, panel, "Ethernet");
    let interface = rows::value(ui, rows, "Interface");
    let hardware = rows::value(ui, rows, "Hardware address");
    let address = rows::value(ui, rows, "IPv4 address");
    let gateway = rows::value(ui, rows, "Gateway");
    let dns = rows::value(ui, rows, "DNS server");
    let rows = rows::section(ui, panel, "Traffic");
    let received = rows::value(ui, rows, "Received");
    let sent = rows::value(ui, rows, "Sent");
    Wired {
        panel,
        interface,
        hardware,
        address,
        gateway,
        dns,
        received,
        sent,
    }
}

fn build_wireless(ui: &mut Ui, page: NodeId) -> Wireless {
    let panel = ui.add(page, Spec::new("box").class("group"));
    let head = ui.add(panel, Spec::new("box").row().class("section-head"));
    ui.add(head, Spec::label("Wi-Fi networks").class("section-title").grow(1));
    let search = ui.add(head, Spec::button("Search"));
    let message = ui.add(panel, Spec::label("").class("hint").wrap());
    let list = ui.add(panel, Spec::new("list").class("networks").scroll());
    let join = ui.add(panel, Spec::new("box").class("rows"));
    let join_title = ui.add(join, Spec::label("").class("list-row"));
    let row = ui.add(join, Spec::new("box").class("list-row").row());
    let passphrase = ui.add(row, Spec::entry("").placeholder("Password").masked().grow(1));
    let connect = ui.add(row, Spec::button("Connect"));
    ui.set_hidden(join, true);
    Wireless {
        panel,
        search,
        message,
        list,
        stations: Vec::new(),
        join,
        join_title,
        passphrase,
        connect,
        chosen: None,
        trouble: "",
        count: None,
        has_moved: false,
    }
}

impl NetworkPage {
    pub fn build(ui: &mut Ui, page: NodeId) -> Self {
        let status = ui.add(page, Spec::label("").class("hint"));
        let rows = rows::section(ui, page, "Connection type");
        let choices = ui.add(rows, Spec::new("box").class("choices"));
        let modes = MODES
            .iter()
            .map(|&(mode, title, hint)| {
                let radio = ui.add_radio(choices, title, false);
                ui.set_tooltip(radio, Some(hint));
                (radio, mode)
            })
            .collect();
        let wireless = build_wireless(ui, page);
        let wired = build_wired(ui, page);
        let off = ui.add(page, Spec::label(OFF_TEXT).class("hint").wrap());
        let mut built = Self {
            network: Network::connect(),
            shown: None,
            status,
            modes,
            wired,
            wireless,
            off,
        };
        built.refresh(ui);
        built
    }

    fn mode(&self) -> Mode {
        let derived = self.network.as_ref().map_or(Mode::Off, Network::mode);
        match (derived, config_value(MODE_KEY).as_deref()) {
            (Mode::Off, Some(WIRELESS_CHOSEN)) => Mode::Wireless,
            (mode, _) => mode,
        }
    }

    fn primary(&self) -> Option<Link> {
        let network = self.network.as_ref()?;
        let mode = self.mode();
        let links = network.links();
        let wanted = |l: &&(u32, Link)| (l.1.kind == LINK_WIRELESS) == (mode == Mode::Wireless);
        links.iter().find(wanted).map(|(_, l)| *l)
    }

    pub fn refresh(&mut self, ui: &mut Ui) {
        let mode = self.mode();
        let link = self.primary();
        if mode == Mode::Wireless {
            self.show_wireless(ui);
        }
        let state = (mode, link);
        if self.shown == Some(state) {
            return;
        }
        let mode_changed = self.shown.is_none_or(|(old, _)| old != mode);
        self.shown = Some(state);
        let status = match (&self.network, mode) {
            (None, _) => String::from("No network service"),
            (_, Mode::Off) => String::from("Off"),
            (_, Mode::Wireless) if link.is_none() => String::from("No wireless adapter"),
            _ => system::describe_link(link.as_ref()),
        };
        ui.set_text(self.status, &status);
        for &(radio, choice) in &self.modes {
            ui.set_checked(radio, choice == mode);
        }
        ui.set_hidden(self.wired.panel, mode != Mode::Wired);
        ui.set_hidden(self.wireless.panel, mode != Mode::Wireless);
        ui.set_hidden(self.off, mode != Mode::Off);
        if mode == Mode::Wireless && mode_changed {
            self.search(ui);
        }
        if let Some(l) = link.filter(|_| mode == Mode::Wired) {
            self.show_wired(ui, &l);
        }
    }

    fn show_wired(&self, ui: &mut Ui, l: &Link) {
        let w = &self.wired;
        ui.set_text(w.interface, &system::link_name(l));
        ui.set_text(w.hardware, &system::hardware_text(l.hardware));
        let configured = |text: String| if l.configured { text } else { String::from("—") };
        ui.set_text(
            w.address,
            &configured(format!("{}/{}", system::address_text(&l.address), l.prefix)),
        );
        ui.set_text(w.gateway, &configured(system::address_text(&l.gateway)));
        ui.set_text(w.dns, &configured(system::address_text(&l.dns)));
        ui.set_text(w.received, &amount(l.received));
        ui.set_text(w.sent, &amount(l.sent));
    }

    fn search(&mut self, ui: &mut Ui) {
        let Some(network) = &self.network else {
            return;
        };
        let w = &mut self.wireless;
        w.chosen = None;
        ui.set_hidden(w.join, true);
        w.trouble = match network.scan() {
            Scan::NoAdapter => NO_ADAPTER,
            Scan::Failed => SCAN_FAILED,
            Scan::Started => "",
        };
        w.count = None;
        self.show_wireless(ui);
    }

    fn show_wireless(&mut self, ui: &mut Ui) {
        let Some(network) = &self.network else {
            return;
        };
        let stations = network.stations();
        let state = network.radio_state().unwrap_or_default();
        let w = &mut self.wireless;
        let described = system::describe_radio(&state);
        let message = match (w.trouble, described.as_str()) {
            ("", "") if stations.is_empty() => NOTHING_FOUND,
            ("", described) => described,
            (trouble, _) => trouble,
        };
        ui.set_text(w.message, message);
        ui.set_hidden(w.message, message.is_empty());
        ui.set_hidden(w.list, stations.is_empty());
        if state.state != RADIO_SCANNING && w.count != Some(stations.len()) {
            w.count = Some(stations.len());
            println!("nook-settings: wi-fi search found {} networks", stations.len());
        }
        let look = |s: &Station| (s.ssid, s.security, s.connected, s.quality / QUALITY_STEP);
        let is_same = stations.iter().map(look).eq(w.stations.iter().map(|(_, s)| look(s)));
        if is_same {
            return;
        }
        w.has_moved = true;
        ui.remove_children(w.list);
        w.stations.clear();
        for station in stations {
            let item = ui.add(w.list, Spec::item("").row().class("network"));
            ui.add(item, Spec::label(&system::station_name(&station)).grow(1));
            let lock = match station.security {
                SECURITY_OPEN => "Open",
                SECURITY_UNSUPPORTED => "Not supported",
                _ => "Secured",
            };
            let state = if station.connected { "Connected · " } else { "" };
            let detail = format!("{state}{lock} · signal {}%", station.quality);
            ui.add(item, Spec::label(&detail).class("value"));
            w.stations.push((item, station));
        }
    }

    fn choose(&mut self, ui: &mut Ui, item: NodeId) -> bool {
        let w = &mut self.wireless;
        let Some(&(_, station)) = w.stations.iter().find(|(id, _)| *id == item) else {
            return false;
        };
        w.chosen = Some(station);
        let name = system::station_name(&station);
        let (title, action) = match (station.connected, station.security) {
            (true, _) => (format!("Connected to “{name}”"), "Disconnect"),
            (_, SECURITY_UNSUPPORTED) => (format!("The protection of “{name}” is not supported"), ""),
            _ => (format!("Join “{name}”"), "Connect"),
        };
        let needs_passphrase = !station.connected && !action.is_empty() && station.security != SECURITY_OPEN;
        ui.set_text(w.join_title, &title);
        ui.set_text(w.connect, action);
        ui.set_hidden(w.connect, action.is_empty());
        ui.set_hidden(w.passphrase, !needs_passphrase);
        ui.set_hidden(w.join, false);
        w.has_moved = true;
        if needs_passphrase {
            ui.focus(w.passphrase);
        }
        println!("nook-settings: chose {name}");
        true
    }

    fn act(&mut self, ui: &mut Ui) {
        let (Some(network), Some(station)) = (&self.network, self.wireless.chosen) else {
            return;
        };
        if !station.connected {
            return self.join(ui, station);
        }
        let left = network.leave();
        self.wireless.trouble = if left { "" } else { LEAVE_FAILED };
        ui.set_hidden(self.wireless.join, left);
        if left {
            self.wireless.chosen = None;
        }
        println!("nook-settings: left {}: {left}", system::station_name(&station));
        self.show_wireless(ui);
    }

    fn join(&mut self, ui: &mut Ui, station: Station) {
        let Some(network) = &self.network else {
            return;
        };
        let passphrase = String::from(ui.text(self.wireless.passphrase));
        let joined = network.join(station.ssid.as_slice(), passphrase.as_bytes());
        let name = system::station_name(&station);
        self.wireless.trouble = if joined { "" } else { JOIN_FAILED };
        ui.set_text(self.wireless.passphrase, "");
        ui.set_hidden(self.wireless.join, joined);
        if joined {
            self.wireless.chosen = None;
        }
        println!("nook-settings: join {name}: {joined}");
        self.show_wireless(ui);
    }

    fn set_mode(&mut self, ui: &mut Ui, mode: Mode) {
        if let Some(network) = &self.network {
            let applied = network.set_mode(mode);
            let chosen = if mode == Mode::Wireless {
                WIRELESS_CHOSEN
            } else {
                "automatic"
            };
            if let Err(e) = save_setting(MODE_KEY, chosen) {
                println!("nook-settings: cannot save the network mode: {e:?}");
            }
            println!(
                "nook-settings: network mode {mode:?} {}",
                if applied { "set" } else { "failed" }
            );
        }
        self.refresh(ui);
    }

    pub fn spots(&self) -> Vec<(String, NodeId)> {
        let modes = self
            .modes
            .iter()
            .map(|&(radio, mode)| (format!("mode {mode:?}"), radio));
        let stations = self.wireless.stations.iter();
        let networks = stations.map(|(item, station)| (format!("network {}", system::station_name(station)), *item));
        let action = (self.wireless.chosen.is_some()).then(|| (String::from("network action"), self.wireless.connect));
        modes.chain(networks).chain(action).collect()
    }

    pub fn take_change(&mut self) -> bool {
        core::mem::take(&mut self.wireless.has_moved)
    }

    pub fn respond(&mut self, ui: &mut Ui, response: Response) -> bool {
        match response {
            Response::Toggled(id, true) => match self.modes.iter().find(|(radio, _)| *radio == id) {
                Some(&(_, mode)) => {
                    self.set_mode(ui, mode);
                    true
                }
                None => false,
            },
            Response::Clicked(id) if id == self.wireless.search => {
                self.search(ui);
                true
            }
            Response::Clicked(id) if id == self.wireless.connect => {
                self.act(ui);
                true
            }
            Response::Activated(id) if id == self.wireless.passphrase => {
                self.act(ui);
                true
            }
            Response::Selected(id) | Response::Clicked(id) => self.choose(ui, id),
            _ => false,
        }
    }
}
