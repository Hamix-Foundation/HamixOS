use std::cell::RefCell;
use std::collections::BTreeMap;

use hxsunxi::{Peripheral, Soc, usb};

const CLOCKS: u32 = 0x0300_1000;
const PINS: u32 = 0x0300_b000;
const PHY_ASLEEP: u32 = 1 << 3;

#[derive(Default)]
struct Registers(RefCell<BTreeMap<u32, u32>>);

impl Soc for Registers {
    fn read(&self, address: u32) -> u32 {
        self.0.borrow().get(&address).copied().unwrap_or(0)
    }

    fn write(&self, address: u32, value: u32) {
        assert_eq!(address % 4, 0);
        self.0.borrow_mut().insert(address, value);
    }

    fn pause(&self, _: u32) {}
}

#[test]
fn usb_ports_wake_with_the_shared_phy() {
    for port in [usb::Port::One, usb::Port::Two, usb::Port::Three] {
        let soc = Registers::default();
        for host in [0x0520_0000, 0x0531_0000, 0x0531_1000] {
            soc.write(host + 0x810, PHY_ASLEEP);
        }
        Peripheral::Usb(port).start(&soc);
        let line = port as u32;
        assert_eq!(soc.read(CLOCKS + 0xa70 + line * 4) >> 29, 0b111);
        assert_eq!(soc.read(CLOCKS + 0xa70 + 8) >> 29, 0b111);
        let bus = soc.read(CLOCKS + 0xa8c);
        for lane in [line, 2] {
            assert_eq!(bus >> lane & 0x0011_0011, 0x0011_0011);
        }
        assert_eq!(soc.read(port.host() + 0x800) & 0x701, 0x701);
        assert_eq!(soc.read(port.host() + 0x810) & PHY_ASLEEP, 0);
        assert_eq!(soc.read(0x0531_0810) & PHY_ASLEEP, 0);
    }
}

#[test]
fn ethernet_uses_the_inner_phy() {
    let soc = Registers::default();
    soc.write(0x0300_0034, 0b101 << 15 | 1 << 2);
    Peripheral::Ethernet.start(&soc);
    assert_eq!(soc.read(0x0300_0034), 0b110 << 15 | 0x3fe1);
    assert_eq!(soc.read(CLOCKS + 0x97c), 1 << 17 | 1 << 1);
    assert_eq!(soc.read(CLOCKS + 0x970), 0b11 << 30);
    assert_eq!(soc.read(CLOCKS + 0x7ac), 1 << 16 | 1);
    assert_eq!(soc.read(0x0300_a028), 1 << 6 | 1 << 4);
    assert_eq!(soc.read(0x0300_a040), 1 << 5);
    assert_eq!(soc.read(PINS), 0x2222_2222);
    assert_eq!(soc.read(PINS + 4), 0x0002_0022);
}

#[test]
fn the_card_slot_gets_its_pins_and_clock() {
    let soc = Registers::default();
    Peripheral::Card.start(&soc);
    assert_eq!(soc.read(PINS + 5 * 0x24), 0x0022_2222);
    assert_eq!(soc.read(CLOCKS + 0x84c), 1 << 16 | 1);
    assert_eq!(soc.read(CLOCKS + 0x830), 1 << 31 | 1 << 24 | 11);
}
