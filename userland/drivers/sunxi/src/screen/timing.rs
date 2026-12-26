use super::Mode;
use crate::Soc;
use crate::map::{TIMING, TIMING_ROUTER};

const ENGINE_OUTPUTS: u32 = TIMING_ROUTER + 0x1c;
const FIRST_MIXER_TO_TELEVISION: u32 = 2;
const HDMI_SOURCE: u32 = TIMING_ROUTER + 0x20;
const HDMI_FROM_TELEVISION: u32 = 1 << 28;
const TELEVISION_CLOCK_ON: u32 = 1 << 20;

const GLOBAL: u32 = TIMING;
const GLOBAL_ON: u32 = 1 << 31;
const PADS_TO_HDMI: u32 = 1 << 1;
const PADS_FROM_TELEVISION: u32 = 1 << 0;
const INTERRUPTS: [u32; 2] = [TIMING + 0x04, TIMING + 0x08];
const PINS_FLOATING: [u32; 2] = [TIMING + 0x8c, TIMING + 0xf4];
const POLARITY: u32 = TIMING + 0x88;
const BOTH_SYNCS_POSITIVE: u32 = 0b11 << 24;
const CONTROL: u32 = TIMING + 0x90;
const CONTROL_ON: u32 = 1 << 31;
const START_DELAY_SHIFT: u32 = 4;
const START_DELAY_MAX: u32 = 30;
const SIZES: [u32; 3] = [TIMING + 0x94, TIMING + 0x98, TIMING + 0x9c];
const ACROSS: u32 = TIMING + 0xa0;
const DOWN: u32 = TIMING + 0xa4;
const SYNCS: u32 = TIMING + 0xa8;

pub fn start(soc: &impl Soc, mode: &Mode) {
    let (across, down) = (&mode.across, &mode.down);
    let start_delay = (down.blank() - 2).min(START_DELAY_MAX) << START_DELAY_SHIFT;
    soc.write(ENGINE_OUTPUTS, FIRST_MIXER_TO_TELEVISION);
    soc.write(HDMI_SOURCE, HDMI_FROM_TELEVISION | TELEVISION_CLOCK_ON);
    soc.write(GLOBAL, 0);
    INTERRUPTS.into_iter().for_each(|register| soc.write(register, 0));
    PINS_FLOATING.into_iter().for_each(|register| soc.write(register, !0));
    soc.write(CONTROL, start_delay);
    for register in SIZES {
        soc.write(register, (across.shown - 1) << 16 | (down.shown - 1));
    }
    soc.write(ACROSS, (across.total() - 1) << 16 | (across.sync_to_picture() - 1));
    soc.write(DOWN, (down.total() * 2) << 16 | (down.sync_to_picture() - 1));
    soc.write(SYNCS, (across.sync - 1) << 16 | (down.sync - 1));
    soc.write(POLARITY, BOTH_SYNCS_POSITIVE);
    soc.write(GLOBAL, GLOBAL_ON | PADS_TO_HDMI | PADS_FROM_TELEVISION);
    soc.write(CONTROL, CONTROL_ON | start_delay);
}
