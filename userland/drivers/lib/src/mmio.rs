use alloc::vec::Vec;

use hxproto::Cap;
use hxproto::device::{self, Client};
use hxproto::platform::{Framebuffer, Rtc};
use hxrt::space::{self, PAGE_SIZE};
use hxrt::sys::abi::object::vm;
use hxrt::sys::abi::{CPtr, Error, Rights};
use hxrt::sys::invoke::frame_unmap;

use crate::pci::Function;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DeviceError {
    Refused(device::Error),
    Kernel(Error),
    NotFound,
    Unassigned,
    Malformed,
    Unresponsive,
    Unsupported,
}

impl From<device::Error> for DeviceError {
    fn from(e: device::Error) -> Self {
        Self::Refused(e)
    }
}

impl From<Error> for DeviceError {
    fn from(e: Error) -> Self {
        Self::Kernel(e)
    }
}

pub struct Mmio {
    base: usize,
    len: usize,
    reserved: usize,
    span: usize,
    frames: Vec<CPtr>,
}

impl Mmio {
    pub fn bar(devices: &Client, function: &Function, bar: u8, offset: u64, len: usize) -> Result<Self, DeviceError> {
        let in_page = function.bar(bar)? % PAGE_SIZE as u64;
        let at = in_page.checked_add(offset).ok_or(DeviceError::Malformed)?;
        Self::map(at, len, 0, |page| Ok(devices.page(function.index, bar, page)?))
    }

    pub fn screen(devices: &Client, info: &Framebuffer) -> Result<Self, DeviceError> {
        let len = usize::try_from(info.size).map_err(|_| DeviceError::Malformed)?;
        Self::map(info.base % PAGE_SIZE as u64, len, vm::ATTR_WRITE_COMBINE, |page| {
            Ok(devices.screen_page(page)?)
        })
    }

    pub fn rtc(devices: &Client, rtc: &Rtc, len: usize) -> Result<Self, DeviceError> {
        let in_page = rtc.base % PAGE_SIZE as u64;
        if len > PAGE_SIZE - in_page as usize {
            return Err(DeviceError::Malformed);
        }
        Self::map(in_page, len, 0, |_| Ok(devices.rtc_page()?))
    }

    pub fn map(
        at: u64,
        len: usize,
        attrs: usize,
        mut frame_of: impl FnMut(u32) -> Result<Cap, DeviceError>,
    ) -> Result<Self, DeviceError> {
        let offset = (at % PAGE_SIZE as u64) as usize;
        let first = u32::try_from(at / PAGE_SIZE as u64).map_err(|_| DeviceError::Malformed)?;
        let span = offset
            .checked_add(len.max(1))
            .and_then(|end| end.checked_next_multiple_of(PAGE_SIZE))
            .ok_or(DeviceError::Malformed)?;
        let pages = u32::try_from(span / PAGE_SIZE).map_err(|_| DeviceError::Malformed)?;
        let end = first.checked_add(pages).ok_or(DeviceError::Malformed)?;
        let reserved = space::reserve(span)?;
        let mut mmio = Self {
            base: reserved + offset,
            len,
            reserved,
            span,
            frames: Vec::new(),
        };
        mmio.frames
            .try_reserve_exact(span / PAGE_SIZE)
            .map_err(|_| Error::NotEnoughMemory)?;
        for (i, page) in (first..end).enumerate() {
            let Cap::Slot(frame) = frame_of(page)? else {
                return Err(DeviceError::Malformed);
            };
            mmio.frames.push(frame);
            space::map_frame_with(frame, reserved + i * PAGE_SIZE, Rights::RW, attrs)?;
        }
        Ok(mmio)
    }

    pub fn start(&self) -> usize {
        self.base
    }

    pub fn len(&self) -> usize {
        self.len
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    fn at<T>(&self, offset: usize) -> Option<*mut T> {
        let size = core::mem::size_of::<T>();
        let fits = offset.checked_add(size).is_some_and(|end| end <= self.len);
        (fits && offset.is_multiple_of(size)).then(|| (self.base + offset) as *mut T)
    }

    pub fn read<T: Copy + Default>(&self, offset: usize) -> T {
        self.at::<T>(offset)
            .map_or_else(T::default, |p| unsafe { core::ptr::read_volatile(p) })
    }

    pub fn write<T: Copy>(&self, offset: usize, value: T) {
        if let Some(p) = self.at::<T>(offset) {
            unsafe { core::ptr::write_volatile(p, value) }
        }
    }

    pub fn copy_in(&self, offset: usize, values: &[u32]) {
        let Some(bytes) = values.len().checked_mul(4) else {
            return;
        };
        if offset.checked_add(bytes).is_none_or(|end| end > self.len) || self.at::<u32>(offset).is_none() {
            return;
        }
        let start = (self.base + offset) as *mut u32;
        unsafe { core::ptr::copy_nonoverlapping(values.as_ptr(), start, values.len()) }
    }

    pub fn copy_out(&self, offset: usize, values: &mut [u32]) {
        let Some(bytes) = values.len().checked_mul(4) else {
            return;
        };
        if offset.checked_add(bytes).is_none_or(|end| end > self.len) || self.at::<u32>(offset).is_none() {
            return;
        }
        let start = (self.base + offset) as *const u32;
        unsafe { core::ptr::copy_nonoverlapping(start, values.as_mut_ptr(), values.len()) }
    }

    pub fn write_all(&self, offset: usize, values: &[u32]) {
        let Some(bytes) = values.len().checked_mul(4) else {
            return;
        };
        if offset.checked_add(bytes).is_none_or(|end| end > self.len) || self.at::<u32>(offset).is_none() {
            return;
        }
        let start = (self.base + offset) as *mut u32;
        for (i, &v) in values.iter().enumerate() {
            unsafe { core::ptr::write_volatile(start.add(i), v) }
        }
    }
}

impl Drop for Mmio {
    fn drop(&mut self) {
        for &frame in &self.frames {
            let _ = frame_unmap(frame);
            let _ = space::destroy(frame);
        }
        space::release(self.reserved, self.span);
    }
}
