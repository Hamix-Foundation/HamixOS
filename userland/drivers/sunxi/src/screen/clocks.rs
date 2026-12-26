use crate::Soc;
use crate::map::{CLOCKS, SYSTEM_CONTROL};
use crate::power::open_gate;

const VIDEO_PLL: u32 = CLOCKS + 0x40;
const PLL_ON: u32 = 1 << 31;
const PLL_LOCK_WATCHED: u32 = 1 << 29;
const PLL_LOCKED: u32 = 1 << 28;
const PLL_OUTPUT_ON: u32 = 1 << 27;
const PLL_TIMES_99: u32 = 98 << 8;
const PLL_HALVED: u32 = 1 << 1;
const PLL_297_MEGAHERTZ: u32 = PLL_ON | PLL_LOCK_WATCHED | PLL_TIMES_99 | PLL_HALVED;
const PLL_POLLS: u32 = 100;
const PLL_POLL_MICROSECONDS: u32 = 10;

const CLOCK_ON: u32 = 1 << 31;
const ENGINE_CLOCK: u32 = CLOCKS + 0x600;
const ENGINE_BUS: u32 = CLOCKS + 0x60c;
const FROM_PERIPHERAL_PLL: u32 = 1 << 24;
const HALVED: u32 = 1;
const HDMI_CLOCK: u32 = CLOCKS + 0xb00;
const HDMI_SLOW_CLOCK: u32 = CLOCKS + 0xb04;
const HDMI_BUS: u32 = CLOCKS + 0xb1c;
const HDMI_PHY_RESET_RELEASED: u32 = 1 << 17;
const TIMING_ROUTER_BUS: u32 = CLOCKS + 0xb5c;
const TIMING_CLOCK: u32 = CLOCKS + 0xb80;
const TIMING_BUS: u32 = CLOCKS + 0xb9c;

const SHARED_MEMORY: u32 = SYSTEM_CONTROL + 0x04;
const MEMORY_TO_PROCESSOR: u32 = 1 << 24;

fn start_video_pll(soc: &impl Soc) {
    soc.write(VIDEO_PLL, PLL_297_MEGAHERTZ);
    for _ in 0..PLL_POLLS {
        if soc.read(VIDEO_PLL) & PLL_LOCKED != 0 {
            break;
        }
        soc.pause(PLL_POLL_MICROSECONDS);
    }
    soc.write(VIDEO_PLL, PLL_297_MEGAHERTZ | PLL_OUTPUT_ON);
}

pub fn start_transmitter(soc: &impl Soc) {
    soc.write(HDMI_SLOW_CLOCK, CLOCK_ON);
    open_gate(soc, HDMI_BUS, 0);
    soc.change(HDMI_BUS, 0, HDMI_PHY_RESET_RELEASED);
}

pub fn start_picture(soc: &impl Soc, pixel_clock_divider: u32) {
    let pixel_clock = CLOCK_ON | (pixel_clock_divider - 1);
    start_video_pll(soc);
    soc.change(SHARED_MEMORY, MEMORY_TO_PROCESSOR, 0);
    soc.write(ENGINE_CLOCK, CLOCK_ON | FROM_PERIPHERAL_PLL | HALVED);
    open_gate(soc, ENGINE_BUS, 0);
    soc.write(HDMI_CLOCK, pixel_clock);
    open_gate(soc, TIMING_ROUTER_BUS, 0);
    soc.write(TIMING_CLOCK, pixel_clock);
    open_gate(soc, TIMING_BUS, 0);
}
