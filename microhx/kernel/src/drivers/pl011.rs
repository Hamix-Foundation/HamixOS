use super::mmio::Mmio;

const DR: usize = 0x00;
const FR: usize = 0x18;
const CR: usize = 0x30;
const IMSC: usize = 0x38;
const ICR: usize = 0x44;

const FR_TXFF: u32 = 1 << 5;
const FR_RXFE: u32 = 1 << 4;

#[derive(Clone, Copy)]
pub struct Pl011 {
    base: Mmio,
}

impl Pl011 {
    pub const fn new(base: usize) -> Self {
        Self { base: Mmio(base) }
    }

    pub fn base(&self) -> usize {
        self.base.0
    }

    pub fn init(&self) {
        self.base.write32(IMSC, 0);
        self.base.write32(ICR, 0x7ff);
        let cr = self.base.read32(CR);
        self.base.write32(CR, cr | 0x301);
    }

    pub fn putc(&self, c: u8) {
        while self.base.read32(FR) & FR_TXFF != 0 {
            core::hint::spin_loop();
        }
        self.base.write32(DR, c as u32);
    }

    pub fn getc(&self) -> Option<u8> {
        if self.base.read32(FR) & FR_RXFE != 0 {
            None
        } else {
            Some(self.base.read32(DR) as u8)
        }
    }
}
