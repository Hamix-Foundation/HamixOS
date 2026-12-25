use alloc::vec::Vec;

use hxrt::space;
use hxrt::sys::abi::{CPtr, ObjectType, Rights};
use hxrt::sys::invoke::{cnode_revoke, frame_unmap};

use crate::ring::PAGE_BYTES;
use crate::{Cap, ProtoError};

pub const BULK_PAGES: usize = 16;
pub const BULK_BYTES: usize = BULK_PAGES * PAGE_BYTES;

const CPTR_DEPTH: usize = usize::BITS as usize;

pub struct Bulk {
    va: usize,
    frames: Vec<CPtr>,
}

impl Bulk {
    fn reserve() -> Result<Self, ProtoError> {
        let mut frames = Vec::new();
        frames.try_reserve_exact(BULK_PAGES).map_err(|_| ProtoError::NoMemory)?;
        Ok(Self {
            va: space::reserve(BULK_BYTES).map_err(|_| ProtoError::NoMemory)?,
            frames,
        })
    }

    fn attach(&mut self, frame: CPtr, rights: Rights) -> Result<(), ProtoError> {
        let va = self.va + self.frames.len() * PAGE_BYTES;
        if self.frames.len() == BULK_PAGES || space::map_frame(frame, va, rights).is_err() {
            let _ = space::destroy(frame);
            return Err(ProtoError::NoMemory);
        }
        self.frames.push(frame);
        Ok(())
    }

    pub fn create() -> Result<Self, ProtoError> {
        let mut bulk = Self::reserve()?;
        while bulk.frames.len() < BULK_PAGES {
            let frame = space::create(ObjectType::SmallFrame, 0).map_err(|_| ProtoError::NoMemory)?;
            bulk.attach(frame, Rights::RW)?;
        }
        Ok(bulk)
    }

    pub fn receive<E>(page: impl FnMut(u8) -> Result<Option<CPtr>, E>) -> Result<Self, E>
    where
        E: From<ProtoError>,
    {
        Self::receive_with(Rights::READ, page)
    }

    pub fn receive_shared<E>(mut page: impl FnMut(u8) -> Result<Cap, E>) -> Result<Self, E>
    where
        E: From<ProtoError>,
    {
        Self::receive_with(Rights::RW, |index| {
            page(index).map(|cap| match cap {
                Cap::Slot(frame) => Some(frame),
                Cap::Badge(_) => None,
            })
        })
    }

    fn receive_with<E>(rights: Rights, mut page: impl FnMut(u8) -> Result<Option<CPtr>, E>) -> Result<Self, E>
    where
        E: From<ProtoError>,
    {
        let mut bulk = Self::reserve()?;
        for index in 0..BULK_PAGES as u8 {
            let frame = page(index)?.ok_or(ProtoError::Malformed)?;
            bulk.attach(frame, rights)?;
        }
        Ok(bulk)
    }

    pub fn page(&self, index: u8) -> Option<CPtr> {
        self.frames.get(usize::from(index)).copied()
    }

    pub fn bytes(&self) -> &[u8] {
        unsafe { core::slice::from_raw_parts(self.va as *const u8, self.frames.len() * PAGE_BYTES) }
    }

    pub fn copy_to(&self, out: &mut Vec<u8>, count: usize) -> Result<(), ProtoError> {
        let count = count.min(self.frames.len() * PAGE_BYTES);
        out.clear();
        out.try_reserve(count).map_err(|_| ProtoError::NoMemory)?;
        unsafe {
            core::ptr::copy_nonoverlapping(self.va as *const u8, out.as_mut_ptr(), count);
            out.set_len(count);
        }
        Ok(())
    }

    pub fn bytes_mut(&mut self) -> &mut [u8] {
        unsafe { core::slice::from_raw_parts_mut(self.va as *mut u8, self.frames.len() * PAGE_BYTES) }
    }

    pub fn withdraw(&self) {
        for &f in &self.frames {
            let _ = cnode_revoke(space::cnode(), f, CPTR_DEPTH);
        }
    }
}

impl Drop for Bulk {
    fn drop(&mut self) {
        self.withdraw();
        for f in self.frames.drain(..) {
            let _ = frame_unmap(f);
            let _ = space::destroy(f);
        }
        space::release(self.va, BULK_BYTES);
    }
}
