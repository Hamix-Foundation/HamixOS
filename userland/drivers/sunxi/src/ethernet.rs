use crate::Soc;
use crate::map::{CLOCKS, EFUSES, PULSES, SYSTEM_CONTROL};
use crate::power::{Bank, SECOND_FUNCTION, STRONGEST, open_gate, restart_gate, route};

const PULSE_BUS: u32 = CLOCKS + 0x7ac;
const PHY_REFERENCE: u32 = CLOCKS + 0x970;
const PHY_REFERENCE_ON: u32 = 1 << 31 | 1 << 30;
const BUS: u32 = CLOCKS + 0x97c;
const SECOND_CONTROLLER: u32 = 1;

const PULSE_PAIR_CLOCK: u32 = PULSES + 0x28;
const PULSE_ENABLE: u32 = PULSES + 0x40;
const FIFTH_CHANNEL: u32 = 1 << 5;
const PAIR_CLOCK_ON: u32 = 1 << 4;
const PAIR_CLOCK_SOURCE: u32 = 0b11 << 7;
const PASS_CRYSTAL_THROUGH: u32 = 1 << 6;
const PULSE_PIN: u32 = 12;
const MAC_PINS: core::ops::Range<u32> = 0..10;

const INTERFACE: u32 = SYSTEM_CONTROL + 0x34;
const INNER_PHY: u32 = 1 << 15;
const INNER_PHY_OFF: u32 = 1 << 16;
const GIGABIT_INTERFACE: u32 = 1 << 2;
const REDUCED_INTERFACE: u32 = 1 << 13;
const CLOCK_SOURCE: u32 = 0b11;
const CLOCK_FROM_PINS: u32 = 1;
const TRANSMIT_DELAY: u32 = 0b111 << 10;
const RECEIVE_DELAY: u32 = 0b1_1111 << 5;
const BOARD_TRANSMIT_DELAY: u32 = 7 << 10;
const BOARD_RECEIVE_DELAY: u32 = 31 << 5;
const PHY_START_MICROSECONDS: u32 = 10_000;

const CHIP_IDENTITY: u32 = EFUSES + 0x200;
const CHIP_IDENTITY_WORDS: u32 = 4;
const CALIBRATION: u32 = CHIP_IDENTITY + 0x2c;
const LOCALLY_ADMINISTERED: u8 = 0b10;
const HASH_START: u64 = 0xcbf2_9ce4_8422_2325;
const HASH_FACTOR: u64 = 0x0000_0100_0000_01b3;

pub fn calibration(soc: &impl Soc) -> u16 {
    soc.read(CALIBRATION) as u16
}

pub fn station(soc: &impl Soc) -> [u8; 6] {
    let hash = (0..CHIP_IDENTITY_WORDS)
        .flat_map(|word| soc.read(CHIP_IDENTITY + word * 4).to_le_bytes())
        .fold(HASH_START, |hash, byte| {
            (hash ^ u64::from(byte)).wrapping_mul(HASH_FACTOR)
        });
    let [_, _, a, b, c, d, e, _] = hash.to_le_bytes();
    [LOCALLY_ADMINISTERED, a, b, c, d, e]
}

fn feed_phy_clock(soc: &impl Soc) {
    route(soc, Bank::A, PULSE_PIN, SECOND_FUNCTION, 1);
    open_gate(soc, PULSE_BUS, 0);
    soc.change(
        PULSE_PAIR_CLOCK,
        PAIR_CLOCK_SOURCE,
        PASS_CRYSTAL_THROUGH | PAIR_CLOCK_ON,
    );
    soc.change(PULSE_ENABLE, 0, FIFTH_CHANNEL);
}

pub fn start(soc: &impl Soc) {
    MAC_PINS.for_each(|pin| route(soc, Bank::A, pin, SECOND_FUNCTION, STRONGEST));
    feed_phy_clock(soc);
    soc.change(PHY_REFERENCE, 0, PHY_REFERENCE_ON);
    restart_gate(soc, BUS, SECOND_CONTROLLER);
    soc.change(INTERFACE, INNER_PHY, INNER_PHY_OFF);
    soc.change(
        INTERFACE,
        GIGABIT_INTERFACE | CLOCK_SOURCE | TRANSMIT_DELAY | RECEIVE_DELAY,
        REDUCED_INTERFACE | CLOCK_FROM_PINS | BOARD_TRANSMIT_DELAY | BOARD_RECEIVE_DELAY,
    );
    soc.pause(PHY_START_MICROSECONDS);
}
