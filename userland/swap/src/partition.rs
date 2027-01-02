use crate::store::{BLOCK, Disk, DiskError};

const SECTOR: usize = 512;
const SECTORS_PER_BLOCK: u64 = (BLOCK / SECTOR) as u64;
const TABLE_AT: usize = 446;
const ENTRY: usize = 16;
const ENTRIES: usize = 4;
const SIGNATURE: [u8; 2] = [0x55, 0xaa];
const KIND_AT: usize = 4;
const START_AT: usize = 8;
const COUNT_AT: usize = 12;
const KIND_VOLUME: u8 = 0x7f;
const KIND_SWAP: u8 = 0x7e;
const BEYOND_CYLINDERS: [u8; 3] = [0xfe, 0xff, 0xff];
const ALIGNMENT: u64 = 256;
pub const MAGIC: &[u8; 16] = b"HamixOS swap 1\r\n";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Area {
    pub first: u64,
    pub blocks: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CreateError {
    Exists,
    NotOurDisk,
    NoRoom,
    Disk,
}

impl From<DiskError> for CreateError {
    fn from(_: DiskError) -> Self {
        Self::Disk
    }
}

#[derive(Clone, Copy)]
struct Entry {
    kind: u8,
    start: u64,
    sectors: u64,
}

fn field(entry: &[u8], at: usize) -> u64 {
    entry[at..].first_chunk().copied().map_or(0, u32::from_le_bytes).into()
}

fn table(sector: &[u8; BLOCK]) -> Option<[Entry; ENTRIES]> {
    (sector[SECTOR - SIGNATURE.len()..SECTOR] == SIGNATURE).then(|| {
        core::array::from_fn(|i| {
            let entry = &sector[TABLE_AT + i * ENTRY..][..ENTRY];
            Entry {
                kind: entry[KIND_AT],
                start: field(entry, START_AT),
                sectors: field(entry, COUNT_AT),
            }
        })
    })
}

fn area(entry: &Entry, disk_blocks: u64) -> Option<Area> {
    let area = Area {
        first: entry.start / SECTORS_PER_BLOCK,
        blocks: entry.sectors / SECTORS_PER_BLOCK,
    };
    let fits = area.first + area.blocks <= disk_blocks;
    (entry.start.is_multiple_of(SECTORS_PER_BLOCK) && area.first != 0 && area.blocks > 1 && fits).then_some(area)
}

pub fn find(disk: &mut impl Disk) -> Result<Option<Area>, DiskError> {
    let mut block = [0; BLOCK];
    disk.read(0, &mut block)?;
    let blocks = disk.blocks();
    let Some(found) = table(&block)
        .and_then(|entries| entries.into_iter().find(|entry| entry.kind == KIND_SWAP))
        .and_then(|entry| area(&entry, blocks))
    else {
        return Ok(None);
    };
    disk.read(found.first, &mut block)?;
    Ok(block.starts_with(MAGIC).then_some(found))
}

struct Vacancy {
    sector: [u8; BLOCK],
    entry: usize,
    first: u64,
    blocks: u64,
}

fn vacancy(disk: &mut impl Disk) -> Result<Vacancy, CreateError> {
    let mut sector = [0; BLOCK];
    disk.read(0, &mut sector)?;
    let entries = table(&sector).ok_or(CreateError::NotOurDisk)?;
    if !entries.iter().any(|entry| entry.kind == KIND_VOLUME) {
        return Err(CreateError::NotOurDisk);
    }
    if entries.iter().any(|entry| entry.kind == KIND_SWAP) {
        return Err(CreateError::Exists);
    }
    let entry = entries
        .iter()
        .position(|entry| entry.kind == 0)
        .ok_or(CreateError::NoRoom)?;
    let end = entries.iter().filter(|entry| entry.kind != 0);
    let end = end.map(|entry| entry.start + entry.sectors).max().unwrap_or(0);
    let first = end.div_ceil(SECTORS_PER_BLOCK).next_multiple_of(ALIGNMENT);
    let addressable = u64::from(u32::MAX) / SECTORS_PER_BLOCK;
    Ok(Vacancy {
        sector,
        entry,
        first,
        blocks: disk.blocks().min(addressable).saturating_sub(first),
    })
}

pub fn room(disk: &mut impl Disk) -> Result<u64, CreateError> {
    vacancy(disk).map(|vacancy| vacancy.blocks)
}

pub fn create(disk: &mut impl Disk, blocks: u64) -> Result<Area, CreateError> {
    let vacancy = vacancy(disk)?;
    if blocks < 2 || blocks > vacancy.blocks {
        return Err(CreateError::NoRoom);
    }
    let (mut sector, first) = (vacancy.sector, vacancy.first);
    let mut header = [0; BLOCK];
    header[..MAGIC.len()].copy_from_slice(MAGIC);
    disk.write(first, &header)?;
    disk.flush()?;
    let entry = &mut sector[TABLE_AT + vacancy.entry * ENTRY..][..ENTRY];
    entry[1..KIND_AT].copy_from_slice(&BEYOND_CYLINDERS);
    entry[KIND_AT] = KIND_SWAP;
    entry[KIND_AT + 1..START_AT].copy_from_slice(&BEYOND_CYLINDERS);
    entry[START_AT..COUNT_AT].copy_from_slice(&((first * SECTORS_PER_BLOCK) as u32).to_le_bytes());
    entry[COUNT_AT..].copy_from_slice(&((blocks * SECTORS_PER_BLOCK) as u32).to_le_bytes());
    disk.write(0, &sector)?;
    disk.flush()?;
    Ok(Area { first, blocks })
}
