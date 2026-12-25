use alloc::boxed::Box;
use alloc::vec::Vec;

use hxrt::space::{self, PAGE_SIZE};
use hxrt::sys::abi::object::PAGE_BITS;
use hxrt::sys::abi::{BootInfo, CPtr, Error, ObjectType, Rights};
use hxrt::sys::invoke::{cnode_copy, cnode_delete, cnode_revoke, frame_unmap};

const CPTR_DEPTH: usize = usize::BITS as usize;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DeviceError {
    NotDevice,
    Kernel(Error),
}

impl From<Error> for DeviceError {
    fn from(e: Error) -> Self {
        Self::Kernel(e)
    }
}

struct Node {
    base: usize,
    bits: usize,
    cap: CPtr,
    halves: Option<Box<[Node; 2]>>,
    frame: Option<CPtr>,
}

fn retyped(untyped: CPtr, kind: ObjectType, bits: usize) -> Result<CPtr, Error> {
    let slot = space::alloc_slot()?;
    space::retype(untyped, kind, bits, slot)
        .map(|()| slot)
        .inspect_err(|_| space::free_slot(slot))
}

impl Node {
    fn contains(&self, pa: usize) -> bool {
        pa >= self.base && pa - self.base < 1 << self.bits
    }

    fn halve(&self) -> Result<[Node; 2], Error> {
        let bits = self.bits - 1;
        let low = retyped(self.cap, ObjectType::Untyped, bits)?;
        let high = match retyped(self.cap, ObjectType::Untyped, bits) {
            Ok(high) => high,
            Err(e) => {
                if cnode_revoke(space::cnode(), self.cap, CPTR_DEPTH).is_ok() {
                    space::free_slot(low);
                }
                return Err(e);
            }
        };
        let half = |base, cap| Node {
            base,
            bits,
            cap,
            halves: None,
            frame: None,
        };
        Ok([half(self.base, low), half(self.base + (1 << bits), high)])
    }

    fn split(&mut self) -> Result<&mut [Node; 2], Error> {
        let halves = match self.halves.take() {
            Some(h) => h,
            None => Box::new(self.halve()?),
        };
        Ok(self.halves.insert(halves))
    }

    fn issued(&self, pa: usize) -> Option<CPtr> {
        if self.bits == PAGE_BITS {
            return self.frame;
        }
        let upper = usize::from(pa - self.base >= 1 << (self.bits - 1));
        self.halves.as_ref()?[upper].issued(pa)
    }

    fn page(&mut self, pa: usize) -> Result<CPtr, Error> {
        if self.bits == PAGE_BITS {
            if self.frame.is_none() {
                self.frame = Some(retyped(self.cap, ObjectType::SmallFrame, 0)?);
            }
            return self.frame.ok_or(Error::InvalidCapability);
        }
        let upper = usize::from(pa - self.base >= 1 << (self.bits - 1));
        self.split()?[upper].page(pa)
    }
}

pub struct DeviceMemory {
    regions: Vec<Node>,
    window: usize,
}

impl DeviceMemory {
    pub fn new(bi: &BootInfo) -> Result<Self, Error> {
        let listed = bi.untyped.len().min(bi.untyped_list.len());
        let regions = bi.untyped_list[..listed]
            .iter()
            .enumerate()
            .filter(|(_, u)| u.is_device != 0 && usize::from(u.size_bits) >= PAGE_BITS)
            .map(|(i, u)| Node {
                base: u.paddr,
                bits: usize::from(u.size_bits),
                cap: bi.untyped.start + i,
                halves: None,
                frame: None,
            })
            .collect();
        Ok(Self {
            regions,
            window: space::reserve(PAGE_SIZE)?,
        })
    }

    pub fn issued(&self, pa: usize) -> Option<CPtr> {
        let page = pa & !(PAGE_SIZE - 1);
        self.regions.iter().find(|r| r.contains(page))?.issued(page)
    }

    pub fn page(&mut self, pa: usize) -> Result<CPtr, DeviceError> {
        let page = pa & !(PAGE_SIZE - 1);
        let region = self
            .regions
            .iter_mut()
            .find(|r| r.contains(page))
            .ok_or(DeviceError::NotDevice)?;
        Ok(region.page(page)?)
    }

    pub fn copy(&mut self, pa: usize) -> Result<CPtr, DeviceError> {
        let frame = self.page(pa)?;
        let slot = space::alloc_slot()?;
        let cnode = space::cnode();
        match cnode_copy(cnode, slot, CPTR_DEPTH, cnode, frame, CPTR_DEPTH, Rights::RW) {
            Ok(()) => Ok(slot),
            Err(e) => {
                space::free_slot(slot);
                Err(e.into())
            }
        }
    }

    pub fn discard(&self, copy: CPtr) {
        if cnode_delete(space::cnode(), copy, CPTR_DEPTH).is_ok() {
            space::free_slot(copy);
        }
    }

    pub fn read(&mut self, pa: usize, out: &mut [u8]) -> Result<(), DeviceError> {
        let mut done = 0;
        while done < out.len() {
            let at = pa.checked_add(done).ok_or(DeviceError::NotDevice)?;
            let offset = at % PAGE_SIZE;
            let n = (PAGE_SIZE - offset).min(out.len() - done);
            let copy = self.copy(at)?;
            let mapped = space::map_frame(copy, self.window, Rights::READ);
            if mapped.is_ok() {
                for (i, byte) in out[done..done + n].iter_mut().enumerate() {
                    *byte = unsafe { core::ptr::read_volatile((self.window + offset + i) as *const u8) };
                }
                let _ = frame_unmap(copy);
            }
            self.discard(copy);
            mapped?;
            done += n;
        }
        Ok(())
    }
}
