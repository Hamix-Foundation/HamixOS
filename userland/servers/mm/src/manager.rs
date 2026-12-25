use alloc::collections::BTreeMap;
use alloc::vec::Vec;

use hxproto::mm::{Error, MAX_PAGES_PER_CALL, MemoryUsage, Server};
use hxproto::{Caller, Cap, root};
use hxrt::println;
use hxrt::space::{self as rt, PAGE_SIZE};
use hxrt::sys::abi::object::PAGE_BITS;
use hxrt::sys::abi::{CPtr, Error as KernelError, ObjectType, Rights};
use hxrt::sys::invoke::{frame_map, frame_unmap, page_table_map};

use crate::config::Config;
use crate::protection::Protection;
use crate::space::{ClientSpace, Page};

const CHUNK_BITS: u8 = 20;
const MAX_PAGING_LEVELS: usize = 8;

struct Scratch {
    va: usize,
}

impl Scratch {
    fn zero(&self, frame: CPtr) -> Result<(), Error> {
        rt::map_frame(frame, self.va, Rights::RW).map_err(|_| Error::NoMemory)?;
        unsafe { core::ptr::write_bytes(self.va as *mut u8, 0, PAGE_SIZE) };
        frame_unmap(frame).map_err(|_| Error::NoMemory)
    }
}

pub struct Manager {
    root: root::Client,
    limit_pages: usize,
    user_top: usize,
    clients: BTreeMap<usize, ClientSpace>,
    idle: Vec<CPtr>,
    chunks: usize,
    departed: usize,
    expected: Option<usize>,
    scratch: Scratch,
    probe: CPtr,
}

impl Manager {
    pub fn new(root: root::Client, config: Config, user_top: usize) -> Result<Self, KernelError> {
        let va = rt::reserve(PAGE_SIZE)?;
        let probe = rt::alloc_slot()?;
        Ok(Self {
            root,
            limit_pages: config.limit_bytes / PAGE_SIZE,
            user_top,
            clients: BTreeMap::new(),
            idle: Vec::new(),
            chunks: 0,
            departed: 0,
            expected: config.clients,
            scratch: Scratch { va },
            probe,
        })
    }

    pub fn finished(&self) -> bool {
        self.expected.is_some_and(|n| self.departed >= n)
    }

    pub fn departed(&self) -> usize {
        self.departed
    }

    pub fn chunks(&self) -> usize {
        self.chunks
    }

    pub fn idle_chunks(&self) -> usize {
        self.idle.len()
    }

    fn client(&mut self, badge: usize) -> Result<&mut ClientSpace, Error> {
        self.clients.get_mut(&badge).ok_or(Error::NotAttached)
    }

    fn range(&self, va: usize, pages: usize) -> Result<usize, Error> {
        let fits = va.is_multiple_of(PAGE_SIZE)
            && (1..=MAX_PAGES_PER_CALL).contains(&pages)
            && va
                .checked_add(pages * PAGE_SIZE)
                .is_some_and(|end| end <= self.user_top);
        if fits {
            Ok(va >> PAGE_BITS)
        } else {
            Err(Error::BadRange)
        }
    }

    fn sweep(&mut self) {
        let probe = self.probe;
        let dead: Vec<usize> = self
            .clients
            .iter()
            .filter(|(_, c)| !c.is_alive(probe))
            .map(|(&b, _)| b)
            .collect();
        for badge in dead {
            if let Some(c) = self.clients.remove(&badge) {
                self.release(c);
            }
        }
    }

    fn release(&mut self, client: ClientSpace) {
        let released = client.release();
        if released.lost != 0 {
            println!("hxmm: {} chunks could not be revoked", released.lost);
        }
        self.idle.extend(released.idle);
        self.departed += 1;
    }

    fn chunk(&mut self) -> Result<CPtr, Error> {
        if let Some(c) = self.idle.pop() {
            return Ok(c);
        }
        if let Ok(Cap::Slot(c)) = self.root.memory(CHUNK_BITS) {
            self.chunks += 1;
            return Ok(c);
        }
        self.sweep();
        self.idle.pop().ok_or(Error::NoMemory)
    }

    fn object(&mut self, badge: usize, ty: ObjectType) -> Result<CPtr, Error> {
        if let Some(o) = self.client(badge)?.retype(ty).map_err(|_| Error::NoMemory)? {
            return Ok(o);
        }
        let chunk = self.chunk()?;
        let client = self.client(badge)?;
        client.add_chunk(chunk);
        client.retype(ty).ok().flatten().ok_or(Error::NoMemory)
    }

    fn frame(&mut self, badge: usize) -> Result<CPtr, Error> {
        let Some(frame) = self.client(badge)?.take_free() else {
            return self.object(badge, ObjectType::SmallFrame);
        };
        match self.scratch.zero(frame) {
            Ok(()) => Ok(frame),
            Err(e) => {
                self.client(badge)?.recycle(frame);
                Err(e)
            }
        }
    }

    fn add_table(&mut self, badge: usize, va: usize) -> Result<(), Error> {
        if self.client(badge)?.charged() >= self.limit_pages {
            return Err(Error::Quota);
        }
        let table = self.object(badge, ObjectType::PageTable)?;
        let client = self.client(badge)?;
        match page_table_map(table, client.vspace(), va) {
            Ok(()) => {
                client.table_added();
                Ok(())
            }
            Err(KernelError::DeleteFirst) => {
                client.forget(table);
                Ok(())
            }
            Err(_) => {
                client.forget(table);
                Err(Error::BadSpace)
            }
        }
    }

    fn install(&mut self, badge: usize, frame: CPtr, page: usize, prot: Protection) -> Result<(), Error> {
        let va = page << PAGE_BITS;
        for _ in 0..MAX_PAGING_LEVELS {
            let vspace = self.client(badge)?.vspace();
            match frame_map(frame, vspace, va, prot.rights(), prot.attrs()) {
                Ok(()) => return Ok(()),
                Err(KernelError::FailedLookup) => self.add_table(badge, va)?,
                Err(KernelError::DeleteFirst) => return Err(Error::Mapped),
                Err(KernelError::InvalidArgument | KernelError::RangeError | KernelError::AlignmentError) => {
                    return Err(Error::BadRange);
                }
                Err(_) => return Err(Error::BadSpace),
            }
        }
        Err(Error::BadSpace)
    }

    fn map_new(&mut self, badge: usize, page: usize, prot: Protection) -> Result<(), Error> {
        let frame = self.frame(badge)?;
        if let Err(e) = self.install(badge, frame, page, prot) {
            self.client(badge)?.recycle(frame);
            return Err(e);
        }
        self.client(badge)?.insert(page, Page { frame, prot });
        Ok(())
    }

    fn drop_pages(&mut self, badge: usize, first: usize, count: usize) -> Result<(), Error> {
        let client = self.client(badge)?;
        for page in first..first + count {
            if let Some(p) = client.remove(page) {
                if !p.prot.is_none() {
                    let _ = frame_unmap(p.frame);
                }
                client.recycle(p.frame);
            }
        }
        Ok(())
    }
}

impl Server for Manager {
    fn attach(&mut self, caller: &Caller, vspace: Cap) -> Result<(), Error> {
        let Cap::Slot(vspace) = vspace else {
            return Err(Error::BadSpace);
        };
        if self.clients.contains_key(&caller.badge) {
            let _ = rt::destroy(vspace);
            return Err(Error::Attached);
        }
        self.sweep();
        self.clients.insert(caller.badge, ClientSpace::new(vspace));
        Ok(())
    }

    fn map(&mut self, caller: &Caller, va: usize, pages: usize, prot: u8) -> Result<(), Error> {
        let prot = Protection::accessible(prot)?;
        let first = self.range(va, pages)?;
        let limit = self.limit_pages;
        let client = self.client(caller.badge)?;
        if client.any_in(first, pages) {
            return Err(Error::Mapped);
        }
        if client.charged() + pages > limit {
            return Err(Error::Quota);
        }
        for k in 0..pages {
            if let Err(e) = self.map_new(caller.badge, first + k, prot) {
                self.drop_pages(caller.badge, first, k)?;
                return Err(e);
            }
        }
        Ok(())
    }

    fn unmap(&mut self, caller: &Caller, va: usize, pages: usize) -> Result<(), Error> {
        let first = self.range(va, pages)?;
        if !self.client(caller.badge)?.all_in(first, pages) {
            return Err(Error::NotMapped);
        }
        self.drop_pages(caller.badge, first, pages)
    }

    fn protect(&mut self, caller: &Caller, va: usize, pages: usize, prot: u8) -> Result<(), Error> {
        let prot = Protection::new(prot)?;
        let first = self.range(va, pages)?;
        let client = self.client(caller.badge)?;
        if !client.all_in(first, pages) {
            return Err(Error::NotMapped);
        }
        for (page, old) in client.pages_in(first, pages) {
            if prot.is_none() {
                if !old.prot.is_none() {
                    let _ = frame_unmap(old.frame);
                }
            } else {
                self.install(caller.badge, old.frame, page, prot)?;
            }
            self.client(caller.badge)?.insert(page, Page { frame: old.frame, prot });
        }
        Ok(())
    }

    fn usage(&mut self, caller: &Caller) -> Result<MemoryUsage, Error> {
        let charged = self.client(caller.badge)?.charged();
        Ok(MemoryUsage {
            limit: (self.limit_pages * PAGE_SIZE) as u64,
            used: (charged * PAGE_SIZE) as u64,
        })
    }

    fn detach(&mut self, caller: &Caller) -> Result<(), Error> {
        let client = self.clients.remove(&caller.badge).ok_or(Error::NotAttached)?;
        self.release(client);
        self.sweep();
        Ok(())
    }
}
