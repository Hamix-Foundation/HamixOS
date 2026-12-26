use alloc::vec::Vec;
use core::ptr::{read_volatile, write_volatile};

use hxrt::space::{self, PAGE_SIZE};
use hxrt::sys::abi::object::vm;
use hxrt::sys::abi::{CPtr, Error, ObjectType, Rights};
use hxrt::sys::invoke::frame_unmap;

use crate::confine::Exposure;

const ATTRIBUTES: usize = if cfg!(feature = "noncoherent") {
    vm::ATTR_WRITE_COMBINE
} else {
    0
};

#[cfg(target_arch = "aarch64")]
pub fn barrier() {
    unsafe { core::arch::asm!("dmb osh", options(nostack, preserves_flags)) }
}

#[cfg(not(target_arch = "aarch64"))]
pub fn barrier() {
    core::sync::atomic::fence(core::sync::atomic::Ordering::SeqCst);
}

pub struct Page {
    va: usize,
    exposure: Option<Exposure>,
    frame: CPtr,
}

impl Page {
    pub fn new() -> Result<Self, Error> {
        let va = space::reserve(PAGE_SIZE)?;
        let frame = space::create(ObjectType::SmallFrame, 0).inspect_err(|_| space::release(va, PAGE_SIZE))?;
        let mut page = Self {
            va,
            exposure: None,
            frame,
        };
        space::map_frame_with(frame, va, Rights::RW, ATTRIBUTES)?;
        page.exposure = Some(Exposure::of(frame)?);
        page.zero(0, PAGE_SIZE);
        Ok(page)
    }

    pub fn phys(&self) -> u64 {
        self.exposure.as_ref().map_or(0, |e| e.address)
    }

    fn at<T>(&self, offset: usize) -> Option<*mut T> {
        (offset + size_of::<T>() <= PAGE_SIZE && offset.is_multiple_of(align_of::<T>()))
            .then_some((self.va + offset) as *mut T)
    }

    pub fn read<T: Copy + Default>(&self, offset: usize) -> T {
        self.at(offset).map_or_else(T::default, |p| unsafe { read_volatile(p) })
    }

    pub fn write<T: Copy>(&self, offset: usize, value: T) {
        if let Some(p) = self.at(offset) {
            unsafe { write_volatile(p, value) }
        }
    }

    pub fn zero(&self, offset: usize, bytes: usize) {
        for at in (offset..(offset + bytes).min(PAGE_SIZE)).step_by(8) {
            self.write(at, 0u64);
        }
    }

    pub fn bytes_mut(&mut self, offset: usize, length: usize) -> &mut [u8] {
        let length = length.min(PAGE_SIZE.saturating_sub(offset));
        unsafe { core::slice::from_raw_parts_mut((self.va + offset.min(PAGE_SIZE)) as *mut u8, length) }
    }

    pub fn bytes(&self, offset: usize, length: usize) -> &[u8] {
        let length = length.min(PAGE_SIZE.saturating_sub(offset));
        unsafe { core::slice::from_raw_parts((self.va + offset.min(PAGE_SIZE)) as *const u8, length) }
    }
}

impl Drop for Page {
    fn drop(&mut self) {
        self.exposure = None;
        let _ = frame_unmap(self.frame);
        let _ = space::destroy(self.frame);
        space::release(self.va, PAGE_SIZE);
    }
}

pub struct Block {
    va: usize,
    len: usize,
    phys: u64,
    frames: Vec<CPtr>,
    exposures: Vec<Exposure>,
    untyped: CPtr,
}

impl Block {
    pub fn new(bytes: usize) -> Result<Self, Error> {
        let len = bytes.max(PAGE_SIZE).next_power_of_two();
        let pages = len / PAGE_SIZE;
        let mut frames = Vec::new();
        frames.try_reserve_exact(pages).map_err(|_| Error::NotEnoughMemory)?;
        let mut exposures = Vec::new();
        exposures.try_reserve_exact(pages).map_err(|_| Error::NotEnoughMemory)?;
        let mut block = Self {
            va: space::reserve(len)?,
            len,
            phys: 0,
            frames,
            exposures,
            untyped: 0,
        };
        block.untyped = space::create(ObjectType::Untyped, len.trailing_zeros() as usize)?;
        for page in 0..pages {
            let frame = space::alloc_slot()?;
            space::retype(block.untyped, ObjectType::SmallFrame, 0, frame).inspect_err(|_| space::free_slot(frame))?;
            block.frames.push(frame);
            space::map_frame_with(frame, block.va + page * PAGE_SIZE, Rights::RW, ATTRIBUTES)?;
            block.exposures.push(Exposure::of(frame)?);
        }
        block.phys = block.contiguous_start()?;
        unsafe { core::ptr::write_bytes(block.va as *mut u8, 0, len) };
        Ok(block)
    }

    fn contiguous_start(&self) -> Result<u64, Error> {
        let mut start = 0;
        for (page, exposure) in self.exposures.iter().enumerate() {
            let address = exposure.address;
            match page {
                0 => start = address,
                _ if address == start + (page * PAGE_SIZE) as u64 => {}
                _ => return Err(Error::AlignmentError),
            }
        }
        Ok(start)
    }

    pub fn phys(&self) -> u64 {
        self.phys
    }

    fn at<T>(&self, offset: usize) -> Option<*mut T> {
        let end = offset.checked_add(size_of::<T>())?;
        (end <= self.len && offset.is_multiple_of(align_of::<T>())).then_some((self.va + offset) as *mut T)
    }

    pub fn read<T: Copy + Default>(&self, offset: usize) -> T {
        self.at(offset).map_or_else(T::default, |p| unsafe { read_volatile(p) })
    }

    pub fn write<T: Copy>(&self, offset: usize, value: T) {
        if let Some(p) = self.at(offset) {
            unsafe { write_volatile(p, value) }
        }
    }

    pub fn copy_out(&self, offset: usize, out: &mut [u8]) {
        if offset.checked_add(out.len()).is_some_and(|end| end <= self.len) {
            unsafe { core::ptr::copy_nonoverlapping((self.va + offset) as *const u8, out.as_mut_ptr(), out.len()) }
        }
    }

    pub fn bytes_mut(&mut self, offset: usize, length: usize) -> &mut [u8] {
        let offset = offset.min(self.len);
        let length = length.min(self.len - offset);
        unsafe { core::slice::from_raw_parts_mut((self.va + offset) as *mut u8, length) }
    }
}

impl Drop for Block {
    fn drop(&mut self) {
        self.exposures.clear();
        for &frame in &self.frames {
            let _ = frame_unmap(frame);
            let _ = space::destroy(frame);
        }
        if self.untyped != 0 {
            let _ = space::destroy(self.untyped);
        }
        space::release(self.va, self.len);
    }
}
