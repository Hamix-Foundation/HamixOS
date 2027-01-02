use alloc::boxed::Box;
use alloc::collections::{BTreeMap, VecDeque};
use alloc::vec::Vec;
use core::ops::Range;

use hxcipher::seal::{KEY_BYTES, Key, TAG_BYTES};

use crate::compress::{Compressor, decompress};

pub const SEGMENT: usize = 64 * 1024;
pub const BLOCK: usize = 4096;
const WORTH_KEEPING: usize = SEGMENT / 4 * 3;
pub const HEADER_BLOCKS: u64 = 1;
const BOOKKEEPING_ROOM: usize = 64 * 1024;
const MEMORY_PER_PLACE: usize = 1024;
const PLACES_AT_LEAST: usize = 1024;
const STALE_AGES_ALLOWED: usize = 1024;
const WORD_BITS: u64 = u64::BITS as u64;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DiskError {
    OutOfRange,
    Io,
}

pub trait Disk {
    fn blocks(&self) -> u64;
    fn read(&mut self, first: u64, out: &mut [u8]) -> Result<(), DiskError>;
    fn write(&mut self, first: u64, data: &[u8]) -> Result<(), DiskError>;
    fn flush(&mut self) -> Result<(), DiskError>;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StoreError {
    Full,
    Absent,
    Lost,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Usage {
    pub segments: u64,
    pub memory_bytes: u64,
    pub memory_limit: u64,
    pub disk_blocks: u64,
    pub disk_limit: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Name {
    pub owner: u64,
    pub segment: u64,
}

#[derive(Clone, Copy)]
struct Extent {
    first: u64,
    length: usize,
    serial: u64,
    tag: [u8; TAG_BYTES],
}

impl Extent {
    fn blocks(&self) -> u64 {
        self.length.div_ceil(BLOCK) as u64
    }
}

struct Packed {
    pages: Vec<Box<[u8; BLOCK]>>,
    length: usize,
}

impl Packed {
    fn new(data: &[u8]) -> Option<Self> {
        let mut pages = Vec::new();
        pages.try_reserve_exact(data.len().div_ceil(BLOCK)).ok()?;
        for part in data.chunks(BLOCK) {
            let mut page = Vec::new();
            page.try_reserve_exact(BLOCK).ok()?;
            page.extend_from_slice(part);
            page.resize(BLOCK, 0);
            pages.push(page.into_boxed_slice().try_into().ok()?);
        }
        Some(Self {
            pages,
            length: data.len(),
        })
    }

    fn unfold<'a>(&self, out: &'a mut [u8]) -> &'a [u8] {
        let whole = &mut out[..self.length];
        for (part, page) in whole.chunks_mut(BLOCK).zip(&self.pages) {
            part.copy_from_slice(&page[..part.len()]);
        }
        whole
    }
}

enum Place {
    Filled(u64),
    Memory(Packed, u64),
    Disk(Extent),
}

struct Map {
    used: Vec<u64>,
    blocks: u64,
    taken: u64,
    next: u64,
}

impl Map {
    fn new(blocks: u64) -> Option<Self> {
        let count = usize::try_from(blocks.div_ceil(WORD_BITS)).ok()?;
        let mut used = Vec::new();
        used.try_reserve_exact(count).ok()?;
        used.resize(count, 0);
        Some(Self {
            used,
            blocks,
            taken: 0,
            next: 0,
        })
    }

    fn is_used(&self, block: u64) -> bool {
        self.used[(block / WORD_BITS) as usize] >> (block % WORD_BITS) & 1 != 0
    }

    fn mark(&mut self, first: u64, count: u64, is_used: bool) {
        for block in first..first + count {
            let bit = 1 << (block % WORD_BITS);
            let word = &mut self.used[(block / WORD_BITS) as usize];
            *word = if is_used { *word | bit } else { *word & !bit };
        }
        self.taken = if is_used {
            self.taken + count
        } else {
            self.taken - count
        };
    }

    fn search(&self, from: u64, to: u64, count: u64) -> Option<u64> {
        let (mut first, mut at) = (from, from);
        while at < to {
            if at.is_multiple_of(WORD_BITS) && self.used[(at / WORD_BITS) as usize] == u64::MAX {
                at += WORD_BITS;
                first = at;
                continue;
            }
            at += 1;
            if self.is_used(at - 1) {
                first = at;
            } else if at - first == count {
                return Some(first);
            }
        }
        None
    }

    fn take(&mut self, count: u64) -> Option<u64> {
        let found = self
            .search(self.next, self.blocks, count)
            .or_else(|| self.search(0, (self.next + count).min(self.blocks), count))?;
        self.mark(found, count, true);
        self.next = found + count;
        Some(found)
    }
}

struct Backing<D> {
    disk: D,
    map: Map,
}

pub struct Store<D> {
    places: BTreeMap<Name, Place>,
    ages: VecDeque<(u64, Name)>,
    age: u64,
    memory: usize,
    memory_limit: usize,
    backing: Option<Backing<D>>,
    key: Key,
    serial: u64,
    compressor: Box<Compressor>,
    scratch: Box<[u8]>,
    spare: Box<[u8]>,
    bookkeeping_room: Vec<u8>,
}

fn filled(data: &[u8; SEGMENT]) -> Option<u64> {
    let words = data.as_chunks::<8>().0;
    words
        .iter()
        .all(|word| *word == words[0])
        .then(|| u64::from_ne_bytes(words[0]))
}

fn context(name: Name) -> [u8; 16] {
    let mut out = [0; 16];
    out[..8].copy_from_slice(&name.owner.to_le_bytes());
    out[8..].copy_from_slice(&name.segment.to_le_bytes());
    out
}

fn nonce(serial: u64) -> [u32; 3] {
    [0, serial as u32, (serial >> 32) as u32]
}

impl<D: Disk> Store<D> {
    pub fn new(key: &[u8; KEY_BYTES], memory_limit: usize) -> Self {
        Self {
            places: BTreeMap::new(),
            ages: VecDeque::new(),
            age: 0,
            memory: 0,
            memory_limit,
            backing: None,
            key: Key::new(key),
            serial: 0,
            compressor: Box::default(),
            scratch: alloc::vec![0; SEGMENT].into_boxed_slice(),
            spare: alloc::vec![0; SEGMENT].into_boxed_slice(),
            bookkeeping_room: Vec::with_capacity(BOOKKEEPING_ROOM),
        }
    }

    pub fn has_disk(&self) -> bool {
        self.backing.is_some()
    }

    pub fn attach(&mut self, disk: D) -> bool {
        let map = Map::new(disk.blocks().saturating_sub(HEADER_BLOCKS));
        match map.filter(|_| self.backing.is_none()) {
            Some(map) => {
                self.backing = Some(Backing { disk, map });
                true
            }
            None => false,
        }
    }

    pub fn detach(&mut self) -> bool {
        let is_idle = self.backing.as_ref().is_none_or(|backing| backing.map.taken == 0);
        if is_idle {
            self.backing = None;
        }
        is_idle
    }

    pub fn usage(&self) -> Usage {
        let (disk_blocks, disk_limit) = self.backing.as_ref().map_or((0, 0), |b| (b.map.taken, b.map.blocks));
        Usage {
            segments: self.places.len() as u64,
            memory_bytes: self.memory as u64,
            memory_limit: self.memory_limit as u64,
            disk_blocks,
            disk_limit,
        }
    }

    fn write_out(&mut self, name: Name, length: usize) -> Result<Extent, StoreError> {
        let backing = self.backing.as_mut().ok_or(StoreError::Full)?;
        let whole = length.next_multiple_of(BLOCK);
        self.scratch[length..whole].fill(0);
        let serial = self.serial;
        self.serial += 1;
        let tag = self.key.seal(nonce(serial), &context(name), &mut self.scratch[..whole]);
        let blocks = (whole / BLOCK) as u64;
        let first = backing.map.take(blocks).ok_or(StoreError::Full)?;
        if backing
            .disk
            .write(HEADER_BLOCKS + first, &self.scratch[..whole])
            .is_err()
        {
            backing.map.mark(first, blocks, false);
            return Err(StoreError::Full);
        }
        Ok(Extent {
            first,
            length,
            serial,
            tag,
        })
    }

    fn oldest_in_memory(&mut self) -> Option<Name> {
        while let Some((age, name)) = self.ages.pop_front() {
            if matches!(self.places.get(&name), Some(Place::Memory(_, kept)) if *kept == age) {
                return Some(name);
            }
        }
        None
    }

    fn move_oldest_to_disk(&mut self) -> Result<(), StoreError> {
        if self.backing.is_none() {
            return Err(StoreError::Full);
        }
        let name = self.oldest_in_memory().ok_or(StoreError::Full)?;
        let Some(Place::Memory(packed, age)) = self.places.get(&name) else {
            return Err(StoreError::Full);
        };
        let (length, age) = (packed.length, *age);
        packed.unfold(&mut self.scratch);
        match self.write_out(name, length) {
            Ok(extent) => {
                self.memory -= length;
                self.places.insert(name, Place::Disk(extent));
                Ok(())
            }
            Err(e) => {
                self.ages.push_front((age, name));
                Err(e)
            }
        }
    }

    fn places_limit(&self) -> usize {
        let on_disk = self.backing.as_ref().map_or(0, |backing| backing.map.blocks as usize);
        (self.memory_limit / MEMORY_PER_PLACE + on_disk).max(PLACES_AT_LEAST)
    }

    fn drop_stale_ages(&mut self) {
        if self.ages.len() > 2 * self.places.len() + STALE_AGES_ALLOWED {
            let places = &self.places;
            self.ages
                .retain(|(age, name)| matches!(places.get(name), Some(Place::Memory(_, kept)) if kept == age));
        }
    }

    fn keep(&mut self, name: Name, length: usize) -> Option<Place> {
        let packed = Packed::new(&self.scratch[..length])?;
        self.drop_stale_ages();
        self.ages.try_reserve(1).ok()?;
        self.memory += length;
        self.age += 1;
        self.ages.push_back((self.age, name));
        Some(Place::Memory(packed, self.age))
    }

    fn pack(&mut self, data: &[u8; SEGMENT]) -> usize {
        match self.compressor.compress(data, &mut self.scratch[..WORTH_KEEPING]) {
            Some(length) => length,
            None => {
                self.scratch.copy_from_slice(data);
                SEGMENT
            }
        }
    }

    pub fn put(&mut self, name: Name, data: &[u8; SEGMENT]) -> Result<(), StoreError> {
        self.remove(name);
        if self.places.len() >= self.places_limit() {
            return Err(StoreError::Full);
        }
        self.bookkeeping_room
            .try_reserve_exact(BOOKKEEPING_ROOM)
            .map_err(|_| StoreError::Full)?;
        let place = match filled(data) {
            Some(word) => Place::Filled(word),
            None => self.place(name, data)?,
        };
        self.bookkeeping_room = Vec::new();
        self.places.insert(name, place);
        let _ = self.bookkeeping_room.try_reserve_exact(BOOKKEEPING_ROOM);
        Ok(())
    }

    fn place(&mut self, name: Name, data: &[u8; SEGMENT]) -> Result<Place, StoreError> {
        let mut length = self.pack(data);
        if length < SEGMENT && length <= self.memory_limit {
            let mut has_moved = false;
            while self.memory + length > self.memory_limit && self.move_oldest_to_disk().is_ok() {
                has_moved = true;
            }
            if has_moved {
                length = self.pack(data);
            }
            if self.memory + length <= self.memory_limit
                && let Some(place) = self.keep(name, length)
            {
                return Ok(place);
            }
        }
        self.write_out(name, length).map(Place::Disk)
    }

    pub fn take(&mut self, name: Name, out: &mut [u8; SEGMENT]) -> Result<(), StoreError> {
        let read = self.read(name, out);
        if read.is_ok() {
            self.remove(name);
        }
        read
    }

    pub fn trade(&mut self, wanted: Name, given: Name, data: &mut [u8; SEGMENT]) -> Result<(), StoreError> {
        let mut spare = core::mem::take(&mut self.spare);
        let traded = match spare.first_chunk_mut() {
            Some(kept) => self.trade_keeping(wanted, given, data, kept),
            None => Err(StoreError::Full),
        };
        self.spare = spare;
        traded
    }

    fn trade_keeping(
        &mut self,
        wanted: Name,
        given: Name,
        data: &mut [u8; SEGMENT],
        kept: &mut [u8; SEGMENT],
    ) -> Result<(), StoreError> {
        kept.copy_from_slice(data);
        if let Err(e) = self.read(wanted, data) {
            data.copy_from_slice(kept);
            return Err(e);
        }
        self.remove(wanted);
        let Err(refused) = self.put(given, kept) else {
            return Ok(());
        };
        let restored = self.put(wanted, data);
        data.copy_from_slice(kept);
        Err(restored.err().map_or(refused, |_| StoreError::Lost))
    }

    fn read(&mut self, name: Name, out: &mut [u8; SEGMENT]) -> Result<(), StoreError> {
        match self.places.get(&name).ok_or(StoreError::Absent)? {
            Place::Filled(word) => {
                out.as_chunks_mut::<8>()
                    .0
                    .iter_mut()
                    .for_each(|chunk| *chunk = word.to_ne_bytes());
                Ok(())
            }
            Place::Memory(packed, _) => decompress(packed.unfold(&mut self.scratch), out).ok_or(StoreError::Lost),
            Place::Disk(extent) => {
                let extent = *extent;
                self.read_back(name, extent, out)
            }
        }
    }

    fn read_back(&mut self, name: Name, extent: Extent, out: &mut [u8; SEGMENT]) -> Result<(), StoreError> {
        let backing = self.backing.as_mut().ok_or(StoreError::Lost)?;
        let whole = &mut self.scratch[..extent.length.next_multiple_of(BLOCK)];
        backing
            .disk
            .read(HEADER_BLOCKS + extent.first, whole)
            .map_err(|_| StoreError::Lost)?;
        self.key
            .open(nonce(extent.serial), &context(name), whole, &extent.tag)
            .map_err(|_| StoreError::Lost)?;
        match extent.length {
            SEGMENT => out.copy_from_slice(whole),
            length => decompress(&whole[..length], out).ok_or(StoreError::Lost)?,
        }
        Ok(())
    }

    pub fn remove(&mut self, name: Name) {
        match self.places.remove(&name) {
            Some(Place::Memory(packed, _)) => self.memory -= packed.length,
            Some(Place::Disk(extent)) => {
                if let Some(backing) = &mut self.backing {
                    backing.map.mark(extent.first, extent.blocks(), false);
                }
            }
            Some(Place::Filled(_)) | None => {}
        }
        if self.places.is_empty() {
            self.ages.clear();
        }
    }

    pub fn discard(&mut self, owner: u64, segments: Range<u64>) {
        if segments.is_empty() {
            return;
        }
        let name = |segment| Name { owner, segment };
        let range = name(segments.start)..name(segments.end);
        while let Some(held) = self.places.range(range.clone()).next().map(|(&held, _)| held) {
            self.remove(held);
        }
    }

    pub fn forget(&mut self, owner: u64) {
        self.discard(owner, 0..u64::MAX);
        self.remove(Name {
            owner,
            segment: u64::MAX,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct NoDisk;

    impl Disk for NoDisk {
        fn blocks(&self) -> u64 {
            0
        }

        fn read(&mut self, _: u64, _: &mut [u8]) -> Result<(), DiskError> {
            Err(DiskError::OutOfRange)
        }

        fn write(&mut self, _: u64, _: &[u8]) -> Result<(), DiskError> {
            Err(DiskError::OutOfRange)
        }

        fn flush(&mut self) -> Result<(), DiskError> {
            Ok(())
        }
    }

    #[test]
    fn storing_one_segment_again_and_again_does_not_grow_the_queue() {
        let mut store: Store<NoDisk> = Store::new(&[1; KEY_BYTES], 1 << 20);
        let mut data = Box::new([0; SEGMENT]);
        data[0] = 1;
        for _ in 0..5 * STALE_AGES_ALLOWED {
            store.put(Name { owner: 1, segment: 1 }, &data).unwrap();
        }
        assert!(store.ages.len() <= STALE_AGES_ALLOWED + 3, "{}", store.ages.len());
        store.take(Name { owner: 1, segment: 1 }, &mut data).unwrap();
        assert_eq!(data[..2], [1, 0]);
    }
}
