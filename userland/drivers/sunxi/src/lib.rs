#![no_std]

pub mod card;
pub mod ethernet;
pub mod map;
pub mod onboard;
pub mod power;
pub mod screen;
pub mod usb;

pub const COMPATIBLE: &str = "xunlong,orangepi-zero2w";

pub trait Soc {
    fn read(&self, address: u32) -> u32;
    fn write(&self, address: u32, value: u32);
    fn pause(&self, microseconds: u32);

    fn change(&self, address: u32, clear: u32, set: u32) {
        self.write(address, self.read(address) & !clear | set);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Peripheral {
    Usb(usb::Port),
    CompanionUsb(usb::Port),
    Ethernet,
    Card,
}

impl Peripheral {
    pub const SHARED_USB: Self = Self::Usb(usb::Port::Two);
    pub const ORANGE_PI_ZERO_2W: [Self; 8] = [
        Self::Card,
        Self::Usb(usb::Port::One),
        Self::Usb(usb::Port::Two),
        Self::Usb(usb::Port::Three),
        Self::CompanionUsb(usb::Port::One),
        Self::CompanionUsb(usb::Port::Two),
        Self::CompanionUsb(usb::Port::Three),
        Self::Ethernet,
    ];

    pub const fn registers(self) -> u32 {
        match self {
            Self::Usb(port) | Self::CompanionUsb(port) => port.host(),
            Self::Ethernet => map::EMAC1,
            Self::Card => map::SMHC0,
        }
    }

    pub fn start(self, soc: &impl Soc) {
        match self {
            Self::Usb(port) | Self::CompanionUsb(port) => usb::start(soc, port),
            Self::Ethernet => ethernet::start(soc),
            Self::Card => power::start_card(soc),
        }
    }
}
