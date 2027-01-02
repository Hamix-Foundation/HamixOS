use alloc::vec;
use alloc::vec::Vec;

use hxfs_volume::{Disk, DiskError, crc32};

use crate::sectors::{SECTOR, read_sectors, write_sectors};
use crate::{Kind, Part, PartError, Range};

pub type Guid = [u8; 16];

const SIGNATURE: &[u8; 8] = b"EFI PART";
const REVISION: u32 = 0x0001_0000;
const HEADER: usize = 92;
const CHECKSUM_AT: usize = 16;
const PRIMARY_AT: u64 = 1;
const ENTRIES: u32 = 128;
const ENTRY: usize = 128;
const ENTRIES_MOST: u32 = 1024;
const ENTRY_MOST: usize = 4096;
const NAME_AT: usize = 56;

const fn guid(a: u32, b: u16, c: u16, d: [u8; 8]) -> Guid {
    let (a, b, c) = (a.to_le_bytes(), b.to_le_bytes(), c.to_le_bytes());
    [
        a[0], a[1], a[2], a[3], b[0], b[1], c[0], c[1], d[0], d[1], d[2], d[3], d[4], d[5], d[6], d[7],
    ]
}

const BOOT: Guid = guid(
    0xc12a_7328,
    0xf81f,
    0x11d2,
    [0xba, 0x4b, 0x00, 0xa0, 0xc9, 0x3e, 0xc9, 0x3b],
);
const VOLUME: Guid = guid(
    0x6878_6673,
    0x4d69,
    0x4872,
    [0x8a, 0x6f, 0x48, 0x61, 0x6d, 0x69, 0x78, 0x01],
);
const SWAP: Guid = guid(
    0x6878_7377,
    0x4d69,
    0x4872,
    [0x8a, 0x6f, 0x48, 0x61, 0x6d, 0x69, 0x78, 0x02],
);
const WINDOWS_DATA: Guid = guid(
    0xebd0_a0a2,
    0xb9e5,
    0x4433,
    [0x87, 0xc0, 0x68, 0xb6, 0xb7, 0x26, 0x99, 0xc7],
);
const WINDOWS_RESERVED: Guid = guid(
    0xe3c9_e316,
    0x0b5c,
    0x4db8,
    [0x81, 0x7d, 0xf9, 0x2d, 0xf0, 0x02, 0x15, 0xae],
);
const LINUX_DATA: Guid = guid(
    0x0fc6_3daf,
    0x8483,
    0x4772,
    [0x8e, 0x79, 0x3d, 0x69, 0xd8, 0x47, 0x7d, 0xe4],
);
const LINUX_SWAP: Guid = guid(
    0x0657_fd6d,
    0xa4ab,
    0x43c4,
    [0x84, 0xe5, 0x09, 0x33, 0xc8, 0x4b, 0x4f, 0x4f],
);

fn kind_of(code: &[u8]) -> Kind {
    let known = [
        (BOOT, Kind::Boot),
        (VOLUME, Kind::Volume),
        (SWAP, Kind::Swap),
        (WINDOWS_DATA, Kind::Windows),
        (WINDOWS_RESERVED, Kind::Windows),
        (LINUX_DATA, Kind::Linux),
        (LINUX_SWAP, Kind::Linux),
    ];
    let found = known.iter().find(|(guid, _)| guid == code);
    found.map_or(Kind::Other, |&(_, kind)| kind)
}

const fn code_of(kind: Kind) -> Option<(Guid, &'static str)> {
    match kind {
        Kind::Boot => Some((BOOT, "HamixOS boot")),
        Kind::Volume => Some((VOLUME, "HamixOS")),
        Kind::Swap => Some((SWAP, "HamixOS swap")),
        _ => None,
    }
}

fn word(bytes: &[u8], at: usize) -> u32 {
    bytes[at..].first_chunk().copied().map_or(0, u32::from_le_bytes)
}

fn long(bytes: &[u8], at: usize) -> u64 {
    bytes[at..].first_chunk().copied().map_or(0, u64::from_le_bytes)
}

#[derive(Clone, Debug)]
pub struct Header {
    other_at: u64,
    usable: Range,
    disk: Guid,
    entries_at: u64,
    count: u32,
    entry: usize,
}

#[derive(Clone, Debug)]
pub struct Entries {
    header: Header,
    bytes: Vec<u8>,
}

fn header(sector: &[u8; SECTOR], at: u64) -> Option<(Header, u32)> {
    let length = word(sector, 12) as usize;
    if &sector[..SIGNATURE.len()] != SIGNATURE || !(HEADER..=SECTOR).contains(&length) || long(sector, 24) != at {
        return None;
    }
    let mut sealed = Vec::from(&sector[..length]);
    sealed[CHECKSUM_AT..CHECKSUM_AT + 4].fill(0);
    if crc32(&sealed) != word(sector, CHECKSUM_AT) {
        return None;
    }
    let (first, last) = (long(sector, 40), long(sector, 48));
    let found = Header {
        other_at: long(sector, 32),
        usable: Range {
            start: first,
            sectors: last.checked_add(1)?.checked_sub(first)?,
        },
        disk: sector[56..].first_chunk().copied()?,
        entries_at: long(sector, 72),
        count: word(sector, 80),
        entry: word(sector, 84) as usize,
    };
    let is_sane = (ENTRY..=ENTRY_MOST).contains(&found.entry)
        && found.entry.is_multiple_of(ENTRY)
        && (1..=ENTRIES_MOST).contains(&found.count);
    is_sane.then_some((found, word(sector, 88)))
}

impl Entries {
    fn read_at(disk: &mut impl Disk, at: u64) -> Result<Option<Self>, DiskError> {
        let mut sector = [0; SECTOR];
        read_sectors(disk, at, &mut sector)?;
        let Some((header, checksum)) = header(&sector, at) else {
            return Ok(None);
        };
        let mut bytes = vec![0; header.count as usize * header.entry];
        let whole = bytes.len().next_multiple_of(SECTOR);
        bytes.resize(whole, 0);
        read_sectors(disk, header.entries_at, &mut bytes)?;
        let used = header.count as usize * header.entry;
        bytes.truncate(used);
        Ok((crc32(&bytes) == checksum).then_some(Self { header, bytes }))
    }

    pub fn read(disk: &mut impl Disk, disk_sectors: u64) -> Result<Option<Self>, PartError> {
        let found = Self::read_at(disk, PRIMARY_AT)?;
        let fits =
            |entries: &Self| entries.header.usable.end() <= disk_sectors && entries.header.other_at < disk_sectors;
        Ok(found.filter(fits))
    }

    pub fn empty(disk_sectors: u64, disk: Guid) -> Result<Self, PartError> {
        let table = u64::from(ENTRIES) * ENTRY as u64 / SECTOR as u64;
        let first = PRIMARY_AT + 1 + table;
        let last_at = disk_sectors.checked_sub(1).ok_or(PartError::Full)?;
        let end = last_at
            .checked_sub(table)
            .filter(|&end| end > first)
            .ok_or(PartError::Full)?;
        Ok(Self {
            header: Header {
                other_at: last_at,
                usable: Range {
                    start: first,
                    sectors: end - first,
                },
                disk,
                entries_at: PRIMARY_AT + 1,
                count: ENTRIES,
                entry: ENTRY,
            },
            bytes: vec![0; ENTRIES as usize * ENTRY],
        })
    }

    pub const fn usable(&self) -> Range {
        self.header.usable
    }

    pub fn parts(&self) -> Vec<Part> {
        let part = |(index, entry): (usize, &[u8])| {
            let (start, last) = (long(entry, 32), long(entry, 40));
            let sectors = last.checked_add(1)?.checked_sub(start)?;
            (entry[..16] != [0; 16]).then(|| Part {
                number: index as u32 + 1,
                kind: kind_of(&entry[..16]),
                range: Range { start, sectors },
            })
        };
        let entries = self.bytes.chunks_exact(self.header.entry);
        entries.enumerate().filter_map(part).collect()
    }

    pub fn add(&mut self, kind: Kind, range: Range, id: Guid) -> Result<u32, PartError> {
        let (code, name) = code_of(kind).ok_or(PartError::NotFound)?;
        let mut entries = self.bytes.chunks_exact_mut(self.header.entry).enumerate();
        let (index, entry) = entries.find(|(_, e)| e[..16] == [0; 16]).ok_or(PartError::Full)?;
        entry.fill(0);
        entry[..16].copy_from_slice(&code);
        entry[16..32].copy_from_slice(&id);
        entry[32..40].copy_from_slice(&range.start.to_le_bytes());
        entry[40..48].copy_from_slice(&(range.end() - 1).to_le_bytes());
        for (slot, unit) in entry[NAME_AT..ENTRY]
            .as_chunks_mut()
            .0
            .iter_mut()
            .zip(name.encode_utf16())
        {
            *slot = unit.to_le_bytes();
        }
        Ok(index as u32 + 1)
    }

    pub fn remove(&mut self, number: u32) {
        let index = (number as usize).checked_sub(1);
        if let Some(entry) = index.and_then(|index| self.bytes.chunks_exact_mut(self.header.entry).nth(index)) {
            entry.fill(0);
        }
    }

    fn sealed(&self, at: u64, other_at: u64, entries_at: u64) -> [u8; SECTOR] {
        let mut sector = [0; SECTOR];
        let usable = self.header.usable;
        sector[..SIGNATURE.len()].copy_from_slice(SIGNATURE);
        sector[8..12].copy_from_slice(&REVISION.to_le_bytes());
        sector[12..16].copy_from_slice(&(HEADER as u32).to_le_bytes());
        for (place, value) in [
            (24, at),
            (32, other_at),
            (40, usable.start),
            (48, usable.end() - 1),
            (72, entries_at),
        ] {
            sector[place..place + 8].copy_from_slice(&value.to_le_bytes());
        }
        sector[56..72].copy_from_slice(&self.header.disk);
        sector[80..84].copy_from_slice(&self.header.count.to_le_bytes());
        sector[84..88].copy_from_slice(&(self.header.entry as u32).to_le_bytes());
        sector[88..92].copy_from_slice(&crc32(&self.bytes).to_le_bytes());
        let checksum = crc32(&sector[..HEADER]);
        sector[CHECKSUM_AT..CHECKSUM_AT + 4].copy_from_slice(&checksum.to_le_bytes());
        sector
    }

    pub fn write(&self, disk: &mut impl Disk) -> Result<(), PartError> {
        let mut bytes = self.bytes.clone();
        bytes.resize(bytes.len().next_multiple_of(SECTOR), 0);
        let table = (bytes.len() / SECTOR) as u64;
        let spare_at = self.header.other_at;
        let spare_entries = spare_at
            .checked_sub(table)
            .filter(|&first| first >= self.header.usable.end())
            .ok_or(PartError::Damaged)?;
        write_sectors(disk, spare_entries, &bytes)?;
        write_sectors(disk, spare_at, &self.sealed(spare_at, PRIMARY_AT, spare_entries))?;
        disk.flush()?;
        write_sectors(disk, self.header.entries_at, &bytes)?;
        write_sectors(
            disk,
            PRIMARY_AT,
            &self.sealed(PRIMARY_AT, spare_at, self.header.entries_at),
        )?;
        disk.flush()?;
        Ok(())
    }
}
