use alloc::collections::BTreeMap;
use alloc::string::{String, ToString};
use alloc::vec;
use alloc::vec::Vec;

use hxfs_volume::{BLOCK, Disk};
use hxparts::{Range, SECTOR, write_sectors};

use crate::fat::{FatError, short_name};

const LEAST_CLUSTERS: u64 = 66_000;
const LARGEST_CLUSTER: u64 = 8;
const RESERVED: u64 = 32;
const TABLES: u64 = 2;
const FIRST_CLUSTER: u32 = 2;
const LAST: u32 = 0x0fff_ffff;
const MEDIA: u32 = 0x0fff_fff8;
const ENTRY: usize = 32;
const DIRECTORY: u8 = 0x10;
const ARCHIVE: u8 = 0x20;
const LABEL: u8 = 0x08;
const OLDEST_DATE: [u8; 2] = [0x21, 0];
const VOLUME_NAME: &[u8; 11] = b"HAMIXOS    ";
const INFO_SECTOR: u64 = 1;
const BACKUP_SECTOR: u64 = 6;
const PIECE: usize = 64 * BLOCK;

pub struct Item<'a> {
    pub path: &'a str,
    pub data: &'a [u8],
    pub size: u64,
}

#[derive(Clone, Copy)]
struct Shape {
    cluster: u64,
    clusters: u64,
    table: u64,
    reserved: u64,
}

impl Shape {
    fn of(sectors: u64, cluster: u64) -> Self {
        let bound = sectors / cluster + u64::from(FIRST_CLUSTER);
        let table = (bound * 4).div_ceil(SECTOR as u64);
        let before = (RESERVED + TABLES * table).next_multiple_of(LARGEST_CLUSTER);
        Self {
            cluster,
            clusters: sectors.saturating_sub(before) / cluster,
            table,
            reserved: before - TABLES * table,
        }
    }

    fn fitting(sectors: u64) -> Option<Self> {
        let mut cluster = LARGEST_CLUSTER;
        loop {
            let shape = Self::of(sectors, cluster);
            if shape.clusters >= LEAST_CLUSTERS {
                return Some(shape);
            }
            cluster = (cluster > 1).then_some(cluster / 2)?;
        }
    }

    const fn data(&self) -> u64 {
        self.reserved + TABLES * self.table
    }

    const fn bytes(&self) -> u64 {
        self.cluster * SECTOR as u64
    }

    const fn sector_of(&self, cluster: u32) -> u64 {
        self.data() + (cluster - FIRST_CLUSTER) as u64 * self.cluster
    }
}

struct Child {
    name: [u8; 11],
    cluster: u32,
    size: u32,
    is_directory: bool,
}

struct Chains {
    table: Vec<u32>,
    clusters: u64,
}

impl Chains {
    fn take(&mut self, count: u64) -> Result<u32, FatError> {
        let first = self.table.len() as u64;
        let end = first + count.max(1);
        if end > self.clusters + u64::from(FIRST_CLUSTER) {
            return Err(FatError::OutOfRange);
        }
        self.table.extend((first + 1..end).map(|next| next as u32));
        self.table.push(LAST);
        Ok(first as u32)
    }
}

pub fn least_sectors(items: &[Item]) -> u64 {
    let shape = |cluster: u64| {
        let files = items.iter().map(|item| item.size.div_ceil(cluster * SECTOR as u64));
        let needed = files.sum::<u64>() + 64;
        let clusters = needed.max(LEAST_CLUSTERS + 64);
        let tables = TABLES * ((clusters + 2) * 4).div_ceil(SECTOR as u64);
        RESERVED + LARGEST_CLUSTER + tables * 2 + clusters * cluster
    };
    shape(1)
}

fn parent_of(path: &str) -> (&str, &str) {
    path.rsplit_once('/').unwrap_or(("", path))
}

fn entry(name: &[u8; 11], attributes: u8, cluster: u32, size: u32) -> [u8; ENTRY] {
    let mut entry = [0; ENTRY];
    entry[..11].copy_from_slice(name);
    entry[11] = attributes;
    entry[16..18].copy_from_slice(&OLDEST_DATE);
    entry[18..20].copy_from_slice(&OLDEST_DATE);
    entry[20..22].copy_from_slice(&((cluster >> 16) as u16).to_le_bytes());
    entry[24..26].copy_from_slice(&OLDEST_DATE);
    entry[26..28].copy_from_slice(&(cluster as u16).to_le_bytes());
    entry[28..].copy_from_slice(&size.to_le_bytes());
    entry
}

fn boot_sector(shape: &Shape, range: Range, id: u32) -> [u8; SECTOR] {
    let mut sector = [0; SECTOR];
    let mut put = |at: usize, bytes: &[u8]| sector[at..at + bytes.len()].copy_from_slice(bytes);
    put(0, &[0xeb, 0x58, 0x90]);
    put(3, b"HAMIXOS ");
    put(11, &(SECTOR as u16).to_le_bytes());
    put(13, &[shape.cluster as u8]);
    put(14, &(shape.reserved as u16).to_le_bytes());
    put(16, &[TABLES as u8]);
    put(21, &[0xf8]);
    put(24, &63_u16.to_le_bytes());
    put(26, &255_u16.to_le_bytes());
    put(28, &(u32::try_from(range.start).unwrap_or(0)).to_le_bytes());
    put(32, &(range.sectors as u32).to_le_bytes());
    put(36, &(shape.table as u32).to_le_bytes());
    put(44, &FIRST_CLUSTER.to_le_bytes());
    put(48, &(INFO_SECTOR as u16).to_le_bytes());
    put(50, &(BACKUP_SECTOR as u16).to_le_bytes());
    put(64, &[0x80, 0, 0x29]);
    put(67, &id.to_le_bytes());
    put(71, VOLUME_NAME);
    put(82, b"FAT32   ");
    put(510, &[0x55, 0xaa]);
    sector
}

fn info_sector(free: u32, next: u32) -> [u8; SECTOR] {
    let mut sector = [0; SECTOR];
    sector[..4].copy_from_slice(b"RRaA");
    sector[484..488].copy_from_slice(b"rrAa");
    sector[488..492].copy_from_slice(&free.to_le_bytes());
    sector[492..496].copy_from_slice(&next.to_le_bytes());
    sector[510..].copy_from_slice(&[0x55, 0xaa]);
    sector
}

fn write_padded(disk: &mut impl Disk, mut sector: u64, data: &[u8], size: u64) -> Result<(), FatError> {
    let mut piece = vec![0; PIECE];
    let mut done = 0;
    while done < size {
        let count = (size - done).min(PIECE as u64) as usize;
        let rest = data.get(done as usize..).unwrap_or_default();
        let given = rest.len().min(count);
        piece[..given].copy_from_slice(&rest[..given]);
        piece[given..].fill(0);
        let whole = count.next_multiple_of(SECTOR);
        write_sectors(disk, sector, &piece[..whole])?;
        sector += (whole / SECTOR) as u64;
        done += count as u64;
    }
    Ok(())
}

pub fn format(disk: &mut impl Disk, range: Range, id: u32, items: &[Item]) -> Result<(), FatError> {
    if u32::try_from(range.sectors).is_err() {
        return Err(FatError::OutOfRange);
    }
    let shape = Shape::fitting(range.sectors).ok_or(FatError::OutOfRange)?;
    let mut chains = Chains {
        table: vec![MEDIA, LAST],
        clusters: shape.clusters,
    };
    let mut directories: BTreeMap<String, (u32, Vec<Child>)> = BTreeMap::new();
    let root = chains.take(1)?;
    directories.insert(String::new(), (root, Vec::new()));
    for item in items {
        let (parent, _) = parent_of(item.path);
        let mut at = 0;
        while at < parent.len() {
            let end = parent[at..].find('/').map_or(parent.len(), |found| at + found);
            let path = &parent[..end];
            at = end + 1;
            if directories.contains_key(path) {
                continue;
            }
            let cluster = chains.take(1)?;
            let (above, name) = parent_of(path);
            let child = Child {
                name: short_name(name).ok_or(FatError::NotFound)?,
                cluster,
                size: 0,
                is_directory: true,
            };
            directories.get_mut(above).ok_or(FatError::NotFound)?.1.push(child);
            directories.insert(path.to_string(), (cluster, Vec::new()));
        }
    }
    let mut placed = Vec::with_capacity(items.len());
    for item in items {
        if item.data.len() as u64 > item.size {
            return Err(FatError::OutOfRange);
        }
        let (parent, name) = parent_of(item.path);
        let cluster = chains.take(item.size.div_ceil(shape.bytes()))?;
        placed.push((cluster, item));
        let child = Child {
            name: short_name(name).ok_or(FatError::NotFound)?,
            cluster,
            size: u32::try_from(item.size).map_err(|_| FatError::OutOfRange)?,
            is_directory: false,
        };
        directories.get_mut(parent).ok_or(FatError::NotFound)?.1.push(child);
    }

    write_padded(disk, range.start, &[], shape.data() * SECTOR as u64)?;
    for (cluster, item) in placed {
        write_padded(disk, range.start + shape.sector_of(cluster), item.data, item.size)?;
    }
    for (path, (cluster, children)) in &directories {
        let mut bytes = Vec::new();
        if path.is_empty() {
            bytes.extend(entry(VOLUME_NAME, LABEL, 0, 0));
        } else {
            let above = directories.get(parent_of(path).0).map_or(root, |&(cluster, _)| cluster);
            let above = if above == root { 0 } else { above };
            bytes.extend(entry(b".          ", DIRECTORY, *cluster, 0));
            bytes.extend(entry(b"..         ", DIRECTORY, above, 0));
        }
        for child in children {
            let attributes = if child.is_directory { DIRECTORY } else { ARCHIVE };
            bytes.extend(entry(&child.name, attributes, child.cluster, child.size));
        }
        if bytes.len() as u64 > shape.bytes() {
            return Err(FatError::OutOfRange);
        }
        write_padded(disk, range.start + shape.sector_of(*cluster), &bytes, shape.bytes())?;
    }
    let free = (shape.clusters + u64::from(FIRST_CLUSTER)) as u32 - chains.table.len() as u32;
    let next = chains.table.len() as u32;
    let table: Vec<u8> = chains.table.iter().flat_map(|link| link.to_le_bytes()).collect();
    for copy in 0..TABLES {
        let at = range.start + shape.reserved + copy * shape.table;
        write_padded(disk, at, &table, table.len() as u64)?;
    }
    disk.flush()?;
    for at in [BACKUP_SECTOR, 0] {
        write_sectors(disk, range.start + at + INFO_SECTOR, &info_sector(free, next))?;
        write_sectors(disk, range.start + at, &boot_sector(&shape, range, id))?;
    }
    disk.flush()?;
    Ok(())
}
