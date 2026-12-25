use core::sync::atomic::{Ordering, fence};

use crate::board::{Board, Fault, Memory};

pub const DESCRIPTOR_BYTES: usize = 16;
pub const ENTRIES: usize = 64;
pub const RING_BYTES: usize = ENTRIES * DESCRIPTOR_BYTES;
const BLOCK_BYTES: usize = 4096;
const _: () = assert!(RING_BYTES <= BLOCK_BYTES);

pub struct Ring<M> {
    memory: M,
    entries: usize,
}

impl<M: Memory> Ring<M> {
    pub fn new(board: &impl Board<Memory = M>, entries: usize) -> Result<Self, Fault> {
        let memory = board.contiguous(BLOCK_BYTES)?;
        Ok(Self {
            memory,
            entries: entries.clamp(1, ENTRIES),
        })
    }

    pub fn address(&self) -> u64 {
        self.memory.address()
    }

    pub fn entries(&self) -> usize {
        self.entries
    }

    pub fn after(&self, index: usize) -> usize {
        (index + 1) % self.entries
    }

    pub fn is_last(&self, index: usize) -> bool {
        index + 1 == self.entries
    }

    pub fn word(&self, index: usize, word: usize) -> u32 {
        let value = self.memory.read(index * DESCRIPTOR_BYTES + word * size_of::<u32>());
        fence(Ordering::SeqCst);
        value
    }

    pub fn put(&self, index: usize, word: usize, value: u32) {
        self.memory
            .write(index * DESCRIPTOR_BYTES + word * size_of::<u32>(), value);
    }

    pub fn put_address(&self, index: usize, first_word: usize, address: u64) {
        self.put(index, first_word, address as u32);
        self.put(index, first_word + 1, (address >> 32) as u32);
    }
}

pub fn publish() {
    fence(Ordering::SeqCst);
}

#[derive(Default)]
pub struct Window {
    oldest: usize,
    pending: usize,
}

impl Window {
    pub fn oldest(&self) -> Option<usize> {
        (self.pending > 0).then_some(self.oldest)
    }

    pub fn retire(&mut self, entries: usize) {
        self.oldest = (self.oldest + 1) % entries;
        self.pending = self.pending.saturating_sub(1);
    }

    pub fn free(&self, entries: usize) -> Option<usize> {
        (self.pending + 1 < entries).then(|| (self.oldest + self.pending) % entries)
    }

    pub fn take(&mut self) {
        self.pending += 1;
    }
}
