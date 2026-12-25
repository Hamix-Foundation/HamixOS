use alloc::collections::BTreeMap;
use alloc::vec::Vec;

use hxrt::space as rt;
use hxrt::sys::abi::{CPtr, Error as KernelError, ObjectType, Rights};
use hxrt::sys::invoke::{cnode_copy, cnode_delete, cnode_revoke};

use crate::protection::Protection;

const CPTR_DEPTH: usize = usize::BITS as usize;

#[derive(Clone, Copy, Debug)]
pub struct Page {
    pub frame: CPtr,
    pub prot: Protection,
}

struct Chunk {
    cap: CPtr,
    objects: Vec<CPtr>,
}

pub struct Released {
    pub idle: Vec<CPtr>,
    pub lost: usize,
}

pub struct ClientSpace {
    vspace: CPtr,
    chunks: Vec<Chunk>,
    pages: BTreeMap<usize, Page>,
    free: Vec<CPtr>,
    tables: usize,
}

impl ClientSpace {
    pub fn new(vspace: CPtr) -> Self {
        Self {
            vspace,
            chunks: Vec::new(),
            pages: BTreeMap::new(),
            free: Vec::new(),
            tables: 0,
        }
    }

    pub fn vspace(&self) -> CPtr {
        self.vspace
    }

    pub fn charged(&self) -> usize {
        self.pages.len() + self.tables
    }

    pub fn is_alive(&self, probe: CPtr) -> bool {
        let cnode = rt::cnode();
        let copied = cnode_copy(cnode, probe, CPTR_DEPTH, cnode, self.vspace, CPTR_DEPTH, Rights::ALL);
        copied.is_ok() && cnode_delete(cnode, probe, CPTR_DEPTH).is_ok()
    }

    pub fn any_in(&self, first: usize, count: usize) -> bool {
        self.pages.range(first..first + count).next().is_some()
    }

    pub fn all_in(&self, first: usize, count: usize) -> bool {
        self.pages.range(first..first + count).count() == count
    }

    pub fn pages_in(&self, first: usize, count: usize) -> Vec<(usize, Page)> {
        self.pages.range(first..first + count).map(|(&p, &v)| (p, v)).collect()
    }

    pub fn insert(&mut self, page: usize, value: Page) {
        self.pages.insert(page, value);
    }

    pub fn remove(&mut self, page: usize) -> Option<Page> {
        self.pages.remove(&page)
    }

    pub fn retype(&mut self, ty: ObjectType) -> Result<Option<CPtr>, KernelError> {
        let slot = rt::alloc_slot()?;
        for chunk in self.chunks.iter_mut().rev() {
            match rt::retype(chunk.cap, ty, 0, slot) {
                Ok(()) => {
                    chunk.objects.push(slot);
                    return Ok(Some(slot));
                }
                Err(KernelError::NotEnoughMemory) => continue,
                Err(e) => {
                    rt::free_slot(slot);
                    return Err(e);
                }
            }
        }
        rt::free_slot(slot);
        Ok(None)
    }

    pub fn add_chunk(&mut self, cap: CPtr) {
        self.chunks.push(Chunk {
            cap,
            objects: Vec::new(),
        });
    }

    pub fn take_free(&mut self) -> Option<CPtr> {
        self.free.pop()
    }

    pub fn recycle(&mut self, frame: CPtr) {
        self.free.push(frame);
    }

    pub fn table_added(&mut self) {
        self.tables += 1;
    }

    pub fn forget(&mut self, object: CPtr) {
        if rt::destroy(object).is_err() {
            return;
        }
        for chunk in &mut self.chunks {
            chunk.objects.retain(|&o| o != object);
        }
    }

    pub fn release(self) -> Released {
        let cnode = rt::cnode();
        let mut released = Released {
            idle: Vec::new(),
            lost: 0,
        };
        for chunk in self.chunks {
            if cnode_revoke(cnode, chunk.cap, CPTR_DEPTH).is_ok() {
                chunk.objects.into_iter().for_each(rt::free_slot);
                released.idle.push(chunk.cap);
            } else {
                released.lost += 1;
            }
        }
        let _ = rt::destroy(self.vspace);
        released
    }
}
