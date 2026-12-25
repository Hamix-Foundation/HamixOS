use alloc::vec::Vec;
use core::sync::atomic::AtomicUsize;

use hxrt::space;
use hxrt::sys::abi::{CPtr, ObjectType, Rights};
use hxrt::sys::invoke::frame_unmap;

use crate::ProtoError;
use crate::ring::{Geometry, PAGE_BYTES, Ring};

pub const RINGS_PER_WINDOW: usize = 2;
pub const REQUESTS: usize = 0;
pub const COMPLETIONS: usize = 1;

pub struct Window {
    va: usize,
    geometry: Geometry,
    frames: Vec<CPtr>,
}

impl Window {
    pub fn bytes(geometry: Geometry) -> usize {
        RINGS_PER_WINDOW * geometry.ring_bytes()
    }

    pub fn pages(geometry: Geometry) -> usize {
        RINGS_PER_WINDOW * geometry.pages_per_ring()
    }

    pub fn reserve(geometry: Geometry) -> Result<Self, ProtoError> {
        let va = space::reserve(Self::bytes(geometry)).map_err(|_| ProtoError::NoMemory)?;
        Ok(Self {
            va,
            geometry,
            frames: Vec::with_capacity(Self::pages(geometry)),
        })
    }

    pub fn create(geometry: Geometry) -> Result<Self, ProtoError> {
        let mut w = Self::reserve(geometry)?;
        while !w.is_complete() {
            let frame = space::create(ObjectType::SmallFrame, 0).map_err(|_| ProtoError::NoMemory)?;
            w.attach(frame)?;
        }
        Ok(w)
    }

    pub fn attach(&mut self, frame: CPtr) -> Result<(), ProtoError> {
        let va = self.va + self.frames.len() * PAGE_BYTES;
        if self.is_complete() || space::map_frame(frame, va, Rights::RW).is_err() {
            let _ = space::destroy(frame);
            return Err(ProtoError::NoMemory);
        }
        self.frames.push(frame);
        Ok(())
    }

    pub fn is_complete(&self) -> bool {
        self.frames.len() == Self::pages(self.geometry)
    }

    pub fn with_geometry(mut self, geometry: Geometry) -> Self {
        if geometry.pages_log2() == self.geometry.pages_log2() {
            self.geometry = geometry;
        }
        self
    }

    pub fn geometry(&self) -> Geometry {
        self.geometry
    }

    pub fn frames(&self) -> &[CPtr] {
        &self.frames
    }

    pub fn ring(&self, index: usize) -> Option<Ring> {
        if !self.is_complete() || index >= RINGS_PER_WINDOW {
            return None;
        }
        let start = self.va + index * self.geometry.ring_bytes();
        Ring::new(
            unsafe { mapped_words(start, self.geometry.ring_words()) },
            self.geometry,
        )
    }

    pub fn clear(&mut self) {
        for f in self.frames.drain(..) {
            let _ = frame_unmap(f);
            let _ = space::destroy(f);
        }
        if self.va != 0 {
            space::release(self.va, Self::bytes(self.geometry));
            self.va = 0;
        }
    }
}

impl Drop for Window {
    fn drop(&mut self) {
        self.clear();
    }
}

unsafe fn mapped_words(va: usize, words: usize) -> &'static [AtomicUsize] {
    unsafe { core::slice::from_raw_parts(va as *const AtomicUsize, words) }
}
