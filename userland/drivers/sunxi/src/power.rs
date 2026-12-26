use crate::Soc;
use crate::map::{CLOCKS, PINS};

const CARD_CLOCK: u32 = CLOCKS + 0x830;
const CARD_BUS: u32 = CLOCKS + 0x84c;
const RESET_SHIFT: u32 = 16;
const CLOCK_ON: u32 = 1 << 31;
const FROM_PERIPHERAL_PLL: u32 = 1 << 24;
const SPLIT_BY_TWELVE: u32 = 11;
const FIFTY_MEGAHERTZ: u32 = FROM_PERIPHERAL_PLL | SPLIT_BY_TWELVE;
const SETTLE_MICROSECONDS: u32 = 10;

const BANK_BYTES: u32 = 0x24;
const MODE_BITS: u32 = 4;
const PINS_PER_MODE_WORD: u32 = 8;
const STRENGTH_OFFSET: u32 = 0x14;
const STRENGTH_BITS: u32 = 2;
const PINS_PER_STRENGTH_WORD: u32 = 16;
pub const STRONGEST: u32 = 3;
pub const SECOND_FUNCTION: u32 = 2;

const CARD_PINS: core::ops::Range<u32> = 0..6;

#[derive(Clone, Copy)]
pub enum Bank {
    A = 0,
    F = 5,
}

pub fn open_gate(soc: &impl Soc, register: u32, line: u32) {
    soc.change(register, 0, 1 << (line + RESET_SHIFT));
    soc.change(register, 0, 1 << line);
}

pub fn restart_gate(soc: &impl Soc, register: u32, line: u32) {
    soc.change(register, 1 << (line + RESET_SHIFT), 0);
    soc.pause(SETTLE_MICROSECONDS);
    open_gate(soc, register, line);
}

pub fn route(soc: &impl Soc, bank: Bank, pin: u32, function: u32, strength: u32) {
    let base = PINS + bank as u32 * BANK_BYTES;
    let mode = pin % PINS_PER_MODE_WORD * MODE_BITS;
    soc.change(base + pin / PINS_PER_MODE_WORD * 4, 0xf << mode, function << mode);
    let level = pin % PINS_PER_STRENGTH_WORD * STRENGTH_BITS;
    soc.change(
        base + STRENGTH_OFFSET + pin / PINS_PER_STRENGTH_WORD * 4,
        0b11 << level,
        strength << level,
    );
}

pub fn start_card(soc: &impl Soc) {
    CARD_PINS.for_each(|pin| route(soc, Bank::F, pin, SECOND_FUNCTION, STRONGEST - 1));
    restart_gate(soc, CARD_BUS, 0);
    soc.write(CARD_CLOCK, FIFTY_MEGAHERTZ);
    soc.write(CARD_CLOCK, FIFTY_MEGAHERTZ | CLOCK_ON);
    soc.pause(SETTLE_MICROSECONDS);
}
