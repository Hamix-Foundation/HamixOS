mod clocks;
mod edid;
mod engine;
mod hdmi;
mod timing;

use crate::Soc;

pub use edid::EDID_BYTES;

pub const BYTES_PER_PIXEL: u32 = 4;

pub trait ByteSoc: Soc {
    fn read_byte(&self, address: u32) -> u8;
    fn write_byte(&self, address: u32, value: u8);

    fn change_byte(&self, address: u32, clear: u8, set: u8) {
        self.write_byte(address, self.read_byte(address) & !clear | set);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fault {
    NoMonitor,
    TransmitterSilent,
    TransmitterUnlocked,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Span {
    shown: u32,
    before_sync: u32,
    sync: u32,
    after_sync: u32,
}

impl Span {
    const fn blank(&self) -> u32 {
        self.before_sync + self.sync + self.after_sync
    }

    const fn total(&self) -> u32 {
        self.shown + self.blank()
    }

    const fn sync_to_picture(&self) -> u32 {
        self.sync + self.after_sync
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Mode {
    across: Span,
    down: Span,
    pixel_clock_divider: u32,
    transmitter: hdmi::Tuning,
}

impl Mode {
    pub const HD: Self = Self {
        across: Span {
            shown: 1280,
            before_sync: 110,
            sync: 40,
            after_sync: 220,
        },
        down: Span {
            shown: 720,
            before_sync: 5,
            sync: 5,
            after_sync: 20,
        },
        pixel_clock_divider: 4,
        transmitter: hdmi::Tuning::AT_74_MEGAHERTZ,
    };
    pub const FULL_HD: Self = Self {
        across: Span {
            shown: 1920,
            before_sync: 88,
            sync: 44,
            after_sync: 148,
        },
        down: Span {
            shown: 1080,
            before_sync: 4,
            sync: 5,
            after_sync: 36,
        },
        pixel_clock_divider: 2,
        transmitter: hdmi::Tuning::AT_148_MEGAHERTZ,
    };

    pub const fn width(&self) -> u32 {
        self.across.shown
    }

    pub const fn height(&self) -> u32 {
        self.down.shown
    }

    pub const fn stride(&self) -> u32 {
        self.width() * BYTES_PER_PIXEL
    }

    pub const fn frame_bytes(&self) -> u32 {
        self.stride() * self.height()
    }
}

pub const FRAME_BYTES: u32 = Mode::FULL_HD.frame_bytes();

fn show(soc: &impl ByteSoc, mode: &Mode, frame: u32) -> Result<(), Fault> {
    clocks::start_picture(soc, mode.pixel_clock_divider);
    engine::start(soc, mode, frame);
    timing::start(soc, mode);
    hdmi::transmit(soc, mode)
}

fn wants_full_hd(soc: &impl ByteSoc) -> bool {
    hdmi::read_edid(soc)
        .and_then(|edid| edid::preferred_size(&edid))
        .is_some_and(|(width, height)| width >= Mode::FULL_HD.width() && height >= Mode::FULL_HD.height())
}

pub fn find_monitor(soc: &impl ByteSoc) -> Result<(), Fault> {
    clocks::start_transmitter(soc);
    hdmi::wake(soc);
    match hdmi::has_monitor(soc) {
        true => Ok(()),
        false => Err(Fault::NoMonitor),
    }
}

pub fn start(soc: &impl ByteSoc, frame: u32) -> Result<Mode, Fault> {
    show(soc, &Mode::HD, frame)?;
    if !wants_full_hd(soc) {
        return Ok(Mode::HD);
    }
    show(soc, &Mode::FULL_HD, frame)?;
    Ok(Mode::FULL_HD)
}
