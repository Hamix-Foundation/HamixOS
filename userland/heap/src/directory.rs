use core::sync::atomic::{AtomicU32, AtomicU64, AtomicUsize, Ordering};

use crate::PAGE_SIZE;
use crate::class::{MAX_SLOTS, class_size, slab_pages, slot_at};

const WORD_BITS: usize = u64::BITS as usize;
pub const BITMAP_WORDS: usize = MAX_SLOTS / WORD_BITS;
const CLASS_SHIFT: u32 = 8;
const OFFSET_SHIFT: u32 = 16;
const BYTE: u32 = 0xff;
const MAPS_PRESENT: u32 = 1 << 31;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Misuse {
    ForeignPointer,
    MisalignedPointer,
    AlreadyFree,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Retired {
    Small(usize),
    Large,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tag {
    Interior,
    FreeEdge,
    Slab { class: usize, offset: usize },
    Large,
}

const INTERIOR: u32 = 0;
const FREE_EDGE: u32 = 1;
const SLAB: u32 = 2;
const LARGE: u32 = 3;

impl Tag {
    fn encode(self) -> u32 {
        match self {
            Self::Interior => INTERIOR,
            Self::FreeEdge => FREE_EDGE,
            Self::Slab { class, offset } => SLAB | (class as u32) << CLASS_SHIFT | (offset as u32) << OFFSET_SHIFT,
            Self::Large => LARGE,
        }
    }

    fn decode(raw: u32) -> Self {
        match raw & BYTE {
            FREE_EDGE => Self::FreeEdge,
            SLAB => Self::Slab {
                class: (raw >> CLASS_SHIFT & BYTE) as usize,
                offset: ((raw & !MAPS_PRESENT) >> OFFSET_SHIFT) as usize,
            },
            LARGE => Self::Large,
            _ => Self::Interior,
        }
    }
}

#[repr(C)]
pub struct Page {
    tag: AtomicU32,
    pub count: u32,
    pub prev: u32,
    pub next: u32,
}

#[repr(C)]
pub struct Maps {
    pub free: [u64; BITMAP_WORDS],
    live: [AtomicU64; BITMAP_WORDS],
}

pub const PAGE_RECORD: usize = size_of::<Page>();
pub const MAPS_PER_PAGE: usize = PAGE_SIZE / size_of::<Maps>();

struct Slot {
    class: usize,
    head: usize,
    index: usize,
}

pub struct Directory {
    start: AtomicUsize,
    maps: AtomicUsize,
    pages: AtomicUsize,
}

impl Default for Directory {
    fn default() -> Self {
        Self::new()
    }
}

impl Directory {
    pub const fn new() -> Self {
        Self {
            start: AtomicUsize::new(0),
            maps: AtomicUsize::new(0),
            pages: AtomicUsize::new(0),
        }
    }

    pub(crate) fn place(&self, start: usize, maps: usize) {
        self.maps.store(maps, Ordering::Relaxed);
        self.start.store(start, Ordering::Release);
    }

    pub(crate) fn publish(&self, pages: usize) {
        self.pages.store(pages, Ordering::Release);
    }

    pub(crate) fn known_pages(&self) -> usize {
        self.pages.load(Ordering::Relaxed)
    }

    pub(crate) fn address(&self, page: usize) -> usize {
        self.start.load(Ordering::Relaxed) + page * PAGE_SIZE
    }

    pub(crate) fn record(&self, page: usize) -> *mut Page {
        (self.start.load(Ordering::Relaxed) - PAGE_SIZE - (page + 1) * PAGE_RECORD) as *mut Page
    }

    pub(crate) fn maps(&self, page: usize) -> *mut Maps {
        (self.maps.load(Ordering::Relaxed) + page * size_of::<Maps>()) as *mut Maps
    }

    unsafe fn raw_tag(&self, page: usize) -> &AtomicU32 {
        unsafe { &(*self.record(page)).tag }
    }

    pub(crate) unsafe fn tag(&self, page: usize) -> Tag {
        Tag::decode(unsafe { self.raw_tag(page) }.load(Ordering::Relaxed))
    }

    pub(crate) unsafe fn set_tag(&self, page: usize, tag: Tag) {
        let raw = unsafe { self.raw_tag(page) };
        raw.store(
            raw.load(Ordering::Relaxed) & MAPS_PRESENT | tag.encode(),
            Ordering::Relaxed,
        );
    }

    pub(crate) unsafe fn maps_present(&self, page: usize) -> bool {
        let group = page / MAPS_PER_PAGE * MAPS_PER_PAGE;
        unsafe { self.raw_tag(group) }.load(Ordering::Relaxed) & MAPS_PRESENT != 0
    }

    pub(crate) unsafe fn note_maps(&self, page: usize) {
        let group = page / MAPS_PER_PAGE * MAPS_PER_PAGE;
        unsafe { self.raw_tag(group) }.fetch_or(MAPS_PRESENT, Ordering::Relaxed);
    }

    pub(crate) unsafe fn clear_live(&self, page: usize) {
        unsafe {
            (*self.maps(page))
                .live
                .iter()
                .for_each(|w| w.store(0, Ordering::Relaxed))
        }
    }

    fn page_of(&self, block: usize) -> Result<usize, Misuse> {
        block
            .checked_sub(self.start.load(Ordering::Relaxed))
            .map(|offset| offset / PAGE_SIZE)
            .filter(|&page| page < self.pages.load(Ordering::Acquire))
            .ok_or(Misuse::ForeignPointer)
    }

    fn slot_in(&self, block: usize, page: usize, class: usize, offset: usize) -> Result<Slot, Misuse> {
        let head = page - offset;
        let index = slot_at(class, block - self.address(head)).ok_or(Misuse::MisalignedPointer)?;
        Ok(Slot { class, head, index })
    }

    pub(crate) fn slab_slot(&self, block: usize) -> Result<(usize, usize, usize), Misuse> {
        let page = self.page_of(block)?;
        match unsafe { self.tag(page) } {
            Tag::Slab { class, offset } => self
                .slot_in(block, page, class, offset)
                .map(|slot| (slot.class, slot.head, slot.index)),
            _ => Err(Misuse::ForeignPointer),
        }
    }

    fn live_word(&self, slot: &Slot) -> (&AtomicU64, u64) {
        let word = unsafe { &(*self.maps(slot.head)).live[slot.index / WORD_BITS] };
        (word, 1 << (slot.index % WORD_BITS))
    }

    pub fn claim(&self, block: usize) -> Result<(), Misuse> {
        let (class, head, index) = self.slab_slot(block)?;
        let (word, bit) = self.live_word(&Slot { class, head, index });
        word.fetch_or(bit, Ordering::Relaxed);
        Ok(())
    }

    pub fn retire(&self, block: usize) -> Result<Retired, Misuse> {
        let page = self.page_of(block)?;
        match unsafe { self.tag(page) } {
            Tag::Slab { class, offset } => {
                let slot = self.slot_in(block, page, class, offset)?;
                let (word, bit) = self.live_word(&slot);
                match word.fetch_and(!bit, Ordering::Relaxed) & bit {
                    0 => Err(Misuse::AlreadyFree),
                    _ => Ok(Retired::Small(class)),
                }
            }
            Tag::Large if block == self.address(page) => {
                let raw = unsafe { self.raw_tag(page) };
                let flags = raw.load(Ordering::Relaxed) & MAPS_PRESENT;
                raw.compare_exchange(flags | LARGE, flags | INTERIOR, Ordering::Acquire, Ordering::Relaxed)
                    .map(|_| Retired::Large)
                    .map_err(|_| Misuse::AlreadyFree)
            }
            Tag::Large => Err(Misuse::MisalignedPointer),
            Tag::FreeEdge | Tag::Interior => Err(Misuse::AlreadyFree),
        }
    }

    pub fn usable_size(&self, block: usize) -> Result<usize, Misuse> {
        let page = self.page_of(block)?;
        match unsafe { self.tag(page) } {
            Tag::Slab { class, offset } => {
                let slot = self.slot_in(block, page, class, offset)?;
                let (word, bit) = self.live_word(&slot);
                match word.load(Ordering::Relaxed) & bit {
                    0 => Err(Misuse::AlreadyFree),
                    _ => Ok(class_size(class)),
                }
            }
            Tag::Large if block == self.address(page) => Ok(unsafe { (*self.record(page)).count } as usize * PAGE_SIZE),
            Tag::Large => Err(Misuse::MisalignedPointer),
            Tag::FreeEdge | Tag::Interior => Err(Misuse::AlreadyFree),
        }
    }

    pub(crate) unsafe fn tag_slab(&self, head: usize, class: usize) {
        for offset in 0..slab_pages(class) {
            unsafe { self.set_tag(head + offset, Tag::Slab { class, offset }) };
        }
    }
}
