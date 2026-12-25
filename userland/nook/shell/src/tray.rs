use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use hxdisplay::{Connection, WindowError};
use hxdraw::Rect;
use hxproto::audio::{Output, VOLUME_MAX};
use hxproto::net::Link;
use hxproto::window::{Event, FOCUS_OUT, LAYER_PANEL};
use hxrt::println;
use nook_ui::app::AppWindow;
use nook_ui::system::{self, Mode, Network, Sound};
use nook_ui::{NodeId, ROOT, Response, Spec, Ui};

const WIDTH: u32 = 300;
const HEIGHT: u32 = 196;
const SETTINGS: &str = "/bin/nook-settings";
const REOPEN_GUARD_NS: u64 = 300_000_000;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Indicator {
    Sound,
    Network,
}

impl Indicator {
    const fn title(self) -> &'static str {
        match self {
            Self::Sound => "Sound",
            Self::Network => "Network",
        }
    }

    const fn page(self) -> &'static str {
        match self {
            Self::Sound => "sound",
            Self::Network => "network",
        }
    }
}

pub struct Tray {
    sound_button: NodeId,
    network_button: NodeId,
    sound: Option<Sound>,
    network: Option<Network>,
    pub output: Option<Output>,
    pub link: Option<Link>,
    announced: Option<(String, String)>,
    resume: Mode,
}

impl Tray {
    pub fn new(ui: &mut Ui, parent: NodeId) -> Self {
        let sound = Sound::connect();
        let network = Network::connect();
        let output = sound.as_ref().and_then(Sound::output);
        let link = network.as_ref().and_then(Network::link);
        let icon = |indicator| Spec::button("").class("tray").class(indicator);
        let network_button = ui.add(parent, icon("network").icon(system::network_icon(link.as_ref())));
        let sound_button = ui.add(parent, icon("sound").icon(system::volume_icon(output.as_ref())));
        let mut tray = Self {
            sound_button,
            network_button,
            sound,
            network,
            output,
            link,
            announced: None,
            resume: Mode::Wired,
        };
        tray.show_state(ui);
        tray
    }

    fn show_state(&mut self, ui: &mut Ui) {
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
    }

    pub fn refresh(&mut self, ui: &mut Ui) -> bool {
        let output = self.sound.as_ref().and_then(Sound::output);
        let link = self.network.as_ref().and_then(Network::link);
        if output == self.output && link == self.link {
            return false;
        }
        self.output = output;
        self.link = link;
        self.show_state(ui);
        true
    }

    pub fn indicator(&self, id: NodeId) -> Option<Indicator> {
        match id {
            _ if id == self.sound_button => Some(Indicator::Sound),
            _ if id == self.network_button => Some(Indicator::Network),
            _ => None,
        }
    }

    pub fn button(&self, indicator: Indicator) -> NodeId {
        match indicator {
            Indicator::Sound => self.sound_button,
            Indicator::Network => self.network_button,
        }
    }
}

pub enum Outcome {
    OpenSettings(Vec<String>),
    Changed,
}

pub struct Popover<'c> {
    pub window: AppWindow<'c>,
    pub open: Option<Indicator>,
    title: NodeId,
    status: NodeId,
    volume: NodeId,
    mute: NodeId,
    enable: NodeId,
    details: NodeId,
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
        let mute = ui.add_switch(ROOT, "Mute", false);
        let enable = ui.add_switch(ROOT, "Network", false);
        let details = ui.add(ROOT, Spec::label("").class("hint").grow(1));
        ui.add(ROOT, Spec::new("box").class("separator"));
        let settings = ui.add(ROOT, Spec::button("Settings…"));
        window.set_layer(LAYER_PANEL)?;
        window.set_appears(true);
        Ok(Self {
            window,
            open: None,
            title,
            status,
            volume,
            mute,
            enable,
            details,
            settings,
            margin,
            dismissed: None,
        })
    }

    pub fn sync(&mut self, tray: &Tray) {
        let Some(open) = self.open else {
            return;
        };
        let ui = self.window.ui();
        ui.set_text(self.title, open.title());
        let sound = open == Indicator::Sound;
        for (node, hidden) in [
            (self.volume, !sound),
            (self.mute, !sound),
            (self.enable, sound),
            (self.details, sound),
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
        }
    }

    pub fn show(&mut self, indicator: Indicator, anchor: Rect, tray: &Tray, panel_top: i32) -> Result<(), WindowError> {
        self.open = Some(indicator);
        self.sync(tray);
        let outer = (WIDTH + 2 * self.margin, HEIGHT + 2 * self.margin);
        let right = anchor.x + anchor.width as i32 + self.margin as i32;
        let x = (right - outer.0 as i32).max(0);
        let y = panel_top - outer.1 as i32 + self.margin as i32;
        self.window.reshape(Rect::new(x, y, outer.0, outer.1))?;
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
            Some(Response::Close) => {
                self.hide()?;
                None
            }
            _ => None,
        };
        Ok(outcome)
    }
}
