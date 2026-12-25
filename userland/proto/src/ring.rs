use core::fmt::{self, Write};
use core::sync::atomic::{AtomicUsize, Ordering, fence};

pub const PAGE_BYTES: usize = 4096;
pub const MAX_PAGES_LOG2: usize = 4;
pub const MIN_SLOT_WORDS: usize = 4;
pub const MAX_SLOT_WORDS: usize = 32;
pub const ENTRY_HEADER_WORDS: usize = 2;
pub const MAX_PAYLOAD_WORDS: usize = MAX_SLOT_WORDS - ENTRY_HEADER_WORDS;

const WORD_BYTES: usize = size_of::<usize>();
const LINE_WORDS: usize = 128 / WORD_BYTES;
const TAIL: usize = 0;
const HEAD: usize = LINE_WORDS;
const SLEEPING: usize = LINE_WORDS + 1;
const HEADER_WORDS: usize = 2 * LINE_WORDS;
const LEN_BITS: usize = 8;
const LEN_MASK: usize = (1 << LEN_BITS) - 1;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Broken;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Geometry {
    pages_log2: usize,
    slot_words: usize,
}

impl Geometry {
    pub const fn new(pages_log2: usize, slot_words: usize) -> Option<Self> {
        if pages_log2 > MAX_PAGES_LOG2
            || !slot_words.is_power_of_two()
            || slot_words < MIN_SLOT_WORDS
            || slot_words > MAX_SLOT_WORDS
        {
            return None;
        }
        Some(Self { pages_log2, slot_words })
    }

    pub const fn pages_log2(self) -> usize {
        self.pages_log2
    }

    pub const fn slot_words(self) -> usize {
        self.slot_words
    }

    pub const fn pages_per_ring(self) -> usize {
        1 << self.pages_log2
    }

    pub const fn ring_bytes(self) -> usize {
        PAGE_BYTES << self.pages_log2
    }

    pub const fn ring_words(self) -> usize {
        self.ring_bytes() / WORD_BYTES
    }

    pub const fn capacity(self) -> usize {
        let slots = (self.ring_words() - HEADER_WORDS) / self.slot_words;
        1 << (usize::BITS - 1 - slots.leading_zeros())
    }

    pub const fn payload_words(self) -> usize {
        self.slot_words - ENTRY_HEADER_WORDS
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EntryHeader {
    pub tag: usize,
    pub code: usize,
    pub len: usize,
}

pub struct Ring {
    words: &'static [AtomicUsize],
    geometry: Geometry,
}

impl Ring {
    pub fn new(words: &'static [AtomicUsize], geometry: Geometry) -> Option<Self> {
        (words.len() == geometry.ring_words()).then_some(Self { words, geometry })
    }

    pub fn reset(&self, consumer_sleeping: bool) {
        self.words.iter().for_each(|w| w.store(0, Ordering::Relaxed));
        self.words[SLEEPING].store(consumer_sleeping as usize, Ordering::Relaxed);
        fence(Ordering::Release);
    }

    fn slot(&self, index: usize) -> &[AtomicUsize] {
        let start = HEADER_WORDS + (index & (self.geometry.capacity() - 1)) * self.geometry.slot_words;
        &self.words[start..start + self.geometry.slot_words]
    }

    fn occupied(&self, tail: usize, head: usize) -> Result<usize, Broken> {
        let n = tail.wrapping_sub(head);
        if n > self.geometry.capacity() {
            Err(Broken)
        } else {
            Ok(n)
        }
    }
}

pub struct Producer {
    ring: Ring,
    tail: usize,
    published: usize,
}

impl Producer {
    pub fn new(ring: Ring) -> Self {
        Self {
            ring,
            tail: 0,
            published: 0,
        }
    }

    pub fn space(&self) -> Result<usize, Broken> {
        let head = self.ring.words[HEAD].load(Ordering::Acquire);
        let used = self.ring.occupied(self.tail, head)?;
        Ok(self.ring.geometry.capacity() - used)
    }

    pub fn push(&mut self, tag: usize, code: usize, payload: &[usize]) -> Result<(), Broken> {
        let geometry = self.ring.geometry;
        if payload.len() > geometry.payload_words() || code > usize::MAX >> LEN_BITS {
            return Err(Broken);
        }
        let slot = self.ring.slot(self.tail);
        slot[0].store(tag, Ordering::Relaxed);
        slot[1].store(code << LEN_BITS | payload.len(), Ordering::Relaxed);
        for (dst, &w) in slot[ENTRY_HEADER_WORDS..].iter().zip(payload) {
            dst.store(w, Ordering::Relaxed);
        }
        self.tail = self.tail.wrapping_add(1);
        Ok(())
    }

    pub fn publish(&mut self) -> bool {
        if self.published == self.tail {
            return false;
        }
        self.published = self.tail;
        self.ring.words[TAIL].store(self.tail, Ordering::Release);
        fence(Ordering::SeqCst);
        self.ring.words[SLEEPING].load(Ordering::Relaxed) != 0
    }
}

pub struct Consumer {
    ring: Ring,
    head: usize,
    tail: usize,
}

impl Consumer {
    pub fn new(ring: Ring) -> Self {
        Self { ring, head: 0, tail: 0 }
    }

    pub fn available(&mut self) -> Result<usize, Broken> {
        let tail = self.ring.words[TAIL].load(Ordering::Acquire);
        let n = self.ring.occupied(tail, self.head)?;
        self.tail = tail;
        Ok(n)
    }

    pub fn pop(&mut self, payload: &mut [usize]) -> Option<EntryHeader> {
        if self.head == self.tail {
            return None;
        }
        let slot = self.ring.slot(self.head);
        let tag = slot[0].load(Ordering::Relaxed);
        let info = slot[1].load(Ordering::Relaxed);
        let len = info & LEN_MASK;
        for (dst, src) in payload.iter_mut().zip(&slot[ENTRY_HEADER_WORDS..]).take(len) {
            *dst = src.load(Ordering::Relaxed);
        }
        self.head = self.head.wrapping_add(1);
        Some(EntryHeader {
            tag,
            code: info >> LEN_BITS,
            len,
        })
    }

    pub fn release(&self) {
        self.ring.words[HEAD].store(self.head, Ordering::Release);
    }

    pub fn prepare_sleep(&mut self) -> Result<bool, Broken> {
        self.ring.words[SLEEPING].store(1, Ordering::Relaxed);
        fence(Ordering::SeqCst);
        Ok(self.available()? == 0)
    }

    pub fn awake(&self) {
        self.ring.words[SLEEPING].store(0, Ordering::Relaxed);
    }
}

pub fn describe_layout(out: &mut dyn Write) -> fmt::Result {
    writeln!(out, "ring page {PAGE_BYTES} pages 1..={} per ring", 1 << MAX_PAGES_LOG2)?;
    writeln!(out, "ring slot words {MIN_SLOT_WORDS}..={MAX_SLOT_WORDS} power of two")?;
    writeln!(
        out,
        "ring word tail {TAIL} head {HEAD} sleeping {SLEEPING} entries {HEADER_WORDS}"
    )?;
    writeln!(out, "ring capacity power of two, indices free running")?;
    writeln!(out, "ring entry tag, code << {LEN_BITS} | len, payload")?;
    writeln!(out, "ring pair submission then completion")
}
