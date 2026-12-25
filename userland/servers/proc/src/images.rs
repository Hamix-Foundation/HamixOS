use alloc::vec::Vec;

use hxspawn::Prepared;

use crate::blocks::{Block, Blocks};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Key {
    pub device: u64,
    pub inode: u64,
    pub version: u64,
    pub size: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ImageId(u64);

struct Entry {
    id: ImageId,
    key: Option<Key>,
    image: Prepared<Block>,
    users: usize,
    used_at: u64,
}

pub struct Images {
    entries: Vec<Entry>,
    limit: usize,
    bytes: usize,
    next: u64,
    clock: u64,
}

impl Images {
    pub fn new(limit: usize) -> Self {
        Self {
            entries: Vec::new(),
            limit,
            bytes: 0,
            next: 1,
            clock: 0,
        }
    }

    fn tick(&mut self) -> u64 {
        self.clock += 1;
        self.clock
    }

    pub fn acquire(&mut self, key: Key) -> Option<ImageId> {
        let now = self.tick();
        let entry = self.entries.iter_mut().find(|e| e.key == Some(key))?;
        entry.users += 1;
        entry.used_at = now;
        Some(entry.id)
    }

    pub fn holds(&self, key: Key) -> bool {
        self.entries.iter().any(|e| e.key == Some(key))
    }

    pub fn share(&mut self, id: ImageId) {
        if let Some(entry) = self.entries.iter_mut().find(|e| e.id == id) {
            entry.users += 1;
        }
    }

    pub fn insert(&mut self, key: Option<Key>, image: Prepared<Block>, memory: &mut Blocks) -> ImageId {
        let id = ImageId(self.next);
        self.next += 1;
        let used_at = self.tick();
        self.bytes += image.bytes();
        self.entries.push(Entry {
            id,
            key,
            image,
            users: 1,
            used_at,
        });
        self.trim(memory);
        id
    }

    pub fn get(&self, id: ImageId) -> Option<&Prepared<Block>> {
        self.entries.iter().find(|e| e.id == id).map(|e| &e.image)
    }

    pub fn release(&mut self, id: ImageId, memory: &mut Blocks) {
        if let Some(entry) = self.entries.iter_mut().find(|e| e.id == id) {
            entry.users = entry.users.saturating_sub(1);
        }
        self.trim(memory);
    }

    pub fn drop_idle(&mut self, memory: &mut Blocks) {
        let (idle, kept): (Vec<Entry>, Vec<Entry>) = core::mem::take(&mut self.entries)
            .into_iter()
            .partition(|e| e.users == 0);
        self.entries = kept;
        for entry in idle {
            self.bytes -= entry.image.bytes();
            entry.image.release(memory);
        }
    }

    fn trim(&mut self, memory: &mut Blocks) {
        while let Some(i) = self.victim() {
            let entry = self.entries.swap_remove(i);
            self.bytes -= entry.image.bytes();
            entry.image.release(memory);
        }
    }

    fn victim(&self) -> Option<usize> {
        let idle = |e: &&Entry| e.users == 0;
        if let Some(i) = self.entries.iter().position(|e| e.users == 0 && e.key.is_none()) {
            return Some(i);
        }
        if self.bytes <= self.limit {
            return None;
        }
        self.entries
            .iter()
            .enumerate()
            .filter(|(_, e)| idle(e))
            .min_by_key(|(_, e)| e.used_at)
            .map(|(i, _)| i)
    }
}
