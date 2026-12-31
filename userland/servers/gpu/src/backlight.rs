use hxdriver::{DeviceError, Mmio, pci};
use hxproto::device;

const VENDOR: u16 = 0x8086;
const DISPLAY_CLASS: u32 = 0x03;
const REGISTERS_BAR: u8 = 0;
const BLOCK: u64 = 0xc8000;
const BLOCK_BYTES: usize = 0x1000;
const CONTROL: usize = 0x250;
const LEVEL: usize = 0x254;
const SEPARATE_LEVEL: usize = 0x258;
const ENABLED: u32 = 1 << 31;
const PERCENT: u32 = 100;
const LEAST_PERCENT: u32 = 5;
const WORD: u32 = 0xffff;

#[derive(Clone, Copy)]
enum Layout {
    Shared,
    Separate,
}

const fn layout_of(device: u16) -> Option<Layout> {
    match device >> 8 {
        0x16 | 0x19 | 0x59 | 0x87 => Some(Layout::Shared),
        0x3e | 0x9b | 0x8a | 0x9a | 0x46 | 0xa7 => Some(Layout::Separate),
        _ => None,
    }
}

pub struct Backlight {
    registers: Mmio,
    layout: Layout,
    whole: u32,
    chosen: u32,
}

impl Backlight {
    pub fn find(devices: &device::Client) -> Option<Self> {
        let is_known = |f: &pci::Function| {
            let (vendor, device) = f.ids();
            vendor == VENDOR && f.class() >> 16 == DISPLAY_CLASS && layout_of(device).is_some()
        };
        let functions = pci::find_all(devices, is_known).ok()?;
        functions.iter().find_map(|f| Self::open(devices, f).ok().flatten())
    }

    fn open(devices: &device::Client, function: &pci::Function) -> Result<Option<Self>, DeviceError> {
        let Some(layout) = layout_of(function.ids().1) else {
            return Ok(None);
        };
        let registers = Mmio::bar(devices, function, REGISTERS_BAR, BLOCK, BLOCK_BYTES)?;
        let level: u32 = registers.read(LEVEL);
        let (whole, chosen) = match layout {
            Layout::Shared => (level >> 16, level & WORD),
            Layout::Separate => (level, registers.read(SEPARATE_LEVEL)),
        };
        let is_lit = registers.read::<u32>(CONTROL) & ENABLED != 0;
        let is_sane = is_lit && whole != 0 && level != u32::MAX && chosen <= whole;
        Ok(is_sane.then_some(Self {
            registers,
            layout,
            whole,
            chosen,
        }))
    }

    fn write(&self, level: u32) {
        match self.layout {
            Layout::Shared => self.registers.write(LEVEL, self.whole << 16 | level),
            Layout::Separate => self.registers.write(SEPARATE_LEVEL, level),
        }
    }

    pub fn percent(&self) -> u8 {
        let whole = u64::from(self.whole);
        ((u64::from(self.chosen) * u64::from(PERCENT) + whole / 2) / whole) as u8
    }

    pub fn set_percent(&mut self, percent: u8) {
        let percent = u32::from(percent).clamp(LEAST_PERCENT, PERCENT);
        self.chosen = (u64::from(self.whole) * u64::from(percent) / u64::from(PERCENT)) as u32;
        self.write(self.chosen);
    }

    pub fn set_dark(&self, is_dark: bool) {
        self.write(if is_dark { 0 } else { self.chosen });
    }
}
