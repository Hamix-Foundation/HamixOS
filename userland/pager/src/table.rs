use core::ops::Range;
use core::sync::atomic::{AtomicBool, AtomicU8, AtomicU64, AtomicUsize, Ordering};

use hxrt::space::{self, LARGE_PAGE_SIZE, PAGE_SIZE};
use hxrt::sys::abi::{CPtr, Error};

pub const RESIDENT: u8 = 1;
pub const PROBED: u8 = 2;
pub const AWAY: u8 = 3;

const TABLE_PAGES: usize = 64;
const PER_PAGE: usize = PAGE_SIZE / size_of::<Entry>();
pub const MAX_PAGES: usize = TABLE_PAGES * PER_PAGE;

pub struct Entry {
    untyped: AtomicUsize,
    frame: AtomicUsize,
    lease: AtomicU64,
    state: AtomicU8,
    pinned: AtomicBool,
}

#[derive(Clone, Copy)]
pub struct Lease {
    pub untyped: CPtr,
    pub frame: CPtr,
    pub id: u64,
}

impl Entry {
    pub fn lease(&self) -> Lease {
        Lease {
            untyped: self.untyped.load(Ordering::Relaxed),
            frame: self.frame.load(Ordering::Relaxed),
            id: self.lease.load(Ordering::Relaxed),
        }
    }

    pub fn set_lease(&self, lease: Lease) {
        self.untyped.store(lease.untyped, Ordering::Relaxed);
        self.frame.store(lease.frame, Ordering::Relaxed);
        self.lease.store(lease.id, Ordering::Relaxed);
    }

    pub fn state(&self) -> u8 {
        self.state.load(Ordering::Acquire)
    }

    pub fn set_state(&self, state: u8) {
        self.state.store(state, Ordering::Release);
    }

    pub fn is_pinned(&self) -> bool {
        self.pinned.load(Ordering::Acquire)
    }

    pub fn set_pinned(&self, pinned: bool) {
        self.pinned.store(pinned, Ordering::Release);
    }
}

pub struct Table {
    entries: AtomicUsize,
    mapped: AtomicUsize,
    first: AtomicUsize,
    count: AtomicUsize,
}

impl Table {
    pub const fn new() -> Self {
        Self {
            entries: AtomicUsize::new(0),
            mapped: AtomicUsize::new(0),
            first: AtomicUsize::new(0),
            count: AtomicUsize::new(0),
        }
    }

    pub fn reserve(&self) -> Result<(), Error> {
        let entries = space::reserve(TABLE_PAGES * PAGE_SIZE)?;
        self.entries.store(entries, Ordering::Release);
        Ok(())
    }

    pub fn clear(&self) {
        for word in [&self.count, &self.mapped, &self.first, &self.entries] {
            word.store(0, Ordering::Release);
        }
    }

    pub fn count(&self) -> usize {
        self.count.load(Ordering::Acquire)
    }

    pub fn entry(&self, index: usize) -> Option<&'static Entry> {
        let base = self.entries.load(Ordering::Acquire);
        let is_mapped = index < self.mapped.load(Ordering::Acquire) * PER_PAGE;
        (base != 0 && is_mapped).then(|| unsafe { &*(base as *const Entry).add(index) })
    }

    pub fn address(&self, index: usize) -> usize {
        self.first.load(Ordering::Acquire) + index * LARGE_PAGE_SIZE
    }

    pub fn index_of(&self, address: usize) -> Option<usize> {
        let first = self.first.load(Ordering::Acquire);
        let index = address.checked_sub(first).filter(|_| first != 0)? / LARGE_PAGE_SIZE;
        (index < self.count()).then_some(index)
    }

    pub fn place(&self, va: usize) -> Result<usize, Error> {
        if self.first.load(Ordering::Acquire) == 0 {
            self.first.store(va, Ordering::Release);
        }
        let index = (va - self.first.load(Ordering::Acquire)) / LARGE_PAGE_SIZE;
        if index >= MAX_PAGES {
            return Err(Error::RangeError);
        }
        while self.mapped.load(Ordering::Acquire) * PER_PAGE <= index {
            let page = self.entries.load(Ordering::Acquire) + self.mapped.load(Ordering::Acquire) * PAGE_SIZE;
            space::map_new_page(page)?;
            self.mapped.fetch_add(1, Ordering::AcqRel);
        }
        Ok(index)
    }

    pub fn publish(&self, index: usize) {
        self.count.fetch_max(index + 1, Ordering::AcqRel);
    }

    pub fn indices(&self, bytes: Range<usize>) -> Range<usize> {
        let first = self.first.load(Ordering::Acquire);
        if first == 0 || bytes.end <= first || bytes.is_empty() {
            return 0..0;
        }
        let start = bytes.start.saturating_sub(first) / LARGE_PAGE_SIZE;
        let end = (bytes.end - first).div_ceil(LARGE_PAGE_SIZE).min(self.count());
        start.min(end)..end
    }
}
