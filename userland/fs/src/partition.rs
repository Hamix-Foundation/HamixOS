use alloc::vec::Vec;

use crate::checksum::crc32;
use crate::codec::Reader;
use crate::disk::{BLOCK, Disk, DiskError};

const SECTOR: usize = 512;
const SECTORS_PER_BLOCK: u64 = (BLOCK / SECTOR) as u64;
const SIGNATURE: &[u8; 8] = b"EFI PART";
const HEADER_MIN: usize = 92;
const CHECKSUM_AT: usize = 16;
const ENTRY_MIN: usize = 128;
const ENTRIES_MAX: usize = 1024;
const CLASSIC_TABLE_AT: usize = 446;
const CLASSIC_ENTRY: usize = 16;
const CLASSIC_ENTRIES: usize = 4;
const CLASSIC_SIGNATURE: [u8; 2] = [0x55, 0xaa];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Range {
    pub first: u64,
    pub blocks: u64,
}

struct Header {
    entries_at: u64,
    entries: usize,
    entry_bytes: usize,
    entries_checksum: u32,
}

fn header(sector: &[u8]) -> Option<Header> {
    let mut r = Reader(sector);
    if r.array().ok()? != *SIGNATURE {
        return None;
    }
    r.u32().ok()?;
    let length = r.u32().ok()? as usize;
    let checksum = r.u32().ok()?;
    let mut sealed = Vec::from(sector.get(..length).filter(|h| h.len() >= HEADER_MIN)?);
    sealed[CHECKSUM_AT..CHECKSUM_AT + 4].fill(0);
    if crc32(&sealed) != checksum {
        return None;
    }
    let mut r = Reader(&sector[72..]);
    let found = Header {
        entries_at: r.u64().ok()?,
        entries: r.u32().ok()? as usize,
        entry_bytes: r.u32().ok()? as usize,
        entries_checksum: r.u32().ok()?,
    };
    let sane = (ENTRY_MIN..=BLOCK).contains(&found.entry_bytes) && found.entries <= ENTRIES_MAX;
    sane.then_some(found)
}

fn usable(start: u64, sectors: u64, disk: &impl Disk) -> Option<Range> {
    let (first, blocks) = (start / SECTORS_PER_BLOCK, sectors / SECTORS_PER_BLOCK);
    let fits = first.checked_add(blocks)? <= disk.blocks();
    (start.is_multiple_of(SECTORS_PER_BLOCK) && blocks > 0 && fits).then_some(Range { first, blocks })
}

fn classic(sector: &[u8], disk: &impl Disk) -> Vec<Range> {
    if sector[SECTOR - CLASSIC_SIGNATURE.len()..] != CLASSIC_SIGNATURE {
        return Vec::new();
    }
    let range = |entry: &[u8; CLASSIC_ENTRY]| {
        let mut r = Reader(&entry[8..]);
        let (start, sectors) = (r.u32().ok()?, r.u32().ok()?);
        (entry[4] != 0 && start != 0)
            .then(|| usable(start.into(), sectors.into(), disk))
            .flatten()
    };
    let table = &sector[CLASSIC_TABLE_AT..CLASSIC_TABLE_AT + CLASSIC_ENTRIES * CLASSIC_ENTRY];
    table.as_chunks().0.iter().filter_map(range).collect()
}

pub fn partitions(disk: &mut impl Disk) -> Result<Vec<Range>, DiskError> {
    let mut first = alloc::vec![0; BLOCK];
    disk.read(0, &mut first)?;
    let Some(h) = header(&first[SECTOR..2 * SECTOR]) else {
        return Ok(classic(&first[..SECTOR], disk));
    };
    let length = h.entries * h.entry_bytes;
    let skip = (h.entries_at % SECTORS_PER_BLOCK) as usize * SECTOR;
    let mut table = alloc::vec![0; (skip + length).next_multiple_of(BLOCK)];
    disk.read(h.entries_at / SECTORS_PER_BLOCK, &mut table)?;
    let table = &table[skip..skip + length];
    if crc32(table) != h.entries_checksum {
        return Ok(Vec::new());
    }
    let range = |entry: &[u8]| {
        let (kind, rest) = entry.split_at(16);
        let mut r = Reader(&rest[16..]);
        let (start, end) = (r.u64().ok()?, r.u64().ok()?.checked_add(1)?);
        let sectors = end.checked_sub(start)?;
        (kind != [0; 16]).then(|| usable(start, sectors, disk)).flatten()
    };
    Ok(table.chunks_exact(h.entry_bytes).filter_map(range).collect())
}
