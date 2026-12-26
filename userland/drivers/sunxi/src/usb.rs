use crate::Soc;
use crate::map::CLOCKS;
use crate::power::open_gate;

pub const COMPANION_OFFSET: usize = 0x400;

const PHY_CLOCK: u32 = CLOCKS + 0xa70;
const BUS: u32 = CLOCKS + 0xa8c;
const COMPANION_CLOCK_ON: u32 = 1 << 31;
const PHY_RESET_RELEASED: u32 = 1 << 30;
const PHY_CLOCK_ON: u32 = 1 << 29;
const COMPANION_LINE: u32 = 0;
const HOST_LINE: u32 = 4;

const PHY_CONTROL: u32 = 0x810;
const PHY_BRIDGE: u32 = 0x800;
const PHY_ASLEEP: u32 = 1 << 3;
const BRIDGE_TO_PHY: u32 = 1 << 0;
const BURST_ALIGNED: u32 = 1 << 8;
const BURST_FOUR: u32 = 1 << 9;
const BURST_EIGHT: u32 = 1 << 10;
const PHY_WAKE_MICROSECONDS: u32 = 100;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Port {
    One = 1,
    Two = 2,
    Three = 3,
}

impl Port {
    pub const fn host(self) -> u32 {
        match self {
            Self::One => 0x0520_0000,
            Self::Two => 0x0531_0000,
            Self::Three => 0x0531_1000,
        }
    }
}

fn power(soc: &impl Soc, port: Port) {
    let line = port as u32;
    soc.change(PHY_CLOCK + line * 4, 0, PHY_CLOCK_ON | COMPANION_CLOCK_ON);
    soc.change(PHY_CLOCK + line * 4, 0, PHY_RESET_RELEASED);
    open_gate(soc, BUS, COMPANION_LINE + line);
    open_gate(soc, BUS, HOST_LINE + line);
    soc.change(port.host() + PHY_CONTROL, PHY_ASLEEP, 0);
}

pub fn start(soc: &impl Soc, port: Port) {
    if port != Port::Two {
        power(soc, Port::Two);
    }
    power(soc, port);
    soc.change(
        port.host() + PHY_BRIDGE,
        0,
        BRIDGE_TO_PHY | BURST_ALIGNED | BURST_FOUR | BURST_EIGHT,
    );
    soc.pause(PHY_WAKE_MICROSECONDS);
}
