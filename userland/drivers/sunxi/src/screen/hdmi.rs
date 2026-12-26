use super::{ByteSoc, EDID_BYTES, Fault, Mode, Span};
use crate::map::HDMI;

const PHY_RESISTOR: u32 = HDMI + 0x1_0004;
const PHY_RESISTOR_FIELD: u32 = 0xffff << 16;
const PHY_RESISTOR_TRIMMED: u32 = 0x80c0 << 16;

const EDID_EVENTS: u32 = HDMI + 0x0105;
const PHY_BUS_EVENTS: u32 = HDMI + 0x0108;
const BUS_FAILED: u8 = 1 << 0;
const BUS_DONE: u8 = 1 << 1;
const BUS_EVENTS: u8 = BUS_FAILED | BUS_DONE;

const INPUT_FORMAT: u32 = HDMI + 0x0200;
const INPUT_RGB: u8 = 1;
const BLANK_STUFFING: u32 = HDMI + 0x0201;
const BLANK_STUFFING_ON: u8 = 0b111;
const BLANK_VALUES: core::ops::Range<u32> = HDMI + 0x0202..HDMI + 0x0208;
const PACKET_DEPTH: u32 = HDMI + 0x0801;
const PACKET_DEPTH_24_BITS: u8 = 4 << 4;
const PACKET_STUFFING: u32 = HDMI + 0x0802;
const PACKET_STUFFING_ON: u8 = 0b10_0111;
const PACKET_REMAP: u32 = HDMI + 0x0803;
const PACKET_PATH: u32 = HDMI + 0x0804;
const PACKET_PATH_FIELD: u8 = 0x7f;
const PACKET_BYPASSED: u8 = 0x47;

const FRAME_INPUT: u32 = HDMI + 0x1000;
const FRAME_ALL_POSITIVE: u8 = 0b111 << 4;
const FRAME_WIDTH: u32 = HDMI + 0x1001;
const FRAME_BLANK_ACROSS: u32 = HDMI + 0x1003;
const FRAME_HEIGHT: u32 = HDMI + 0x1005;
const FRAME_BLANK_DOWN: u32 = HDMI + 0x1007;
const FRAME_BEFORE_SYNC_ACROSS: u32 = HDMI + 0x1008;
const FRAME_SYNC_ACROSS: u32 = HDMI + 0x100a;
const FRAME_BEFORE_SYNC_DOWN: u32 = HDMI + 0x100c;
const FRAME_SYNC_DOWN: u32 = HDMI + 0x100d;
const FRAME_CONTROL_PERIODS: [(u32, u8); 6] = [
    (HDMI + 0x1011, 12),
    (HDMI + 0x1012, 32),
    (HDMI + 0x1013, 1),
    (HDMI + 0x1014, 0x0b),
    (HDMI + 0x1015, 0x16),
    (HDMI + 0x1016, 0x21),
];
const FRAME_AUTOMATIC_PACKETS: u32 = HDMI + 0x10b7;
const FRAME_DEPTH_PACKETS: u8 = 1 << 2;

const PHY_POWER: u32 = HDMI + 0x3000;
const PHY_DATA_ENABLE_POSITIVE: u8 = 1 << 1;
const PHY_SECOND_INTERFACE: u8 = 1 << 0;
const PHY_TRANSMITS: u8 = 1 << 3;
const PHY_DEEP_SLEEP: u8 = 1 << 4;
const PHY_KEEPS_SETTINGS: u8 = 1 << 5;
const PHY_TEST: u32 = HDMI + 0x3001;
const PHY_TEST_CLEAR: u8 = 1 << 5;
const PHY_STATUS: u32 = HDMI + 0x3004;
const PHY_LOCKED: u8 = 1 << 0;
const PHY_MONITOR_PRESENT: u8 = 1 << 1;
const PHY_BUS_TARGET: u32 = HDMI + 0x3020;
const PHY_BUS_REGISTER: u32 = HDMI + 0x3021;
const PHY_BUS_HIGH: u32 = HDMI + 0x3022;
const PHY_BUS_LOW: u32 = HDMI + 0x3023;
const PHY_BUS_COMMAND: u32 = HDMI + 0x3026;
const PHY_BUS_WRITE: u8 = 1 << 4;
const PHY_ADDRESS: u8 = 0x69;

const CLOCKS_OFF: u32 = HDMI + 0x4001;
const CLOCKS_ONLY_PIXEL: u8 = 0x7e;
const CLOCKS_PIXEL_AND_LINK: u8 = 0x7c;
const RESETS: u32 = HDMI + 0x4002;
const RESET_LINK: u8 = !(1 << 1);
const COLOUR_CONVERTER_ROUTE: u32 = HDMI + 0x4004;
const PHY_RESET: u32 = HDMI + 0x4005;
const RETURN_CHANNEL_RESET: u32 = HDMI + 0x4007;
const PROTECTION: u32 = HDMI + 0x5000;
const PROTECTION_LISTENS: u8 = 1 << 2;
const PROTECTION_ENCRYPTION: u32 = HDMI + 0x5001;
const PROTECTION_ENCRYPTION_OFF: u8 = 1 << 1;
const PROTECTION_POLARITY: u32 = HDMI + 0x5009;
const PROTECTION_DATA_ENABLE_POSITIVE: u8 = 1 << 4;

const EDID_TARGET: u32 = HDMI + 0x7e00;
const EDID_REGISTER: u32 = HDMI + 0x7e01;
const EDID_DATA: u32 = HDMI + 0x7e03;
const EDID_COMMAND: u32 = HDMI + 0x7e04;
const EDID_READ: u8 = 1 << 0;
const EDID_DONE_LEVEL: (u32, u8) = (HDMI + 0x7e05, 1 << 3);
const EDID_FAILURE_LEVELS: (u32, u8) = (HDMI + 0x7e06, 1 << 7 | 1 << 3);
const EDID_SPEED: u32 = HDMI + 0x7e07;
const EDID_RESET: u32 = HDMI + 0x7e09;
const EDID_ADDRESS: u8 = 0x50;

const POLLS: u32 = 100;
const POLL_MICROSECONDS: u32 = 100;
const MONITOR_POLLS: u32 = 1000;
const START_ATTEMPTS: usize = 2;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Tuning([(u8, u16); 9]);

impl Tuning {
    pub const AT_74_MEGAHERTZ: Self = Self::new(0x0072, 0x0013);
    pub const AT_148_MEGAHERTZ: Self = Self::new(0x0051, 0x0019);

    const fn new(multiplier: u16, current: u16) -> Self {
        Self([
            (0x06, multiplier),
            (0x15, 0x0003),
            (0x10, current),
            (0x13, 0),
            (0x17, 0x0006),
            (0x19, 0x0004),
            (0x09, 0x8019),
            (0x0e, 0x0290),
            (0x05, 0x8000),
        ])
    }
}

fn settles(soc: &impl ByteSoc, polls: u32, is_ready: impl Fn() -> bool) -> bool {
    (0..polls).any(|_| {
        is_ready() || {
            soc.pause(POLL_MICROSECONDS);
            false
        }
    })
}

fn bus_finishes(soc: &impl ByteSoc, events: u32) -> bool {
    settles(soc, POLLS, || soc.read_byte(events) & BUS_EVENTS != 0) && soc.read_byte(events) & BUS_FAILED == 0
}

pub fn wake(soc: &impl ByteSoc) {
    soc.change(PHY_RESISTOR, PHY_RESISTOR_FIELD, PHY_RESISTOR_TRIMMED);
}

pub fn has_monitor(soc: &impl ByteSoc) -> bool {
    settles(soc, MONITOR_POLLS, || {
        soc.read_byte(PHY_STATUS) & PHY_MONITOR_PRESENT != 0
    })
}

pub fn read_edid(soc: &impl ByteSoc) -> Option<[u8; EDID_BYTES]> {
    soc.write_byte(EDID_RESET, 0);
    soc.write_byte(EDID_SPEED, 0);
    for (register, value) in [EDID_DONE_LEVEL, EDID_FAILURE_LEVELS] {
        soc.write_byte(register, value);
    }
    soc.write_byte(EDID_TARGET, EDID_ADDRESS);
    let mut edid = [0; EDID_BYTES];
    for (register, byte) in (0..).zip(&mut edid) {
        soc.write_byte(EDID_EVENTS, BUS_EVENTS);
        soc.write_byte(EDID_REGISTER, register);
        soc.write_byte(EDID_COMMAND, EDID_READ);
        if !bus_finishes(soc, EDID_EVENTS) {
            return None;
        }
        *byte = soc.read_byte(EDID_DATA);
    }
    Some(edid)
}

fn write_phy(soc: &impl ByteSoc, register: u8, value: u16) -> Result<(), Fault> {
    let [high, low] = value.to_be_bytes();
    soc.write_byte(PHY_BUS_EVENTS, BUS_EVENTS);
    soc.write_byte(PHY_BUS_REGISTER, register);
    soc.write_byte(PHY_BUS_HIGH, high);
    soc.write_byte(PHY_BUS_LOW, low);
    soc.write_byte(PHY_BUS_COMMAND, PHY_BUS_WRITE);
    match bus_finishes(soc, PHY_BUS_EVENTS) {
        true => Ok(()),
        false => Err(Fault::TransmitterSilent),
    }
}

fn start_phy(soc: &impl ByteSoc, tuning: &Tuning) -> Result<(), Fault> {
    let is_locked = || soc.read_byte(PHY_STATUS) & PHY_LOCKED != 0;
    soc.change_byte(PHY_POWER, PHY_SECOND_INTERFACE, PHY_DATA_ENABLE_POSITIVE);
    soc.change_byte(PHY_POWER, PHY_TRANSMITS, 0);
    settles(soc, POLLS, || !is_locked());
    soc.change_byte(PHY_POWER, 0, PHY_DEEP_SLEEP);
    soc.change_byte(PHY_POWER, 0, PHY_KEEPS_SETTINGS);
    soc.write_byte(PHY_RESET, 1);
    soc.write_byte(PHY_RESET, 0);
    soc.write_byte(RETURN_CHANNEL_RESET, 1);
    soc.change_byte(PHY_TEST, 0, PHY_TEST_CLEAR);
    soc.write_byte(PHY_BUS_TARGET, PHY_ADDRESS);
    soc.change_byte(PHY_TEST, PHY_TEST_CLEAR, 0);
    for (register, value) in tuning.0 {
        write_phy(soc, register, value)?;
    }
    soc.change_byte(PHY_POWER, 0, PHY_TRANSMITS);
    soc.change_byte(PHY_POWER, PHY_DEEP_SLEEP, 0);
    match settles(soc, POLLS, is_locked) {
        true => Ok(()),
        false => Err(Fault::TransmitterUnlocked),
    }
}

fn write_wide(soc: &impl ByteSoc, register: u32, value: u32) {
    soc.write_byte(register + 1, (value >> 8) as u8);
    soc.write_byte(register, value as u8);
}

fn describe_frame(soc: &impl ByteSoc, across: &Span, down: &Span) {
    soc.write_byte(FRAME_INPUT, FRAME_ALL_POSITIVE);
    write_wide(soc, FRAME_WIDTH, across.shown);
    write_wide(soc, FRAME_HEIGHT, down.shown);
    write_wide(soc, FRAME_BLANK_ACROSS, across.blank());
    write_wide(soc, FRAME_BEFORE_SYNC_ACROSS, across.before_sync);
    write_wide(soc, FRAME_SYNC_ACROSS, across.sync);
    soc.write_byte(FRAME_BLANK_DOWN, down.blank() as u8);
    soc.write_byte(FRAME_BEFORE_SYNC_DOWN, down.before_sync as u8);
    soc.write_byte(FRAME_SYNC_DOWN, down.sync as u8);
}

fn open_picture_path(soc: &impl ByteSoc) {
    for (register, value) in FRAME_CONTROL_PERIODS {
        soc.write_byte(register, value);
    }
    soc.write_byte(CLOCKS_OFF, CLOCKS_ONLY_PIXEL);
    soc.write_byte(CLOCKS_OFF, CLOCKS_PIXEL_AND_LINK);
    soc.write_byte(COLOUR_CONVERTER_ROUTE, 0);
    soc.write_byte(PACKET_DEPTH, PACKET_DEPTH_24_BITS);
    soc.change_byte(FRAME_AUTOMATIC_PACKETS, FRAME_DEPTH_PACKETS, 0);
    soc.change_byte(PACKET_STUFFING, 0, PACKET_STUFFING_ON);
    soc.write_byte(PACKET_REMAP, 0);
    soc.change_byte(PACKET_PATH, PACKET_PATH_FIELD, PACKET_BYPASSED);
    soc.write_byte(INPUT_FORMAT, INPUT_RGB);
    soc.write_byte(BLANK_STUFFING, BLANK_STUFFING_ON);
    BLANK_VALUES.for_each(|register| soc.write_byte(register, 0));
    soc.change_byte(PROTECTION, PROTECTION_LISTENS, 0);
    soc.change_byte(PROTECTION_POLARITY, 0, PROTECTION_DATA_ENABLE_POSITIVE);
    soc.change_byte(PROTECTION_ENCRYPTION, 0, PROTECTION_ENCRYPTION_OFF);
}

pub fn transmit(soc: &impl ByteSoc, mode: &Mode) -> Result<(), Fault> {
    describe_frame(soc, &mode.across, &mode.down);
    for _ in 0..START_ATTEMPTS {
        start_phy(soc, &mode.transmitter)?;
    }
    open_picture_path(soc);
    soc.write_byte(RESETS, RESET_LINK);
    soc.write_byte(FRAME_INPUT, FRAME_ALL_POSITIVE);
    Ok(())
}
