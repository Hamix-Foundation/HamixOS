use alloc::vec::Vec;

use hxproto::vfs::Error;
use hxrt::space::{self, PAGE_SIZE};
use hxrt::sys::abi::{CPtr, Rights};

pub type Bytes = [u8; PAGE_SIZE];

pub struct Frame {
    slot: usize,
    cap: CPtr,
    reader: Option<CPtr>,
    lent: bool,
    lent_writable: bool,
}

pub struct Frames {
    va: usize,
    capacity: usize,
    next: usize,
    idle: Vec<(usize, CPtr)>,
}

impl Frames {
    pub fn new(pages: u64) -> Result<Self, Error> {
        let capacity = usize::try_from(pages).map_err(|_| Error::NoMemory)?;
        let va = match capacity {
            0 => 0,
            n => space::reserve(n * PAGE_SIZE).map_err(|_| Error::NoMemory)?,
        };
        Ok(Self {
            va,
            capacity,
            next: 0,
            idle: Vec::new(),
        })
    }

    fn address(&self, slot: usize) -> usize {
        self.va + slot * PAGE_SIZE
    }

    pub fn take(&mut self) -> Result<Frame, Error> {
        self.idle.try_reserve(1).map_err(|_| Error::NoMemory)?;
        let (slot, cap) = match self.idle.pop() {
            Some((slot, cap)) => {
                unsafe { core::ptr::write_bytes(self.address(slot) as *mut u8, 0, PAGE_SIZE) };
                (slot, cap)
            }
            None if self.next < self.capacity => {
                let cap = space::map_new_page(self.address(self.next)).map_err(|_| Error::NoMemory)?;
                self.next += 1;
                (self.next - 1, cap)
            }
            None => return Err(Error::NoSpace),
        };
        Ok(Frame {
            slot,
            cap,
            reader: None,
            lent: false,
            lent_writable: false,
        })
    }

    pub fn give(&mut self, frame: Frame) {
        if frame.lent {
            let _ = space::revoke(frame.cap);
        }
        if let Some(reader) = frame.reader {
            let _ = space::destroy(reader);
        }
        self.idle.push((frame.slot, frame.cap));
    }

    pub fn bytes(&self, frame: &Frame) -> &Bytes {
        unsafe { &*(self.address(frame.slot) as *const Bytes) }
    }

    pub fn bytes_mut(&mut self, frame: &Frame) -> &mut Bytes {
        unsafe { &mut *(self.address(frame.slot) as *mut Bytes) }
    }

    pub fn lend(frame: &mut Frame, writable: bool) -> Result<CPtr, Error> {
        let cap = match (writable, frame.reader) {
            (true, _) => frame.cap,
            (false, Some(reader)) => reader,
            (false, None) => {
                let reader = space::mint(frame.cap, Rights::READ, 0).map_err(|_| Error::NoMemory)?;
                frame.reader = Some(reader);
                reader
            }
        };
        frame.lent = true;
        frame.lent_writable |= writable;
        Ok(cap)
    }

    pub fn is_written_elsewhere(frame: &Frame) -> bool {
        frame.lent_writable && (frame.reader.is_some() || space::is_lent(frame.cap))
    }
}

impl Drop for Frames {
    fn drop(&mut self) {
        for (_, cap) in self.idle.drain(..) {
            let _ = space::revoke_and_destroy(cap);
        }
        if self.capacity > 0 {
            space::release(self.va, self.capacity * PAGE_SIZE);
        }
    }
}
