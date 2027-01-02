use alloc::boxed::Box;
use alloc::collections::{BTreeMap, BTreeSet};
use alloc::vec::Vec;

use crate::FsError;
use crate::checksum::crc32c;
use crate::codec::{Reader, Writer};
use crate::disk::{BLOCK, Disk};
use crate::superblock::{RING_SLOTS, RING_START};

pub const MINIMUM_BLOCKS: u64 = 256;

const GROUP_BLOCKS: u64 = BLOCK as u64 * 8;
const WORDS: usize = BLOCK / 8;
const ENTRY_BYTES: usize = 8;
const GROUPS_PER_INDEX: u64 = (BLOCK / ENTRY_BYTES) as u64;
const MAX_INDEX_BLOCKS: u64 = 256;
const COPIES: u64 = 2;
const SECOND: u32 = 1 << 31;
const CACHED_BITMAPS: usize = 256;
const RESERVE_DIVISOR: u64 = 64;
const RESERVE_LIMIT: u64 = 4096;
const RESERVE_FLOOR: u64 = 32;

#[derive(Clone, Copy, Debug)]
pub struct Layout {
    blocks: u64,
    groups: u64,
    pub index_blocks: u64,
    index_start: u64,
    bitmap_start: u64,
    pub data_start: u64,
}

impl Layout {
    pub fn new(blocks: u64) -> Result<Self, FsError> {
        if blocks < MINIMUM_BLOCKS {
            return Err(FsError::TooSmall);
        }
        let groups = blocks.div_ceil(GROUP_BLOCKS);
        let index_blocks = groups.div_ceil(GROUPS_PER_INDEX);
        if index_blocks > MAX_INDEX_BLOCKS {
            return Err(FsError::TooLarge);
        }
        let index_start = RING_START + RING_SLOTS;
        let bitmap_start = index_start + index_blocks * COPIES;
        Ok(Self {
            blocks,
            groups,
            index_blocks,
            index_start,
            bitmap_start,
            data_start: bitmap_start + groups * COPIES,
        })
    }

    fn index_at(&self, index: u64, slot: Slot) -> u64 {
        self.index_start + index * COPIES + u64::from(slot.second)
    }

    fn bitmap_at(&self, group: u64, slot: Slot) -> u64 {
        self.bitmap_start + group * COPIES + u64::from(slot.second)
    }

    fn unusable(&self, group: u64) -> impl Iterator<Item = u64> {
        let base = group * GROUP_BLOCKS;
        let reserved = self.data_start.saturating_sub(base).min(GROUP_BLOCKS);
        let present = (self.blocks - base).min(GROUP_BLOCKS);
        (0..reserved).chain(present..GROUP_BLOCKS)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Slot {
    checksum: u32,
    second: bool,
    free: u32,
}

impl Slot {
    pub fn encode(&self, w: &mut Writer) {
        w.u32(self.checksum)
            .u32(self.free | if self.second { SECOND } else { 0 });
    }

    pub fn decode(r: &mut Reader) -> Result<Self, FsError> {
        let (checksum, word) = (r.u32()?, r.u32()?);
        Ok(Self {
            checksum,
            second: word & SECOND != 0,
            free: word & !SECOND,
        })
    }

    fn replaced_by(&self, block: &[u8], free: u32) -> Self {
        Self {
            checksum: crc32c(block),
            second: !self.second,
            free,
        }
    }
}

struct Bitmap {
    words: Box<[u64; WORDS]>,
    dirty: bool,
}

impl Bitmap {
    fn decode(block: &[u8]) -> Self {
        let mut words = Box::new([0; WORDS]);
        for (word, bytes) in words.iter_mut().zip(block.as_chunks::<8>().0) {
            *word = u64::from_le_bytes(*bytes);
        }
        Self { words, dirty: false }
    }

    fn encode(&self) -> Vec<u8> {
        self.words.iter().flat_map(|w| w.to_le_bytes()).collect()
    }

    fn free(&self) -> u32 {
        self.words.iter().map(|w| w.count_zeros()).sum()
    }

    fn used(&self, bit: u64) -> bool {
        self.words[(bit / 64) as usize] & 1 << (bit % 64) != 0
    }

    fn set(&mut self, bit: u64, used: bool) {
        let word = &mut self.words[(bit / 64) as usize];
        let mask = 1 << (bit % 64);
        *word = if used { *word | mask } else { *word & !mask };
        self.dirty = true;
    }

    fn first_free(&self, from: u64) -> Option<u64> {
        let first = (from / 64) as usize;
        (first..WORDS).find_map(|i| {
            let hidden = if i == first { (1u64 << (from % 64)) - 1 } else { 0 };
            let open = !(self.words[i] | hidden);
            (open != 0).then(|| i as u64 * 64 + u64::from(open.trailing_zeros()))
        })
    }
}

#[derive(Clone, Copy, Debug)]
pub enum Area {
    Data,
    Node,
    Twin,
}

pub struct Space {
    layout: Layout,
    index: Vec<Slot>,
    groups: Vec<Slot>,
    bitmaps: BTreeMap<u64, Bitmap>,
    free: u64,
    fresh: BTreeSet<u64>,
    released: Vec<u64>,
    cursors: [u64; 3],
}

fn checked(disk: &mut impl Disk, at: u64, slot: Slot) -> Result<Vec<u8>, FsError> {
    let mut block = alloc::vec![0; BLOCK];
    disk.read(at, &mut block)?;
    match crc32c(&block) == slot.checksum {
        true => Ok(block),
        false => Err(FsError::Corrupt),
    }
}

impl Space {
    pub fn format(disk: &mut impl Disk) -> Result<Self, FsError> {
        let layout = Layout::new(disk.blocks())?;
        let mut space = Self {
            layout,
            index: alloc::vec![Slot::default(); layout.index_blocks as usize],
            groups: alloc::vec![Slot::default(); layout.groups as usize],
            bitmaps: BTreeMap::new(),
            free: 0,
            fresh: BTreeSet::new(),
            released: Vec::new(),
            cursors: Self::cursors(&layout),
        };
        for group in 0..layout.groups {
            let mut bitmap = Bitmap::decode(&[0; BLOCK]);
            layout.unusable(group).for_each(|bit| bitmap.set(bit, true));
            space.write_bitmap(disk, group, &bitmap)?;
        }
        space.write_index(disk, &(0..layout.index_blocks).collect())?;
        space.free = space.groups.iter().map(|g| u64::from(g.free)).sum();
        Ok(space)
    }

    pub fn load(disk: &mut impl Disk, blocks: u64, index: Vec<Slot>) -> Result<Self, FsError> {
        let layout = Layout::new(blocks)?;
        let mut groups = Vec::new();
        for (i, &slot) in index.iter().enumerate() {
            let block = checked(disk, layout.index_at(i as u64, slot), slot)?;
            let mut r = Reader(&block);
            while groups.len() < layout.groups as usize && !r.0.is_empty() {
                groups.push(Slot::decode(&mut r)?);
            }
        }
        if groups.len() as u64 != layout.groups || groups.iter().any(|g| u64::from(g.free) > GROUP_BLOCKS) {
            return Err(FsError::Corrupt);
        }
        Ok(Self {
            free: groups.iter().map(|g| u64::from(g.free)).sum(),
            layout,
            index,
            groups,
            bitmaps: BTreeMap::new(),
            fresh: BTreeSet::new(),
            released: Vec::new(),
            cursors: Self::cursors(&layout),
        })
    }

    fn cursors(layout: &Layout) -> [u64; 3] {
        let room = layout.blocks - layout.data_start;
        [
            layout.data_start + room / 8,
            layout.data_start,
            layout.data_start + room / 2,
        ]
    }

    fn write_bitmap(&mut self, disk: &mut impl Disk, group: u64, bitmap: &Bitmap) -> Result<(), FsError> {
        let block = bitmap.encode();
        let slot = self.groups[group as usize].replaced_by(&block, bitmap.free());
        disk.write(self.layout.bitmap_at(group, slot), &block)?;
        self.groups[group as usize] = slot;
        Ok(())
    }

    fn write_index(&mut self, disk: &mut impl Disk, changed: &BTreeSet<u64>) -> Result<(), FsError> {
        for &i in changed {
            let mut w = Writer::default();
            self.groups
                .iter()
                .skip((i * GROUPS_PER_INDEX) as usize)
                .take(GROUPS_PER_INDEX as usize)
                .for_each(|g| g.encode(&mut w));
            w.0.resize(BLOCK, 0);
            let slot = self.index[i as usize].replaced_by(&w.0, 0);
            disk.write(self.layout.index_at(i, slot), &w.0)?;
            self.index[i as usize] = slot;
        }
        Ok(())
    }

    fn bitmap(&mut self, disk: &mut impl Disk, group: u64) -> Result<&mut Bitmap, FsError> {
        if !self.bitmaps.contains_key(&group) {
            let slot = self.groups[group as usize];
            let block = checked(disk, self.layout.bitmap_at(group, slot), slot)?;
            let bitmap = Bitmap::decode(&block);
            if bitmap.free() != slot.free || !self.layout.unusable(group).all(|bit| bitmap.used(bit)) {
                return Err(FsError::Corrupt);
            }
            if self.bitmaps.len() >= CACHED_BITMAPS {
                self.bitmaps.retain(|_, b| b.dirty);
            }
            self.bitmaps.insert(group, bitmap);
        }
        self.bitmaps.get_mut(&group).ok_or(FsError::Corrupt)
    }

    pub const fn blocks(&self) -> u64 {
        self.layout.blocks
    }

    pub const fn data_start(&self) -> u64 {
        self.layout.data_start
    }

    pub const fn free(&self) -> u64 {
        self.free
    }

    pub fn reserve(&self) -> u64 {
        (self.layout.blocks / RESERVE_DIVISOR).clamp(RESERVE_FLOOR, RESERVE_LIMIT)
    }

    pub fn fresh(&self) -> usize {
        self.fresh.len()
    }

    pub fn has_released(&self) -> bool {
        !self.released.is_empty()
    }

    pub fn holds(&self, first: u64, count: u64) -> bool {
        first >= self.layout.data_start && first.checked_add(count).is_some_and(|end| end <= self.layout.blocks)
    }

    pub fn is_used(&mut self, disk: &mut impl Disk, block: u64) -> Result<bool, FsError> {
        self.bitmap(disk, block / GROUP_BLOCKS)
            .map(|b| b.used(block % GROUP_BLOCKS))
    }

    pub fn allocate(&mut self, disk: &mut impl Disk, area: Area, wanted: u64) -> Result<(u64, u64), FsError> {
        if self.free == 0 {
            return Err(FsError::NoSpace);
        }
        let start = self.cursors[area as usize];
        let (home, groups) = (start / GROUP_BLOCKS, self.layout.groups);
        for step in 0..=groups {
            let group = (home + step) % groups;
            let from = if step == 0 { start % GROUP_BLOCKS } else { 0 };
            if self
                .bitmaps
                .get(&group)
                .map_or(self.groups[group as usize].free, Bitmap::free)
                == 0
            {
                continue;
            }
            let bitmap = self.bitmap(disk, group)?;
            let Some(first) = bitmap.first_free(from) else {
                continue;
            };
            let end = (first + wanted).min(GROUP_BLOCKS);
            let got = (first..end).take_while(|&bit| !bitmap.used(bit)).count() as u64;
            (first..first + got).for_each(|bit| bitmap.set(bit, true));
            let block = group * GROUP_BLOCKS + first;
            self.fresh.extend(block..block + got);
            self.free -= got;
            self.cursors[area as usize] = (block + got) % self.layout.blocks;
            return Ok((block, got));
        }
        Err(FsError::NoSpace)
    }

    pub fn release(&mut self, disk: &mut impl Disk, first: u64, count: u64) -> Result<(), FsError> {
        if !self.holds(first, count) {
            return Err(FsError::Corrupt);
        }
        for block in first..first + count {
            match self.fresh.remove(&block) {
                true => self.clear(disk, block)?,
                false => self.released.push(block),
            }
        }
        Ok(())
    }

    fn clear(&mut self, disk: &mut impl Disk, block: u64) -> Result<(), FsError> {
        let bitmap = self.bitmap(disk, block / GROUP_BLOCKS)?;
        if !bitmap.used(block % GROUP_BLOCKS) {
            return Err(FsError::Corrupt);
        }
        bitmap.set(block % GROUP_BLOCKS, false);
        self.free += 1;
        Ok(())
    }

    pub fn commit(&mut self, disk: &mut impl Disk) -> Result<Vec<Slot>, FsError> {
        for block in core::mem::take(&mut self.released) {
            self.clear(disk, block)?;
        }
        self.fresh.clear();
        let mut bitmaps = core::mem::take(&mut self.bitmaps);
        let mut changed = BTreeSet::new();
        for (&group, bitmap) in bitmaps.iter_mut().filter(|(_, b)| b.dirty) {
            self.write_bitmap(disk, group, bitmap)?;
            bitmap.dirty = false;
            changed.insert(group / GROUPS_PER_INDEX);
        }
        self.bitmaps = bitmaps;
        self.write_index(disk, &changed)?;
        Ok(self.index.clone())
    }
}
