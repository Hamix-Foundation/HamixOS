use super::mmio::Mmio;

#[derive(Clone, Copy)]
pub enum Bus {
    #[cfg(target_arch = "x86_64")]
    Port(u16),
    Mmio {
        base: Mmio,
        shift: u8,
        wide: bool,
    },
}

const THR: usize = 0;
const RBR: usize = 0;
const IER: usize = 1;
const FCR: usize = 2;
const LCR: usize = 3;
const MCR: usize = 4;
const LSR: usize = 5;
const FLOATING_BUS: u8 = 0xff;
const DLL: usize = 0;
const DLM: usize = 1;

#[derive(Clone, Copy)]
pub struct Ns16550 {
    bus: Bus,
}

impl Ns16550 {
    pub const fn new(bus: Bus) -> Self {
        Self { bus }
    }

    pub fn bus(&self) -> Bus {
        self.bus
    }

    fn read(&self, reg: usize) -> u8 {
        match self.bus {
            #[cfg(target_arch = "x86_64")]
            Bus::Port(p) => crate::arch::io::inb(p + reg as u16),
            Bus::Mmio { base, shift, wide } => {
                if wide {
                    base.read32(reg << shift) as u8
                } else {
                    base.read8(reg << shift)
                }
            }
        }
    }

    fn write(&self, reg: usize, v: u8) {
        match self.bus {
            #[cfg(target_arch = "x86_64")]
            Bus::Port(p) => crate::arch::io::outb(p + reg as u16, v),
            Bus::Mmio { base, shift, wide } => {
                if wide {
                    base.write32(reg << shift, v as u32)
                } else {
                    base.write8(reg << shift, v)
                }
            }
        }
    }

    pub fn init(&self, program_baud: bool) {
        self.write(IER, 0);
        if program_baud {
            self.write(LCR, 0x80);
            self.write(DLL, 1);
            self.write(DLM, 0);
        }
        self.write(LCR, 0x03);
        self.write(FCR, 0x07);
        self.write(MCR, 0x03);
    }

    pub fn putc(&self, c: u8) {
        while self.read(LSR) & 0x20 == 0 {
            core::hint::spin_loop();
        }
        self.write(THR, c);
    }

    pub fn is_connected(&self) -> bool {
        self.read(LSR) != FLOATING_BUS
    }

    pub fn getc(&self) -> Option<u8> {
        if self.read(LSR) & 1 != 0 {
            Some(self.read(RBR))
        } else {
            None
        }
    }
}
