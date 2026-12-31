use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use core::ops::Range;

use hxproto::Cap;
use hxproto::audio::{self, DEVICE_PLAYBACK, FORMAT_S16, Format, Output, VOLUME_MAX};
use hxproto::battery::{self, CHARGING, DISCHARGING, IDLE, Supply};
use hxproto::net::{
    self, Address, FAILURE_NEEDS_PASSPHRASE, FAILURE_NO_ANSWER, FAILURE_NONE, FAILURE_NOT_FOUND, FAILURE_UNSUPPORTED,
    FAILURE_WRONG_PASSPHRASE, FAMILY_V4, FAMILY_V6, LINK_LOOPBACK, LINK_WIRELESS, Link, PASSPHRASE_BYTES,
    RADIO_CONNECTED, RADIO_JOINING, RADIO_SCANNING, RadioState, SSID_BYTES, Station,
};
use hxproto::vfs::IO_BYTES;
use hxrt::ipc::Endpoint;

use crate::icons::{self, Icon};
use crate::wav::{self, WavError};

const LINKS_MAX: u32 = 16;
const QUIET_VOLUME: u16 = VOLUME_MAX / 3;
const CHIME_RATE: u32 = 48_000;
const CHIME_NOTES: [(f64, f64); 2] = [(659.25, 0.0), (880.0, 0.12)];
const CHIME_SECONDS: f64 = 0.6;
const CHIME_DECAY: f64 = 7.0;
const CHIME_LEVEL: f64 = 9000.0;

fn chime() -> Vec<u8> {
    let frames = (f64::from(CHIME_RATE) * CHIME_SECONDS) as usize;
    let mut bytes = alloc::vec::Vec::with_capacity(frames * 2);
    for n in 0..frames {
        let t = n as f64 / f64::from(CHIME_RATE);
        let value: f64 = CHIME_NOTES
            .iter()
            .filter(|&&(_, start)| t >= start)
            .map(|&(hz, start)| {
                let since = t - start;
                hxmath::sin(2.0 * core::f64::consts::PI * hz * since) * hxmath::exp(-CHIME_DECAY * since)
            })
            .sum();
        bytes.extend_from_slice(&((value * CHIME_LEVEL) as i16).to_le_bytes());
    }
    bytes
}

pub struct Sound(audio::Client);

impl Sound {
    pub fn connect() -> Option<Self> {
        let service = hxrt::lookup(audio::SERVICE)?;
        audio::Client::connect(Endpoint(service)).ok().map(Self)
    }

    pub fn output(&self) -> Option<Output> {
        self.0.output().ok()
    }

    pub fn set_volume(&self, volume: u16) -> bool {
        self.0.set_volume(volume.min(VOLUME_MAX)).is_ok()
    }

    pub fn set_muted(&self, muted: bool) -> bool {
        self.0.set_muted(muted).is_ok()
    }

    fn play(&self, format: Format, bytes: Vec<u8>, samples: Range<usize>) -> bool {
        let Ok(Cap::Slot(cap)) = self.0.device(DEVICE_PLAYBACK) else {
            return false;
        };
        let stream = audio::Client::adopt(Endpoint(cap));
        if stream.configure(format).is_err() {
            let _ = stream.close();
            return false;
        }
        hxrt::thread::spawn(move || {
            for chunk in bytes[samples].chunks(IO_BYTES) {
                let Some(data) = hxproto::Bytes::from_slice(chunk) else {
                    break;
                };
                if stream.write(data).is_err() {
                    break;
                }
            }
            let _ = stream.drain();
            let _ = stream.close();
        })
        .is_ok()
    }

    pub fn play_chime(&self) -> bool {
        let format = Format {
            format: FORMAT_S16,
            channels: 1,
            rate: CHIME_RATE,
        };
        let bytes = chime();
        let samples = 0..bytes.len();
        self.play(format, bytes, samples)
    }

    pub fn play_wave(&self, bytes: Vec<u8>) -> Result<(), PlayError> {
        let clip = wav::parse(&bytes).map_err(PlayError::Wave)?;
        let format = Format {
            format: FORMAT_S16,
            channels: clip.channels,
            rate: clip.rate,
        };
        match self.play(format, bytes, clip.samples) {
            true => Ok(()),
            false => Err(PlayError::Refused),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlayError {
    Wave(WavError),
    Refused,
}

pub fn volume_icon(output: Option<&Output>) -> &'static Icon {
    match output {
        Some(o) if o.muted || o.volume == 0 => &icons::MUTED,
        Some(o) if o.volume <= QUIET_VOLUME => &icons::VOLUME_LOW,
        Some(_) => &icons::VOLUME,
        None => &icons::MUTED,
    }
}

pub fn describe_sound(output: Option<&Output>) -> String {
    match output {
        None => String::from("No sound service"),
        Some(o) if o.muted => String::from("Muted"),
        Some(o) => format!("Volume {}%", o.volume),
    }
}

pub struct Network(net::Client);

impl Network {
    pub fn connect() -> Option<Self> {
        let service = hxrt::lookup(net::SERVICE)?;
        net::Client::connect(Endpoint(service)).ok().map(Self)
    }

    pub fn link(&self) -> Option<Link> {
        self.primary().map(|(_, link)| link)
    }

    pub fn set_enabled(&self, enabled: bool) -> bool {
        self.primary()
            .is_some_and(|(index, _)| self.0.set_enabled(index, enabled).is_ok())
    }

    fn primary(&self) -> Option<(u32, Link)> {
        let links = self.links();
        let active = links.iter().find(|(_, link)| link.enabled);
        active.or(links.first()).copied()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Wireless,
    Wired,
    Off,
}

impl Mode {
    const fn wants(self, link: &Link) -> bool {
        match self {
            Self::Wireless => link.kind == LINK_WIRELESS,
            Self::Wired => link.kind != LINK_WIRELESS,
            Self::Off => false,
        }
    }
}

pub enum Scan {
    NoAdapter,
    Failed,
    Started,
}

impl Network {
    pub fn links(&self) -> alloc::vec::Vec<(u32, Link)> {
        (0..LINKS_MAX)
            .map_while(|index| Some((index, self.0.link(index).ok().flatten()?)))
            .filter(|(_, link)| link.kind != LINK_LOOPBACK)
            .collect()
    }

    pub fn mode(&self) -> Mode {
        let links = self.links();
        let enabled = |wireless: bool| {
            links
                .iter()
                .any(|(_, l)| l.enabled && (l.kind == LINK_WIRELESS) == wireless)
        };
        match (enabled(true), enabled(false)) {
            (true, _) => Mode::Wireless,
            (_, true) => Mode::Wired,
            _ => Mode::Off,
        }
    }

    pub fn set_mode(&self, mode: Mode) -> bool {
        self.links()
            .iter()
            .all(|(index, link)| self.0.set_enabled(*index, mode.wants(link)).is_ok())
    }

    fn radio(&self) -> Option<u32> {
        self.links()
            .into_iter()
            .find(|(_, l)| l.kind == LINK_WIRELESS)
            .map(|(index, _)| index)
    }

    pub fn scan(&self) -> Scan {
        let Some(radio) = self.radio() else {
            return Scan::NoAdapter;
        };
        match self.0.scan(radio) {
            Ok(_) => Scan::Started,
            Err(_) => Scan::Failed,
        }
    }

    pub fn stations(&self) -> Vec<Station> {
        let Some(radio) = self.radio() else {
            return Vec::new();
        };
        let count = self.0.stations(radio).unwrap_or(0);
        (0..count)
            .filter_map(|position| self.0.station(radio, position).ok().flatten())
            .collect()
    }

    pub fn radio_state(&self) -> Option<RadioState> {
        self.0.radio(self.radio()?).ok()
    }

    pub fn leave(&self) -> bool {
        self.radio().is_some_and(|radio| self.0.leave(radio).is_ok())
    }

    pub fn join(&self, ssid: &[u8], passphrase: &[u8]) -> bool {
        let (Some(radio), Some(ssid), Some(passphrase)) = (
            self.radio(),
            hxproto::Bytes::<SSID_BYTES>::from_slice(ssid),
            hxproto::Bytes::<PASSPHRASE_BYTES>::from_slice(passphrase),
        ) else {
            return false;
        };
        self.0.join(radio, ssid, passphrase).is_ok()
    }
}

pub fn describe_radio(state: &RadioState) -> String {
    let name = String::from_utf8_lossy(state.ssid.as_slice()).into_owned();
    match (state.state, state.failure) {
        (RADIO_CONNECTED, _) => format!("Connected to {name}"),
        (RADIO_JOINING, _) => format!("Connecting to {name}…"),
        (RADIO_SCANNING, _) => String::from("Searching for networks…"),
        (_, FAILURE_NONE) => String::new(),
        (_, FAILURE_WRONG_PASSPHRASE) => String::from("The password is wrong."),
        (_, FAILURE_NEEDS_PASSPHRASE) => String::from("This network needs a password."),
        (_, FAILURE_NOT_FOUND) => String::from("The network is not in range."),
        (_, FAILURE_NO_ANSWER) => String::from("The network does not answer."),
        (_, FAILURE_UNSUPPORTED) => String::from("The protection of this network is not supported."),
        _ => String::from("The network refused the connection."),
    }
}

pub fn station_name(station: &Station) -> String {
    String::from_utf8_lossy(station.ssid.as_slice()).into_owned()
}

pub fn is_online(link: Option<&Link>) -> bool {
    link.is_some_and(|l| l.enabled && l.carrier && l.configured)
}

pub fn network_icon(link: Option<&Link>) -> &'static Icon {
    match is_online(link) {
        true => &icons::NETWORK,
        false => &icons::OFFLINE,
    }
}

pub fn address_text(address: &Address) -> String {
    match address.family {
        FAMILY_V4 => {
            let [a, b, c, d] = address.v4_octets();
            format!("{a}.{b}.{c}.{d}")
        }
        FAMILY_V6 => {
            let words = address.v6_octets();
            let groups: alloc::vec::Vec<String> = words
                .as_chunks::<2>()
                .0
                .iter()
                .map(|pair| format!("{:x}", u16::from_be_bytes(*pair)))
                .collect();
            groups.join(":")
        }
        _ => String::from("—"),
    }
}

pub fn hardware_text(hardware: u64) -> String {
    let bytes = hardware.to_be_bytes();
    format!(
        "{:02x}:{:02x}:{:02x}:{:02x}:{:02x}:{:02x}",
        bytes[2], bytes[3], bytes[4], bytes[5], bytes[6], bytes[7]
    )
}

pub fn link_name(link: &Link) -> String {
    String::from_utf8_lossy(link.name.as_slice()).into_owned()
}

pub fn describe_link(link: Option<&Link>) -> String {
    match link {
        None => String::from("No network device"),
        Some(l) if !l.enabled => String::from("Disabled"),
        Some(l) if !l.carrier && l.kind == LINK_WIRELESS => String::from("Not connected"),
        Some(l) if !l.carrier => String::from("Cable unplugged"),
        Some(l) if !l.configured => String::from("Connecting…"),
        Some(l) => format!("Connected, {}", address_text(&l.address)),
    }
}

pub const BATTERY_KEY: &str = "battery";
pub const REST_KEY: &str = "screen-off";
pub const POWER_BUTTON_KEY: &str = "power-button";
pub const LOW_PERCENT: u8 = 15;
const MINUTES_PER_HOUR: u32 = 60;
const MILLIWATTS: u32 = 1000;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BatteryStyle {
    Hidden,
    Icon,
    #[default]
    Percent,
}

impl BatteryStyle {
    pub const ALL: [Self; 3] = [Self::Percent, Self::Icon, Self::Hidden];

    pub const fn name(self) -> &'static str {
        match self {
            Self::Hidden => "hidden",
            Self::Icon => "icon",
            Self::Percent => "percent",
        }
    }

    pub fn named(name: &str) -> Self {
        let mut all = Self::ALL.into_iter();
        all.find(|style| style.name() == name).unwrap_or_default()
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PowerButton {
    #[default]
    PowerOff,
    Leave,
    Nothing,
}

impl PowerButton {
    pub const ALL: [Self; 3] = [Self::PowerOff, Self::Leave, Self::Nothing];

    pub const fn name(self) -> &'static str {
        match self {
            Self::PowerOff => "power-off",
            Self::Leave => "leave",
            Self::Nothing => "nothing",
        }
    }

    pub fn named(name: &str) -> Self {
        let mut all = Self::ALL.into_iter();
        all.find(|action| action.name() == name).unwrap_or_default()
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Charge {
    pub state: u8,
    pub percent: u8,
    pub minutes: u32,
    pub milliwatts: u32,
    pub on_adapter: bool,
}

impl Charge {
    pub fn of(supply: &Supply, batteries: &[battery::Battery]) -> Option<Self> {
        if batteries.is_empty() {
            return None;
        }
        let sum = |part: fn(&battery::Battery) -> u32| batteries.iter().map(|b| u64::from(part(b))).sum::<u64>();
        let (charge, full, milliwatts) = (sum(|b| b.charge), sum(|b| b.full), sum(|b| b.milliwatts));
        let is_any = |state: u8| batteries.iter().any(|b| b.state == state);
        let state = match (is_any(CHARGING), is_any(DISCHARGING)) {
            (true, _) => CHARGING,
            (_, true) => DISCHARGING,
            _ => IDLE,
        };
        let left = match state {
            CHARGING => full.saturating_sub(charge),
            DISCHARGING => charge,
            _ => 0,
        };
        let minutes = (left * u64::from(MINUTES_PER_HOUR))
            .checked_div(milliwatts)
            .unwrap_or(0);
        Some(Self {
            state,
            percent: ((charge * 100 + full / 2).checked_div(full).unwrap_or(0)).min(100) as u8,
            minutes: u32::try_from(minutes).unwrap_or(0),
            milliwatts: u32::try_from(milliwatts).unwrap_or(0),
            on_adapter: supply.on_adapter,
        })
    }

    pub const fn is_low(&self) -> bool {
        self.state == DISCHARGING && self.percent <= LOW_PERCENT
    }

    pub const fn icon(&self) -> &'static Icon {
        match (self.state, self.percent) {
            (CHARGING, _) => &icons::BATTERY_CHARGING,
            (_, 0..=5) => &icons::BATTERY_EMPTY,
            (_, 6..=30) => &icons::BATTERY_LOW,
            (_, 31..=60) => &icons::BATTERY_MEDIUM,
            (_, 61..=85) => &icons::BATTERY_GOOD,
            _ => &icons::BATTERY_FULL,
        }
    }

    pub fn describe(&self) -> String {
        let percent = self.percent;
        match self.state {
            CHARGING if self.minutes > 0 => format!("{percent}%, full in {}", duration(self.minutes)),
            CHARGING => format!("{percent}%, charging"),
            DISCHARGING if self.minutes > 0 => format!("{percent}%, {} left", duration(self.minutes)),
            DISCHARGING => format!("{percent}%, on battery"),
            _ if self.on_adapter => format!("{percent}%, plugged in"),
            _ => format!("{percent}%"),
        }
    }

    pub fn describe_power(&self) -> String {
        let (whole, tenths) = (self.milliwatts / MILLIWATTS, self.milliwatts % MILLIWATTS / 100);
        match self.state {
            CHARGING => format!("Charging with {whole}.{tenths} W"),
            DISCHARGING => format!("Using {whole}.{tenths} W"),
            _ => String::from(if self.on_adapter { "Not charging" } else { "Idle" }),
        }
    }
}

pub fn duration(minutes: u32) -> String {
    match (minutes / MINUTES_PER_HOUR, minutes % MINUTES_PER_HOUR) {
        (0, minutes) => format!("{minutes} min"),
        (hours, 0) => format!("{hours} h"),
        (hours, minutes) => format!("{hours} h {minutes} min"),
    }
}

pub struct Power(battery::Client);

impl Power {
    pub fn connect() -> Option<Self> {
        let service = hxrt::lookup(battery::SERVICE)?;
        battery::Client::connect(Endpoint(service)).ok().map(Self)
    }

    pub fn supply(&self) -> Option<Supply> {
        self.0.supply().ok()
    }

    pub fn batteries(&self, supply: &Supply) -> Vec<battery::Battery> {
        (0..supply.batteries)
            .filter_map(|index| self.0.battery(index).ok())
            .collect()
    }

    pub fn charge(&self) -> Option<Charge> {
        let supply = self.supply()?;
        Charge::of(&supply, &self.batteries(&supply))
    }
}
