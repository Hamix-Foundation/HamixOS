use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use hxdisplay::{Connection, WindowError};
use hxdraw::Rect;
use hxproto::audio::{Output, VOLUME_MAX};
use hxproto::net::Link;
use hxproto::window::{Event, FOCUS_OUT, LAYER_PANEL};
use hxrt::println;
use nook_ui::app::{AppWindow, config_value};
use nook_ui::strip::Strip;
use nook_ui::system::{self, BATTERY_KEY, BatteryStyle, Charge, Mode, Network, Power, Sound};
use nook_ui::{NodeId, ROOT, Response, Spec, Ui, icons};

const WIDTH: u32 = 300;
const HEIGHT: u32 = 196;
const SETTINGS: &str = "/bin/nook-settings";
const VOLUME_STEP: u16 = 5;
const LEAST_BRIGHTNESS: u32 = 5;
const PERCENT: u32 = 100;
const GAP: i32 = 4;
const REOPEN_GUARD_NS: u64 = 300_000_000;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Indicator {
    Sound,
    Network,
    Battery,
}

impl Indicator {
    const fn title(self) -> &'static str {
        match self {
            Self::Sound => "Sound",
            Self::Network => "Network",
            Self::Battery => "Battery",
        }
    }

    const fn class(self) -> &'static str {
        match self {
            Self::Sound => "sound",
            Self::Network => "network",
            Self::Battery => "battery",
        }
    }

    const fn page(self) -> &'static str {
        match self {
            Self::Sound => "sound",
            Self::Network => "network",
            Self::Battery => "power",
        }
    }
}

pub struct Tray {
    sound_button: NodeId,
    network_button: NodeId,
    battery_button: NodeId,
    sound: Option<Sound>,
    network: Option<Network>,
    power: Option<Power>,
    style: BatteryStyle,
    pub output: Option<Output>,
    pub link: Option<Link>,
    pub charge: Option<Charge>,
    pub presses: u32,
    announced: Option<(String, String)>,
    announced_battery: Option<String>,
    resume: Mode,
}

impl Tray {
    pub fn new() -> Self {
        let sound = Sound::connect();
        let network = Network::connect();
        let power = Power::connect();
        let charge = power.as_ref().and_then(Power::charge);
        let presses = power
            .as_ref()
            .and_then(Power::supply)
            .map_or(0, |supply| supply.power_presses);
        let output = sound.as_ref().and_then(Sound::output);
        let link = network.as_ref().and_then(Network::link);
        Self {
            sound_button: NodeId::NONE,
            network_button: NodeId::NONE,
            battery_button: NodeId::NONE,
            sound,
            network,
            power,
            style: chosen_style(),
            output,
            link,
            charge,
            presses,
            announced: None,
            announced_battery: None,
            resume: Mode::Wired,
        }
    }

    pub fn place(&mut self, ui: &mut Ui, parent: NodeId, indicator: Indicator) -> NodeId {
        let button = Spec::button("").class("tray").class(indicator.class());
        let (slot, icon) = match indicator {
            Indicator::Sound => (&mut self.sound_button, system::volume_icon(self.output.as_ref())),
            Indicator::Network => (&mut self.network_button, system::network_icon(self.link.as_ref())),
            Indicator::Battery => (&mut self.battery_button, &icons::BATTERY_FULL),
        };
        *slot = ui.add(parent, button.icon(icon));
        *slot
    }

    pub fn show_state(&mut self, ui: &mut Ui) {
        let sound = system::describe_sound(self.output.as_ref());
        let network = system::describe_link(self.link.as_ref());
        ui.set_icon(self.sound_button, system::volume_icon(self.output.as_ref()));
        ui.set_icon(self.network_button, system::network_icon(self.link.as_ref()));
        ui.set_tooltip(self.sound_button, Some(&sound));
        ui.set_tooltip(self.network_button, Some(&network));
        let state = (sound, network);
        if self.announced.as_ref() != Some(&state) {
            println!("nook: tray sound {}, network {}", state.0, state.1);
            self.announced = Some(state);
        }
        self.show_battery(ui);
    }

    fn show_battery(&mut self, ui: &mut Ui) {
        let charge = self.charge.filter(|_| self.style != BatteryStyle::Hidden);
        ui.set_hidden(self.battery_button, charge.is_none());
        let words = charge.map(|charge| charge.describe());
        if let Some(charge) = charge {
            ui.set_icon(self.battery_button, charge.icon());
            ui.set_tooltip(self.battery_button, words.as_deref());
            let percent = match self.style {
                BatteryStyle::Percent => format!("{}%", charge.percent),
                _ => String::new(),
            };
            ui.set_text(self.battery_button, &percent);
        }
        if words != self.announced_battery {
            println!("nook: tray battery {}", words.as_deref().unwrap_or("is not shown"));
            self.announced_battery = words;
        }
    }

    pub fn configure(&mut self, ui: &mut Ui) {
        self.style = chosen_style();
        self.show_battery(ui);
    }

    pub fn power_pressed(&mut self) -> bool {
        let supply = self.power.as_ref().and_then(Power::supply);
        let presses = supply.map_or(self.presses, |supply| supply.power_presses);
        core::mem::replace(&mut self.presses, presses) != presses
    }

    pub fn change_volume(&mut self, change: Volume) -> Option<Output> {
        let sound = self.sound.as_ref()?;
        let output = sound.output()?;
        match change {
            Volume::Mute => sound.set_muted(!output.muted),
            Volume::Up => sound.set_muted(false) && sound.set_volume(output.volume.saturating_add(VOLUME_STEP)),
            Volume::Down => sound.set_volume(output.volume.saturating_sub(VOLUME_STEP)),
        };
        sound.output()
    }

    pub fn refresh(&mut self, ui: &mut Ui) -> bool {
        let output = self.sound.as_ref().and_then(Sound::output);
        let link = self.network.as_ref().and_then(Network::link);
        let charge = self.power.as_ref().and_then(Power::charge);
        if output == self.output && link == self.link && charge == self.charge {
            return false;
        }
        self.output = output;
        self.link = link;
        self.charge = charge;
        self.show_state(ui);
        true
    }

    pub fn indicator(&self, id: NodeId) -> Option<Indicator> {
        match id {
            _ if id == self.sound_button => Some(Indicator::Sound),
            _ if id == self.network_button => Some(Indicator::Network),
            _ if id == self.battery_button => Some(Indicator::Battery),
            _ => None,
        }
    }

    pub fn button(&self, indicator: Indicator) -> NodeId {
        match indicator {
            Indicator::Sound => self.sound_button,
            Indicator::Network => self.network_button,
            Indicator::Battery => self.battery_button,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Volume {
    Mute,
    Down,
    Up,
}

fn chosen_style() -> BatteryStyle {
    BatteryStyle::named(config_value(BATTERY_KEY).as_deref().unwrap_or_default())
}

pub enum Outcome {
    OpenSettings(Vec<String>),
    Changed,
}

pub struct Popover<'c> {
    connection: &'c Connection,
    pub window: AppWindow<'c>,
    pub open: Option<Indicator>,
    title: NodeId,
    status: NodeId,
    volume: NodeId,
    brightness: NodeId,
    mute: NodeId,
    enable: NodeId,
    details: NodeId,
    spacer: NodeId,
    settings: NodeId,
    margin: u32,
    dismissed: Option<(Indicator, u64)>,
}

impl<'c> Popover<'c> {
    pub fn new(connection: &'c Connection, margin: u32) -> Result<Self, WindowError> {
        let area = Rect::new(0, 0, WIDTH + 2 * margin, HEIGHT + 2 * margin);
        let mut window = AppWindow::fixed(connection, Spec::new("menu").class("popover"), area, margin)?;
        let ui = window.ui();
        let title = ui.add(ROOT, Spec::label("").class("section-title"));
        let status = ui.add(ROOT, Spec::label("").class("hint"));
        let volume = ui.add_slider(ROOT, 0, u32::from(VOLUME_MAX));
        let brightness = ui.add_slider(ROOT, 0, PERCENT - LEAST_BRIGHTNESS);
        ui.set_tooltip(brightness, Some("Brightness"));
        let mute = ui.add_switch(ROOT, "Mute", false);
        let enable = ui.add_switch(ROOT, "Network", false);
        let details = ui.add(ROOT, Spec::label("").class("hint"));
        let spacer = ui.add(ROOT, Spec::new("box").grow(1));
        ui.add(ROOT, Spec::new("box").class("separator"));
        let settings = ui.add(ROOT, Spec::button("Settings…"));
        window.set_layer(LAYER_PANEL)?;
        Ok(Self {
            connection,
            window,
            open: None,
            title,
            status,
            volume,
            brightness,
            mute,
            enable,
            details,
            spacer,
            settings,
            margin,
            dismissed: None,
        })
    }

    pub fn sync(&mut self, tray: &Tray) {
        let Some(open) = self.open else {
            return;
        };
        let brightness = self.connection.brightness().filter(|_| open == Indicator::Battery);
        let ui = self.window.ui();
        ui.set_text(self.title, open.title());
        let sound = open == Indicator::Sound;
        for (node, hidden) in [
            (self.volume, !sound),
            (self.mute, !sound),
            (self.brightness, brightness.is_none()),
            (self.enable, open != Indicator::Network),
            (self.details, sound),
            (self.spacer, sound),
        ] {
            ui.set_hidden(node, hidden);
        }
        match open {
            Indicator::Sound => {
                ui.set_text(self.status, &system::describe_sound(tray.output.as_ref()));
                let output = tray.output.unwrap_or_default();
                ui.set_level(self.volume, u32::from(output.volume));
                ui.set_checked(self.mute, output.muted);
            }
            Indicator::Network => {
                ui.set_text(self.status, &system::describe_link(tray.link.as_ref()));
                ui.set_checked(self.enable, tray.link.is_some_and(|l| l.enabled));
                let details = match &tray.link {
                    Some(l) if l.configured => format!(
                        "{} · gateway {} · dns {}",
                        system::link_name(l),
                        system::address_text(&l.gateway),
                        system::address_text(&l.dns)
                    ),
                    Some(l) => system::link_name(l),
                    None => String::new(),
                };
                ui.set_text(self.details, &details);
            }
            Indicator::Battery => {
                let words = tray.charge.map(|charge| (charge.describe(), charge.describe_power()));
                let (status, details) = words.unwrap_or_default();
                ui.set_text(self.status, &status);
                ui.set_text(self.details, &details);
                let level = u32::from(brightness.unwrap_or(0)).saturating_sub(LEAST_BRIGHTNESS);
                ui.set_level(self.brightness, level);
            }
        }
    }

    pub fn show(&mut self, indicator: Indicator, anchor: Rect, tray: &Tray, strip: Strip) -> Result<(), WindowError> {
        self.open = Some(indicator);
        self.sync(tray);
        let outer = (WIDTH + 2 * self.margin, HEIGHT + 2 * self.margin);
        let (end, length) = match strip.is_side() {
            true => (anchor.y + anchor.height as i32, outer.1),
            false => (anchor.x + anchor.width as i32, outer.0),
        };
        let along = (end + self.margin as i32 - length as i32).max(0);
        self.window.reshape(strip.beside(outer, self.margin, GAP, along))?;
        self.window.show()?;
        let slider = self.window.on_screen(self.window.frame_of(self.volume));
        let settings = self.window.on_screen(self.window.frame_of(self.settings));
        let page = indicator.page();
        println!("nook: {page} popover open");
        println!(
            "nook: {page} popover slider at {},{}",
            slider.x + slider.width as i32 / 4,
            slider.y + slider.height as i32 / 2
        );
        println!(
            "nook: {page} popover settings at {},{}",
            settings.x + settings.width as i32 / 2,
            settings.y + settings.height as i32 / 2
        );
        Ok(())
    }

    pub fn just_dismissed(&self, indicator: Indicator) -> bool {
        self.dismissed.is_some_and(|(which, at)| {
            which == indicator && hxrt::time::monotonic_ns().saturating_sub(at) < REOPEN_GUARD_NS
        })
    }

    pub fn hide(&mut self) -> Result<(), WindowError> {
        if self.open.take().is_some() {
            self.window.hide()?;
        }
        Ok(())
    }

    pub fn handle(&mut self, event: Event, tray: &mut Tray) -> Result<Option<Outcome>, WindowError> {
        if event.kind == FOCUS_OUT {
            self.dismissed = self.open.map(|open| (open, hxrt::time::monotonic_ns()));
            self.hide()?;
            return Ok(None);
        }
        let Some(open) = self.open else {
            return Ok(None);
        };
        let outcome = match self.window.handle(event) {
            Some(Response::Changed(id)) if id == self.volume => {
                let level = self.window.ui().level(id) as u16;
                if let Some(sound) = &tray.sound {
                    sound.set_volume(level);
                    if tray.output.is_some_and(|o| o.muted) {
                        sound.set_muted(false);
                    }
                    println!("nook: volume {level}");
                }
                Some(Outcome::Changed)
            }
            Some(Response::Changed(id)) if id == self.brightness => {
                let level = self.window.ui().level(id) + LEAST_BRIGHTNESS;
                if let Err(e) = self.connection.set_brightness(level as u8) {
                    println!("nook: cannot set the brightness: {e:?}");
                }
                None
            }
            Some(Response::Toggled(id, on)) if id == self.mute => {
                if let Some(sound) = &tray.sound {
                    sound.set_muted(on);
                    println!("nook: muted {on}");
                }
                Some(Outcome::Changed)
            }
            Some(Response::Toggled(id, on)) if id == self.enable => {
                if let Some(network) = &tray.network {
                    let mode = match on {
                        true => tray.resume,
                        false => {
                            tray.resume = match network.mode() {
                                Mode::Off => tray.resume,
                                current => current,
                            };
                            Mode::Off
                        }
                    };
                    network.set_mode(mode);
                    println!("nook: network mode {mode:?}");
                }
                Some(Outcome::Changed)
            }
            Some(Response::Clicked(id)) if id == self.settings => {
                self.hide()?;
                Some(Outcome::OpenSettings(alloc::vec![
                    String::from(SETTINGS),
                    String::from(open.page())
                ]))
            }
            Some(Response::Close | Response::Escaped) => {
                self.hide()?;
                None
            }
            _ => None,
        };
        Ok(outcome)
    }
}
