use alloc::vec::Vec;
use core::ops::{Deref, DerefMut};

use hxproto::gpu::{self, Mode};
use hxrt::space::{self, PAGE_SIZE};
use hxrt::sys::abi::{CPtr, Rights};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CanvasError {
    NoOutput,
    Gpu(gpu::Error),
    TooSmall,
    NoMemory,
}

impl From<gpu::Error> for CanvasError {
    fn from(e: gpu::Error) -> Self {
        Self::Gpu(e)
    }
}

pub struct Canvas {
    gpu: gpu::Client,
    output: u8,
    pub mode: Mode,
    va: usize,
    bytes: usize,
    frames: Vec<CPtr>,
}

impl Canvas {
    pub fn open(gpu: gpu::Client) -> Result<Self, CanvasError> {
        Self::open_output(gpu, 0)
    }

    pub fn open_output(gpu: gpu::Client, output: u8) -> Result<Self, CanvasError> {
        if gpu.outputs()? <= output {
            return Err(CanvasError::NoOutput);
        }
        let mode = gpu.mode(output)?;
        let pages = gpu.attach(output)? as usize;
        let bytes = pages * PAGE_SIZE;
        let needed = (mode.width as usize)
            .checked_mul(mode.height as usize)
            .and_then(|p| p.checked_mul(size_of::<u32>()));
        if needed.is_none_or(|n| n > bytes || n == 0) {
            return Err(CanvasError::TooSmall);
        }
        let va = space::reserve(bytes).map_err(|_| CanvasError::NoMemory)?;
        let mut canvas = Self {
            gpu,
            output,
            mode,
            va,
            bytes,
            frames: Vec::new(),
        };
        for index in 0..pages {
            let hxproto::Cap::Slot(frame) = canvas.gpu.page(canvas.output, index as u32)? else {
                return Err(CanvasError::Gpu(gpu::Error::OutOfRange));
            };
            canvas.frames.push(frame);
            space::map_frame(frame, va + index * PAGE_SIZE, Rights::RW).map_err(|_| CanvasError::NoMemory)?;
        }
        Ok(canvas)
    }

    fn pixels(&self) -> usize {
        self.mode.width as usize * self.mode.height as usize
    }

    pub fn present(&self) -> Result<(), CanvasError> {
        Ok(self.gpu.present(self.output)?)
    }

    pub fn brightness(&self) -> Result<u8, CanvasError> {
        Ok(self.gpu.brightness(self.output)?)
    }

    pub fn set_brightness(&self, percent: u8) -> Result<(), CanvasError> {
        Ok(self.gpu.set_brightness(self.output, percent)?)
    }

    pub fn rest(&self, is_resting: bool) -> Result<(), CanvasError> {
        Ok(self.gpu.rest(self.output, is_resting)?)
    }

    pub fn flush(&self, first_row: usize, end_row: usize) {
        let _ = self.flush_checked(first_row, end_row);
    }

    pub fn flush_rect(&self, x: u32, y: u32, width: u32, height: u32) -> Result<(), CanvasError> {
        match width == 0 || height == 0 {
            true => Ok(()),
            false => Ok(self.gpu.flush(self.output, x, y, width, height)?),
        }
    }

    pub fn flush_checked(&self, first_row: usize, end_row: usize) -> Result<(), CanvasError> {
        let rows = end_row.saturating_sub(first_row) as u32;
        match rows {
            0 => Ok(()),
            _ => Ok(self
                .gpu
                .flush(self.output, 0, first_row as u32, self.mode.width, rows)?),
        }
    }
}

impl Deref for Canvas {
    type Target = [u32];

    fn deref(&self) -> &[u32] {
        unsafe { core::slice::from_raw_parts(self.va as *const u32, self.pixels()) }
    }
}

impl DerefMut for Canvas {
    fn deref_mut(&mut self) -> &mut [u32] {
        unsafe { core::slice::from_raw_parts_mut(self.va as *mut u32, self.pixels()) }
    }
}

impl Drop for Canvas {
    fn drop(&mut self) {
        for &frame in &self.frames {
            let _ = hxrt::sys::invoke::frame_unmap(frame);
            let _ = space::destroy(frame);
        }
        space::release(self.va, self.bytes);
        let _ = self.gpu.detach(self.output);
    }
}
