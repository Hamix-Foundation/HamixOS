use crate::ethernet::{calibration, station};
use crate::{Peripheral, Soc};

pub const VENDOR: u16 = 0xfffe;
pub const CARD: u16 = 1;
pub const USB: u16 = 2;
pub const ETHERNET: u16 = 3;
pub const STATION: usize = 0x40;
pub const CALIBRATION: usize = 0x46;

const CONFIG_BYTES: usize = 256;
const DEVICE: usize = 0x02;
const CLASS: usize = 0x08;
const FIRST_BAR: usize = 0x10;
const CLASS_CARD: u32 = 0x08_05_01;
const CLASS_EHCI: u32 = 0x0c_03_20;
const CLASS_OHCI: u32 = 0x0c_03_10;
const CLASS_ETHERNET: u32 = 0x02_00_00;

pub fn describe(soc: &impl Soc, peripheral: Peripheral) -> [u8; CONFIG_BYTES] {
    let (device, class) = match peripheral {
        Peripheral::Card => (CARD, CLASS_CARD),
        Peripheral::Usb(_) => (USB, CLASS_EHCI),
        Peripheral::CompanionUsb(_) => (USB, CLASS_OHCI),
        Peripheral::Ethernet => (ETHERNET, CLASS_ETHERNET),
    };
    let mut config = [0; CONFIG_BYTES];
    let mut put = |at: usize, bytes: &[u8]| config[at..at + bytes.len()].copy_from_slice(bytes);
    put(0, &VENDOR.to_le_bytes());
    put(DEVICE, &device.to_le_bytes());
    put(CLASS, &(class << 8).to_le_bytes());
    put(FIRST_BAR, &peripheral.registers().to_le_bytes());
    if peripheral == Peripheral::Ethernet {
        put(STATION, &station(soc));
        put(CALIBRATION, &calibration(soc).to_le_bytes());
    }
    config
}
