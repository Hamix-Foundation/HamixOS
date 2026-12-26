use core::sync::atomic::{Ordering, fence};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fault {
    Unsupported,
    Unresponsive,
    OutOfMemory,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Signal {
    Polled,
    Message,
    MessageTable,
}

pub trait Memory {
    fn address(&self) -> u64;
    fn read(&self, at: usize) -> u32;
    fn write(&self, at: usize, value: u32);
    fn copy_out(&self, at: usize, out: &mut [u8]);
    fn bytes_mut(&mut self, at: usize, length: usize) -> &mut [u8];

    fn settle() {
        fence(Ordering::SeqCst);
    }
}

pub trait Board {
    type Memory: Memory;

    fn read8(&self, at: usize) -> u8;
    fn read16(&self, at: usize) -> u16;
    fn read32(&self, at: usize) -> u32;
    fn write8(&self, at: usize, value: u8);
    fn write16(&self, at: usize, value: u16);
    fn write32(&self, at: usize, value: u32);
    fn contiguous(&self, bytes: usize) -> Result<Self::Memory, Fault>;
    fn pause(&self, microseconds: u32);

    fn change8(&self, at: usize, clear: u8, set: u8) {
        self.write8(at, self.read8(at) & !clear | set);
    }

    fn change32(&self, at: usize, clear: u32, set: u32) {
        self.write32(at, self.read32(at) & !clear | set);
    }

    fn settles(&self, polls: u32, interval: u32, mut settled: impl FnMut(&Self) -> bool) -> bool {
        (0..polls).any(|_| {
            settled(self) || {
                self.pause(interval);
                false
            }
        }) || settled(self)
    }
}
