use core::ptr::{read_volatile, write_volatile};

#[derive(Clone, Copy)]
pub struct Mmio(pub usize);

impl Mmio {
    pub fn read32(self, off: usize) -> u32 {
        unsafe { read_volatile((self.0 + off) as *const u32) }
    }

    pub fn write32(self, off: usize, v: u32) {
        unsafe { write_volatile((self.0 + off) as *mut u32, v) }
    }

    #[cfg(feature = "orangepi-zero2w")]
    pub fn read16(self, off: usize) -> u16 {
        unsafe { read_volatile((self.0 + off) as *const u16) }
    }

    #[cfg(feature = "orangepi-zero2w")]
    pub fn write16(self, off: usize, v: u16) {
        unsafe { write_volatile((self.0 + off) as *mut u16, v) }
    }

    pub fn read8(self, off: usize) -> u8 {
        unsafe { read_volatile((self.0 + off) as *const u8) }
    }

    pub fn write8(self, off: usize, v: u8) {
        unsafe { write_volatile((self.0 + off) as *mut u8, v) }
    }

    pub fn read64(self, off: usize) -> u64 {
        unsafe { read_volatile((self.0 + off) as *const u64) }
    }

    pub fn write64(self, off: usize, v: u64) {
        unsafe { write_volatile((self.0 + off) as *mut u64, v) }
    }
}
