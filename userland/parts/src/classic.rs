use alloc::vec::Vec;

use crate::sectors::SECTOR;
use crate::{Kind, Part, PartError, Range};

pub const ENTRIES: usize = 4;
pub const CODE_BYTES: usize = 440;
const TABLE_AT: usize = 446;
const ENTRY: usize = 16;
const KIND_AT: usize = 4;
const START_AT: usize = 8;
const COUNT_AT: usize = 12;
const SIGNATURE: [u8; 2] = [0x55, 0xaa];
const BEYOND_CYLINDERS: [u8; 3] = [0xfe, 0xff, 0xff];
const ACTIVE: u8 = 0x80;
const EMPTY: u8 = 0;
const PROTECTIVE: u8 = 0xee;

pub type Sector = [u8; SECTOR];

const fn kind_of(code: u8) -> Kind {
    match code {
        0xef => Kind::Boot,
        0x7f => Kind::Volume,
        0x7e => Kind::Swap,
        0x07 => Kind::Windows,
        0x82 | 0x83 | 0x8e => Kind::Linux,
        0x05 | 0x0f | 0x85 => Kind::Extended,
        _ => Kind::Other,
    }
}

const fn code_of(kind: Kind) -> Option<u8> {
    match kind {
        Kind::Boot => Some(0xef),
        Kind::Volume => Some(0x7f),
        Kind::Swap => Some(0x7e),
        _ => None,
    }
}

fn word(entry: &[u8], at: usize) -> u64 {
    entry[at..].first_chunk().copied().map_or(0, u32::from_le_bytes).into()
}

fn entry(sector: &Sector, index: usize) -> &[u8] {
    &sector[TABLE_AT + index * ENTRY..][..ENTRY]
}

fn entry_mut(sector: &mut Sector, index: usize) -> &mut [u8] {
    &mut sector[TABLE_AT + index * ENTRY..][..ENTRY]
}

pub fn is_labelled(sector: &Sector) -> bool {
    let is_plausible = |index| matches!(entry(sector, index)[0], 0 | ACTIVE);
    sector[SECTOR - SIGNATURE.len()..] == SIGNATURE && (0..ENTRIES).all(is_plausible)
}

pub fn is_protective(sector: &Sector) -> bool {
    is_labelled(sector) && (0..ENTRIES).any(|index| entry(sector, index)[KIND_AT] == PROTECTIVE)
}

pub fn parts(sector: &Sector) -> Vec<Part> {
    let part = |index| {
        let entry = entry(sector, index);
        let range = Range {
            start: word(entry, START_AT),
            sectors: word(entry, COUNT_AT),
        };
        (entry[KIND_AT] != EMPTY && range.sectors > 0).then(|| Part {
            number: index as u32 + 1,
            kind: kind_of(entry[KIND_AT]),
            range,
        })
    };
    (0..ENTRIES).filter_map(part).collect()
}

fn fill(sector: &mut Sector, index: usize, code: u8, range: Range) -> Result<(), PartError> {
    let narrow = |value: u64| u32::try_from(value).map_err(|_| PartError::TooLarge);
    let (start, sectors) = (narrow(range.start)?, narrow(range.sectors)?);
    let entry = entry_mut(sector, index);
    entry[0] = 0;
    entry[1..KIND_AT].copy_from_slice(&BEYOND_CYLINDERS);
    entry[KIND_AT] = code;
    entry[KIND_AT + 1..START_AT].copy_from_slice(&BEYOND_CYLINDERS);
    entry[START_AT..COUNT_AT].copy_from_slice(&start.to_le_bytes());
    entry[COUNT_AT..].copy_from_slice(&sectors.to_le_bytes());
    Ok(())
}

pub fn add(sector: &mut Sector, kind: Kind, range: Range) -> Result<u32, PartError> {
    let code = code_of(kind).ok_or(PartError::NotFound)?;
    let index = (0..ENTRIES)
        .find(|&index| entry(sector, index)[KIND_AT] == EMPTY)
        .ok_or(PartError::Full)?;
    fill(sector, index, code, range)?;
    let is_first = (0..ENTRIES).all(|other| entry(sector, other)[0] != ACTIVE);
    if kind == Kind::Boot && is_first {
        entry_mut(sector, index)[0] = ACTIVE;
    }
    Ok(index as u32 + 1)
}

pub fn remove(sector: &mut Sector, number: u32) {
    if let Some(index) = (number as usize).checked_sub(1).filter(|&index| index < ENTRIES) {
        entry_mut(sector, index).fill(0);
    }
}

pub fn empty(disk_id: u32) -> Sector {
    let mut sector = [0; SECTOR];
    sector[CODE_BYTES..][..4].copy_from_slice(&disk_id.to_le_bytes());
    sector[SECTOR - SIGNATURE.len()..].copy_from_slice(&SIGNATURE);
    sector
}

pub fn protective(disk_sectors: u64) -> Sector {
    let mut sector = empty(0);
    let range = Range {
        start: 1,
        sectors: (disk_sectors - 1).min(u32::MAX.into()),
    };
    let _ = fill(&mut sector, 0, PROTECTIVE, range);
    entry_mut(&mut sector, 0)[1..KIND_AT].copy_from_slice(&[0, 2, 0]);
    sector
}
