use alloc::rc::Rc;
use alloc::vec::Vec;
use core::cell::Cell;

use hxproto::Cap;
use hxproto::vfs;
use hxrt::space::{self, PAGE_SIZE};
use hxrt::sys::abi::{CPtr, Rights};

const MAX_POOL_BYTES: usize = 256 * 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MemoryError {
    BadSize,
    BadFile(vfs::Error),
    NotLent(usize, vfs::Error),
    OverAllowance,
    NoMemory,
}

pub struct Allowance(Cell<usize>);

impl Allowance {
    pub const fn new(bytes: usize) -> Self {
        Self(Cell::new(bytes))
    }

    fn take(&self, bytes: usize) -> Result<(), MemoryError> {
        let left = self.0.get().checked_sub(bytes).ok_or(MemoryError::OverAllowance)?;
        self.0.set(left);
        Ok(())
    }

    fn give_back(&self, bytes: usize) {
        self.0.set(self.0.get() + bytes);
    }
}

pub struct Mapping {
    allowance: Rc<Allowance>,
    file: vfs::Client,
    va: usize,
    bytes: usize,
    size: usize,
    frames: Vec<CPtr>,
}

impl Mapping {
    pub fn map(file: vfs::Client, size: usize, allowance: &Rc<Allowance>) -> Result<Self, MemoryError> {
        match Self::room_for(&file, size, allowance) {
            Ok((va, bytes)) => Self {
                allowance: allowance.clone(),
                file,
                va,
                bytes,
                size,
                frames: Vec::new(),
            }
            .filled(),
            Err(e) => {
                let _ = file.release();
                Err(e)
            }
        }
    }

    fn room_for(file: &vfs::Client, size: usize, allowance: &Allowance) -> Result<(usize, usize), MemoryError> {
        if size == 0 || size > MAX_POOL_BYTES {
            return Err(MemoryError::BadSize);
        }
        file.hold_size().map_err(MemoryError::BadFile)?;
        let bytes = size.next_multiple_of(PAGE_SIZE);
        allowance.take(bytes)?;
        match space::reserve(bytes) {
            Ok(va) => Ok((va, bytes)),
            Err(_) => {
                allowance.give_back(bytes);
                Err(MemoryError::NoMemory)
            }
        }
    }

    fn filled(mut self) -> Result<Self, MemoryError> {
        for index in 0..self.bytes / PAGE_SIZE {
            let lent = self.file.map_page(index as u64, false);
            let Cap::Slot(frame) = lent.map_err(|e| MemoryError::NotLent(index, e))? else {
                return Err(MemoryError::NotLent(index, vfs::Error::Invalid));
            };
            self.frames.push(frame);
            space::map_frame(frame, self.va + index * PAGE_SIZE, Rights::READ).map_err(|_| MemoryError::NoMemory)?;
        }
        Ok(self)
    }

    pub fn grow(&self, size: usize) -> Result<Self, MemoryError> {
        let duplicate = self.file.duplicate().map_err(|_| MemoryError::NoMemory)?;
        let file = vfs::handle(duplicate).map_err(|_| MemoryError::NoMemory)?;
        Mapping::map(file, size, &self.allowance)
    }

    pub const fn size(&self) -> usize {
        self.size
    }

    pub fn bytes(&self, offset: usize, length: usize) -> Option<&[u8]> {
        let end = offset.checked_add(length)?;
        if end > self.size {
            return None;
        }
        let all = unsafe { core::slice::from_raw_parts(self.va as *const u8, self.size) };
        all.get(offset..end)
    }
}

impl Drop for Mapping {
    fn drop(&mut self) {
        for &frame in &self.frames {
            let _ = hxrt::sys::invoke::frame_unmap(frame);
            let _ = space::destroy(frame);
        }
        space::release(self.va, self.bytes);
        self.allowance.give_back(self.bytes);
        let _ = self.file.close();
        let _ = space::destroy(self.file.endpoint().0);
    }
}
