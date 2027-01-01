use alloc::collections::BTreeMap;
use alloc::vec::Vec;

use hxheap::Spans;
use microhx_sys::abi::object::vm;
use microhx_sys::abi::{CPtr, Error as KernelError, ObjectType, Rights};
use microhx_sys::invoke::frame_unmap;

use crate::space::{self, PAGE_SIZE};
use crate::sync::Mutex;

pub const READ: u8 = 1;
pub const WRITE: u8 = 2;
pub const EXECUTE: u8 = 4;
const ALL: u8 = READ | WRITE | EXECUTE;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    Invalid,
    WritableCode,
    NoMemory,
    NotMapped,
    Denied,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Protection(u8);

impl Protection {
    pub const NONE: Self = Self(0);

    pub fn new(bits: u8) -> Result<Self, Error> {
        if bits & !ALL != 0 {
            return Err(Error::Invalid);
        }
        if bits & WRITE != 0 && bits & EXECUTE != 0 {
            return Err(Error::WritableCode);
        }
        Ok(Self(bits))
    }

    fn accessible(self) -> bool {
        self.0 != 0
    }

    pub fn from_mask(bits: u8) -> Self {
        Self(bits & ALL)
    }

    pub fn fits(self, max: Self) -> bool {
        self.within(max)
    }

    fn within(self, max: Self) -> bool {
        self.0 & !max.0 == 0
    }

    fn rights(self) -> Rights {
        match self.0 & WRITE {
            0 => Rights::READ,
            _ => Rights::RW,
        }
    }

    fn attrs(self) -> usize {
        match self.0 & EXECUTE {
            0 => 0,
            _ => vm::ATTR_EXECUTE,
        }
    }
}

#[derive(Clone, Copy)]
struct Lent {
    anchor: CPtr,
    index: u64,
    max: Protection,
}

#[derive(Clone, Copy)]
struct Page {
    frame: Option<CPtr>,
    prot: Protection,
    lent: Option<Lent>,
}

const BLANK: Page = Page {
    frame: None,
    prot: Protection::NONE,
    lent: None,
};

pub struct Shared {
    pub frames: Vec<CPtr>,
    pub max: Protection,
    pub anchor: CPtr,
    pub first: u64,
}

struct Region {
    count: usize,
    live: usize,
}

impl Page {
    fn is_blank(self) -> bool {
        self.frame.is_none() && self.lent.is_none() && !self.prot.accessible()
    }
}

struct Pages {
    table: BTreeMap<usize, Page>,
    owned: Spans,
    regions: BTreeMap<usize, Region>,
    anchors: BTreeMap<CPtr, usize>,
    released: Vec<CPtr>,
    idle: Vec<CPtr>,
}

static PAGES: Mutex<Pages> = Mutex::unattached(Pages {
    table: BTreeMap::new(),
    owned: Spans::new(),
    regions: BTreeMap::new(),
    anchors: BTreeMap::new(),
    released: Vec::new(),
    idle: Vec::new(),
});

pub(crate) fn init() -> Result<(), KernelError> {
    PAGES.attach(space::create(ObjectType::Notification, 0)?);
    Ok(())
}

fn span(va: usize, bytes: usize) -> Result<(usize, usize), Error> {
    if !va.is_multiple_of(PAGE_SIZE) || bytes == 0 {
        return Err(Error::Invalid);
    }
    let count = bytes.checked_next_multiple_of(PAGE_SIZE).ok_or(Error::NoMemory)? / PAGE_SIZE;
    let first = va / PAGE_SIZE;
    first.checked_add(count).ok_or(Error::NoMemory)?;
    Ok((first, count))
}

fn kernel(e: KernelError) -> Error {
    match e {
        KernelError::InvalidArgument | KernelError::AlignmentError | KernelError::RangeError => Error::Invalid,
        _ => Error::NoMemory,
    }
}

impl Pages {
    fn fresh_frame(&mut self, va: usize) -> Result<CPtr, Error> {
        let Some(frame) = self.idle.pop() else {
            return space::map_new_page(va).map_err(kernel);
        };
        if let Err(e) = space::map_frame(frame, va, Rights::RW) {
            self.idle.push(frame);
            return Err(kernel(e));
        }
        unsafe { core::ptr::write_bytes(va as *mut u8, 0, PAGE_SIZE) };
        Ok(frame)
    }

    fn show(&mut self, page: usize, old: Page, prot: Protection) -> Result<Page, Error> {
        let va = page * PAGE_SIZE;
        if !prot.accessible() {
            if let Some(frame) = old.frame
                && old.prot.accessible()
            {
                frame_unmap(frame).map_err(kernel)?;
            }
            return Ok(Page { prot, ..old });
        }
        if let Some(lent) = old.lent
            && !prot.within(lent.max)
        {
            return Err(Error::Denied);
        }
        let frame = match old.frame {
            Some(frame) => frame,
            None => self.fresh_frame(va)?,
        };
        if let Err(e) = space::map_frame_with(frame, va, prot.rights(), prot.attrs()) {
            if old.frame.is_none() {
                let _ = frame_unmap(frame);
                self.idle.push(frame);
            }
            return Err(kernel(e));
        }
        Ok(Page {
            frame: Some(frame),
            prot,
            lent: old.lent,
        })
    }

    fn unuse(&mut self, anchor: CPtr, pages: usize) {
        let Some(users) = self.anchors.get_mut(&anchor) else {
            self.released.push(anchor);
            return;
        };
        *users -= pages;
        if *users == 0 {
            self.anchors.remove(&anchor);
            self.released.push(anchor);
        }
    }

    fn forget(&mut self, old: Page) {
        if let Some(frame) = old.frame {
            if old.prot.accessible() {
                let _ = frame_unmap(frame);
            }
            match old.lent {
                Some(_) => {
                    let _ = space::destroy(frame);
                }
                None => self.idle.push(frame),
            }
        }
        if let Some(lent) = old.lent {
            self.unuse(lent.anchor, 1);
        }
    }

    fn region_of(&mut self, page: usize) -> Option<(usize, &mut Region)> {
        self.regions
            .range_mut(..=page)
            .next_back()
            .filter(|(start, r)| page < *start + r.count)
            .map(|(&start, r)| (start, r))
    }

    fn entry(&self, page: usize) -> Page {
        self.table.get(&page).copied().unwrap_or(BLANK)
    }

    fn keep(&mut self, page: usize, state: Page) {
        match state.is_blank() {
            true => self.table.remove(&page),
            false => self.table.insert(page, state),
        };
    }

    fn entries(&self, first: usize, end: usize) -> Vec<usize> {
        self.table.range(first..end).map(|(&page, _)| page).collect()
    }

    fn clear(&mut self, first: usize, count: usize) {
        for page in self.entries(first, first + count) {
            if let Some(old) = self.table.remove(&page) {
                self.forget(old);
            }
        }
    }

    fn drop_span(&mut self, first: usize, end: usize, freed: &mut Vec<(usize, usize)>) {
        self.clear(first, end - first);
        let mut at = first;
        while at < end {
            let Some((start, region)) = self.region_of(at) else {
                return;
            };
            let next = end.min(start + region.count);
            region.live -= next - at;
            if region.live == 0 {
                let count = region.count;
                self.regions.remove(&start);
                freed.push((start, count));
            }
            at = next;
        }
    }

    fn owns(&self, first: usize, count: usize) -> bool {
        self.owned.covers(first, first + count)
    }

    fn fill(&mut self, first: usize, count: usize, prot: Protection) -> Result<(), Error> {
        if prot.accessible() {
            for page in first..first + count {
                match self.show(page, BLANK, prot) {
                    Ok(state) => self.keep(page, state),
                    Err(e) => {
                        self.clear(first, page - first);
                        return Err(e);
                    }
                }
            }
        }
        self.owned.add(first, first + count);
        Ok(())
    }

    fn discard(&mut self, shared: &Shared, from: usize) {
        for &frame in &shared.frames[from..] {
            let _ = space::destroy(frame);
        }
        self.unuse(shared.anchor, shared.frames.len() - from);
    }

    fn fill_lent(&mut self, first: usize, shared: &Shared, prot: Protection) -> Result<(), Error> {
        *self.anchors.entry(shared.anchor).or_insert(0) += shared.frames.len();
        for (k, &frame) in shared.frames.iter().enumerate() {
            let parked = Page {
                frame: Some(frame),
                prot: Protection::NONE,
                lent: Some(Lent {
                    anchor: shared.anchor,
                    index: shared.first + k as u64,
                    max: shared.max,
                }),
            };
            match self.show(first + k, parked, prot) {
                Ok(p) => {
                    self.table.insert(first + k, p);
                }
                Err(e) => {
                    self.clear(first, k);
                    self.discard(shared, k);
                    return Err(e);
                }
            }
        }
        self.owned.add(first, first + shared.frames.len());
        Ok(())
    }
}

fn release(ranges: &[(usize, usize)]) {
    for &(start, count) in ranges {
        space::release(start * PAGE_SIZE, count * PAGE_SIZE);
    }
}

pub fn map(bytes: usize, prot: Protection) -> Result<usize, Error> {
    if bytes == 0 {
        return Err(Error::Invalid);
    }
    let va = space::reserve(bytes).map_err(|_| Error::NoMemory)?;
    let (first, count) = span(va, bytes)?;
    let mut pages = PAGES.lock();
    if let Err(e) = pages.fill(first, count, prot) {
        drop(pages);
        space::release(va, bytes);
        return Err(e);
    }
    pages.regions.insert(first, Region { count, live: count });
    Ok(va)
}

pub fn map_fixed(va: usize, bytes: usize, prot: Protection) -> Result<(), Error> {
    let (first, count) = span(va, bytes)?;
    let mut pages = PAGES.lock();
    if !pages.owns(first, count) {
        return Err(Error::NotMapped);
    }
    pages.clear(first, count);
    pages.fill(first, count, prot)
}

pub fn map_shared(shared: &Shared, prot: Protection) -> Result<usize, Error> {
    let bytes = shared.frames.len() * PAGE_SIZE;
    let reserved = match bytes {
        0 => Err(Error::Invalid),
        _ => space::reserve(bytes).map_err(|_| Error::NoMemory),
    };
    let mut pages = PAGES.lock();
    let va = match reserved {
        Ok(va) => va,
        Err(e) => {
            pages.discard(shared, 0);
            return Err(e);
        }
    };
    let first = va / PAGE_SIZE;
    if let Err(e) = pages.fill_lent(first, shared, prot) {
        drop(pages);
        space::release(va, bytes);
        return Err(e);
    }
    let count = shared.frames.len();
    pages.regions.insert(first, Region { count, live: count });
    Ok(va)
}

pub fn map_shared_fixed(va: usize, shared: &Shared, prot: Protection) -> Result<(), Error> {
    let mut pages = PAGES.lock();
    let first = match span(va, shared.frames.len() * PAGE_SIZE) {
        Ok((first, count)) if pages.owns(first, count) => first,
        Ok(_) => Err(Error::NotMapped).inspect_err(|_| pages.discard(shared, 0))?,
        Err(e) => Err(e).inspect_err(|_| pages.discard(shared, 0))?,
    };
    pages.clear(first, shared.frames.len());
    pages.fill_lent(first, shared, prot)
}

pub fn unmap(va: usize, bytes: usize) -> Result<(), Error> {
    let (first, count) = span(va, bytes)?;
    let mut freed = Vec::new();
    {
        let mut pages = PAGES.lock();
        for (start, end) in pages.owned.remove(first, first + count) {
            pages.drop_span(start, end, &mut freed);
        }
    }
    release(&freed);
    Ok(())
}

pub fn protect(va: usize, bytes: usize, prot: Protection) -> Result<(), Error> {
    let (first, count) = span(va, bytes)?;
    let mut pages = PAGES.lock();
    if !pages.owns(first, count) {
        return Err(Error::NotMapped);
    }
    let denied = pages
        .table
        .range(first..first + count)
        .any(|(_, p)| p.lent.is_some_and(|l| !prot.within(l.max)));
    if denied {
        return Err(Error::Denied);
    }
    let kept = match prot.accessible() {
        true => Vec::new(),
        false => pages.entries(first, first + count),
    };
    let every = match prot.accessible() {
        true => first..first + count,
        false => 0..0,
    };
    for page in every.chain(kept) {
        let old = pages.entry(page);
        let new = pages.show(page, old, prot)?;
        pages.keep(page, new);
    }
    Ok(())
}

pub fn mapped(va: usize, bytes: usize) -> Result<bool, Error> {
    let (first, count) = span(va, bytes)?;
    Ok(PAGES.lock().owns(first, count))
}

pub fn released_anchors() -> Vec<CPtr> {
    core::mem::take(&mut PAGES.lock().released)
}

pub(crate) fn locks_are_free() -> bool {
    PAGES.is_free()
}

pub(crate) fn access_at(va: usize) -> Option<(Rights, usize)> {
    let page = *PAGES.lock().table.get(&(va / PAGE_SIZE))?;
    Some((page.prot.rights(), page.prot.attrs()))
}

pub fn lent_at(va: usize) -> Option<(CPtr, u64)> {
    let page = *PAGES.lock().table.get(&(va / PAGE_SIZE))?;
    let offset = (va % PAGE_SIZE) as u64;
    page.lent
        .map(|lent| (lent.anchor, lent.index * PAGE_SIZE as u64 + offset))
}

pub fn anchors() -> Vec<CPtr> {
    PAGES.lock().anchors.keys().copied().collect()
}

pub(crate) fn idle_frames() -> Vec<CPtr> {
    let mut idle = PAGES.lock().idle.clone();
    idle.sort_unstable();
    idle
}

pub(crate) fn forget_idle_frames() {
    let idle = core::mem::take(&mut PAGES.lock().idle);
    idle.into_iter().for_each(space::free_slot);
}
