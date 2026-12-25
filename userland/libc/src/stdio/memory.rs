use alloc::vec::Vec;
use core::ffi::{c_char, c_int, c_void};

use crate::errno::{EILSEQ, EINVAL, ENOMEM, Errno};
use crate::malloc::realloc;
use crate::unistd::{SEEK_CURRENT, SEEK_FINISH, SEEK_START};
use crate::wide::{Decoded, MbState, WChar, decode};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Unit {
    Byte,
    Wide,
}

pub struct MemorySink {
    unit: Unit,
    state: MbState,
    buffer: usize,
    size: usize,
    data: usize,
    length: usize,
    capacity: usize,
    position: usize,
}

impl MemorySink {
    pub fn new(buffer: *mut *mut c_char, size: *mut usize) -> Result<Self, Errno> {
        Self::with_unit(buffer, size, Unit::Byte)
    }

    pub fn wide(buffer: *mut *mut WChar, size: *mut usize) -> Result<Self, Errno> {
        Self::with_unit(buffer.cast(), size, Unit::Wide)
    }

    fn with_unit(buffer: *mut *mut c_char, size: *mut usize, unit: Unit) -> Result<Self, Errno> {
        let mut sink = Self {
            unit,
            state: MbState::default(),
            buffer: buffer as usize,
            size: size as usize,
            data: 0,
            length: 0,
            capacity: 0,
            position: 0,
        };
        sink.reserve(0)?;
        sink.terminate();
        sink.publish();
        Ok(sink)
    }

    fn reserve(&mut self, extra: usize) -> Result<(), Errno> {
        let needed = self
            .position
            .checked_add(extra)
            .and_then(|n| n.checked_add(size_of::<WChar>()))
            .ok_or(Errno(ENOMEM))?;
        if needed <= self.capacity {
            return Ok(());
        }
        let capacity = needed.max(self.capacity.saturating_mul(2)).max(64);
        let grown = unsafe { realloc(self.data as *mut c_void, capacity) };
        if grown.is_null() {
            return Err(Errno(ENOMEM));
        }
        self.data = grown as usize;
        self.capacity = capacity;
        Ok(())
    }

    fn publish(&mut self) {
        let data = self.data as *mut u8;
        unsafe {
            (self.buffer as *mut *mut c_char).write(data.cast());
            (self.size as *mut usize).write(self.length.min(self.position) / self.unit_bytes());
        }
    }

    const fn unit_bytes(&self) -> usize {
        match self.unit {
            Unit::Byte => 1,
            Unit::Wide => size_of::<WChar>(),
        }
    }

    fn terminate(&mut self) {
        let end = (self.data + self.length) as *mut u8;
        unsafe { core::ptr::write_bytes(end, 0, self.unit_bytes()) };
    }

    pub fn append(&mut self, bytes: &[u8]) -> Result<(), Errno> {
        if self.unit == Unit::Byte {
            return self.append_raw(bytes);
        }
        let mut units = Vec::with_capacity(bytes.len() * size_of::<WChar>());
        for &b in bytes {
            match decode(|i| (i == 0).then_some(b), &mut self.state) {
                Decoded::Char(c, _) => units.extend_from_slice(&c.to_ne_bytes()),
                Decoded::Incomplete => {}
                Decoded::Invalid => return Err(Errno(EILSEQ)),
            }
        }
        self.append_raw(&units)
    }

    fn append_raw(&mut self, bytes: &[u8]) -> Result<(), Errno> {
        self.reserve(bytes.len())?;
        let data = self.data as *mut u8;
        unsafe {
            if self.position > self.length {
                core::ptr::write_bytes(data.add(self.length), 0, self.position - self.length);
            }
            core::ptr::copy_nonoverlapping(bytes.as_ptr(), data.add(self.position), bytes.len());
        }
        self.position += bytes.len();
        if self.position >= self.length {
            self.length = self.position;
            self.terminate();
        }
        self.publish();
        Ok(())
    }

    pub fn seek(&mut self, offset: i64, whence: c_int) -> Result<usize, Errno> {
        let base = match whence {
            SEEK_START => 0,
            SEEK_CURRENT => self.position,
            SEEK_FINISH => self.length,
            _ => return Err(Errno(EINVAL)),
        };
        let unit = self.unit_bytes();
        self.position = i64::try_from(base / unit)
            .ok()
            .and_then(|base| base.checked_add(offset))
            .and_then(|at| usize::try_from(at).ok())
            .and_then(|at| at.checked_mul(unit))
            .ok_or(Errno(EINVAL))?;
        self.publish();
        Ok(self.position / unit)
    }
}
