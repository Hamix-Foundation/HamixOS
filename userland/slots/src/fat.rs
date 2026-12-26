use alloc::vec;
use alloc::vec::Vec;

use hxfs_volume::{BLOCK, Disk, DiskError};

pub const SECTOR: usize = 512;
const SECTORS_PER_BLOCK: u64 = (BLOCK / SECTOR) as u64;
const SIGNATURE: [u8; 2] = [0x55, 0xaa];
const ENTRY: usize = 32;
const SHORT_NAME: usize = 11;
const STEM: usize = 8;
const ATTRIBUTES: usize = 11;
const DIRECTORY: u8 = 0x10;
const LABEL: u8 = 0x08;
const DELETED: u8 = 0xe5;
const CLUSTER_MASK: u32 = 0x0fff_ffff;
const FIRST_CLUSTER: u32 = 2;
const LAST_CLUSTERS: u32 = 0x0fff_fff7;
const FAT_WORD: usize = 4;
const CHAIN_MAX: usize = 1 << 20;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FatError {
    Disk(DiskError),
    NotFat,
    NotFound,
    Damaged,
    OutOfRange,
}

impl From<DiskError> for FatError {
    fn from(e: DiskError) -> Self {
        Self::Disk(e)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Extent {
    sector: u64,
    sectors: u64,
}

#[derive(Clone, Debug)]
pub struct File {
    pub size: u64,
    extents: Vec<Extent>,
}

#[derive(Clone, Copy)]
struct Found {
    cluster: u32,
    size: u32,
    is_directory: bool,
}

pub struct Fat<D> {
    disk: D,
    table: u64,
    data: u64,
    cluster_sectors: u64,
    clusters: u32,
    root: u32,
}

fn half(bytes: &[u8], at: usize) -> u32 {
    u16::from_le_bytes([bytes[at], bytes[at + 1]]).into()
}

fn word(bytes: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]])
}

pub fn read_sectors(disk: &mut impl Disk, sector: u64, out: &mut [u8]) -> Result<(), DiskError> {
    let skip = (sector % SECTORS_PER_BLOCK) as usize * SECTOR;
    let mut blocks = vec![0; (skip + out.len()).next_multiple_of(BLOCK)];
    disk.read(sector / SECTORS_PER_BLOCK, &mut blocks)?;
    out.copy_from_slice(&blocks[skip..skip + out.len()]);
    Ok(())
}

fn write_bytes(disk: &mut impl Disk, at: u64, data: &[u8]) -> Result<(), DiskError> {
    let skip = (at % BLOCK as u64) as usize;
    let first = at / BLOCK as u64;
    let mut blocks = vec![0; (skip + data.len()).next_multiple_of(BLOCK)];
    if skip != 0 || !data.len().is_multiple_of(BLOCK) {
        disk.read(first, &mut blocks)?;
    }
    blocks[skip..skip + data.len()].copy_from_slice(data);
    disk.write(first, &blocks)
}

fn short_name(name: &str) -> Option<[u8; SHORT_NAME]> {
    let (stem, extension) = name.split_once('.').unwrap_or((name, ""));
    let fits = !stem.is_empty() && stem.len() <= STEM && extension.len() <= SHORT_NAME - STEM;
    fits.then(|| {
        let mut short = [b' '; SHORT_NAME];
        short[..stem.len()].copy_from_slice(stem.as_bytes());
        short[STEM..STEM + extension.len()].copy_from_slice(extension.as_bytes());
        short.make_ascii_uppercase();
        short
    })
}

impl<D: Disk> Fat<D> {
    pub fn open(mut disk: D, first_sector: u64) -> Result<Self, FatError> {
        let mut boot = [0; SECTOR];
        read_sectors(&mut disk, first_sector, &mut boot)?;
        let cluster_sectors = u64::from(boot[13]);
        let (reserved, tables) = (u64::from(half(&boot, 14)), u64::from(boot[16]));
        let (sectors, table_sectors) = (u64::from(word(&boot, 32)), u64::from(word(&boot, 36)));
        let is_fat32 = boot[SECTOR - SIGNATURE.len()..] == SIGNATURE
            && half(&boot, 11) as usize == SECTOR
            && cluster_sectors.is_power_of_two()
            && half(&boot, 17) == 0
            && half(&boot, 22) == 0
            && reserved != 0
            && tables != 0
            && table_sectors != 0;
        let before_data = reserved + tables * table_sectors;
        if !is_fat32 || before_data >= sectors {
            return Err(FatError::NotFat);
        }
        let held = table_sectors * (SECTOR / FAT_WORD) as u64;
        let clusters = ((sectors - before_data) / cluster_sectors + u64::from(FIRST_CLUSTER)).min(held);
        let end = first_sector.checked_add(sectors).ok_or(FatError::NotFat)?;
        if end > disk.blocks().saturating_mul(SECTORS_PER_BLOCK) {
            return Err(FatError::NotFat);
        }
        Ok(Self {
            disk,
            table: first_sector + reserved,
            data: first_sector + before_data,
            cluster_sectors,
            clusters: u32::try_from(clusters).map_err(|_| FatError::NotFat)?,
            root: word(&boot, 44),
        })
    }

    fn sector_of(&self, cluster: u32) -> Result<u64, FatError> {
        match (FIRST_CLUSTER..self.clusters).contains(&cluster) {
            true => Ok(self.data + u64::from(cluster - FIRST_CLUSTER) * self.cluster_sectors),
            false => Err(FatError::Damaged),
        }
    }

    fn chain(&mut self, first: u32) -> Result<Vec<Extent>, FatError> {
        let mut extents: Vec<Extent> = Vec::new();
        let mut table = [0; SECTOR];
        let mut loaded = None;
        let mut cluster = first;
        for _ in 0..CHAIN_MAX {
            let sector = self.sector_of(cluster)?;
            match extents.last_mut().filter(|last| last.sector + last.sectors == sector) {
                Some(last) => last.sectors += self.cluster_sectors,
                None => extents.push(Extent {
                    sector,
                    sectors: self.cluster_sectors,
                }),
            }
            let at = cluster as usize * FAT_WORD;
            let wanted = self.table + (at / SECTOR) as u64;
            if loaded != Some(wanted) {
                read_sectors(&mut self.disk, wanted, &mut table)?;
                loaded = Some(wanted);
            }
            cluster = word(&table, at % SECTOR) & CLUSTER_MASK;
            if cluster > LAST_CLUSTERS {
                return Ok(extents);
            }
        }
        Err(FatError::Damaged)
    }

    fn lookup(&mut self, directory: u32, name: &str) -> Result<Found, FatError> {
        let wanted = short_name(name).ok_or(FatError::NotFound)?;
        for extent in self.chain(directory)? {
            let mut sector = [0; SECTOR];
            for at in extent.sector..extent.sector + extent.sectors {
                read_sectors(&mut self.disk, at, &mut sector)?;
                for entry in sector.as_chunks::<ENTRY>().0 {
                    match entry[0] {
                        0 => return Err(FatError::NotFound),
                        DELETED => continue,
                        _ if entry[ATTRIBUTES] & LABEL != 0 || entry[..SHORT_NAME] != wanted => continue,
                        _ => {}
                    }
                    return Ok(Found {
                        cluster: half(entry, 20) << 16 | half(entry, 26),
                        size: word(entry, 28),
                        is_directory: entry[ATTRIBUTES] & DIRECTORY != 0,
                    });
                }
            }
        }
        Err(FatError::NotFound)
    }

    pub fn file(&mut self, path: &str) -> Result<File, FatError> {
        let mut found = Found {
            cluster: self.root,
            size: 0,
            is_directory: true,
        };
        for name in path.split('/').filter(|name| !name.is_empty()) {
            if !found.is_directory {
                return Err(FatError::NotFound);
            }
            found = self.lookup(found.cluster, name)?;
        }
        if found.is_directory || found.size == 0 {
            return Err(FatError::NotFound);
        }
        let extents = self.chain(found.cluster)?;
        let held: u64 = extents.iter().map(|e| e.sectors * SECTOR as u64).sum();
        let size = u64::from(found.size);
        (size <= held)
            .then_some(File { size, extents })
            .ok_or(FatError::Damaged)
    }

    fn pieces(file: &File, offset: u64, length: usize) -> Result<Vec<(u64, usize)>, FatError> {
        let end = offset.checked_add(length as u64).filter(|&end| end <= file.size);
        end.ok_or(FatError::OutOfRange)?;
        let (mut skip, mut left) = (offset, length as u64);
        let mut pieces = Vec::new();
        for extent in &file.extents {
            let bytes = extent.sectors * SECTOR as u64;
            if skip >= bytes {
                skip -= bytes;
                continue;
            }
            let count = (bytes - skip).min(left);
            if count == 0 {
                break;
            }
            pieces.push((extent.sector * SECTOR as u64 + skip, count as usize));
            (skip, left) = (0, left - count);
        }
        Ok(pieces)
    }

    pub fn read(&mut self, file: &File, offset: u64, out: &mut [u8]) -> Result<(), FatError> {
        let mut rest = out;
        for (at, count) in Self::pieces(file, offset, rest.len())? {
            let (now, later) = rest.split_at_mut(count);
            let skip = (at % SECTOR as u64) as usize;
            let mut sectors = vec![0; (skip + count).next_multiple_of(SECTOR)];
            read_sectors(&mut self.disk, at / SECTOR as u64, &mut sectors)?;
            now.copy_from_slice(&sectors[skip..skip + count]);
            rest = later;
        }
        Ok(())
    }

    pub fn write(&mut self, file: &File, offset: u64, data: &[u8]) -> Result<(), FatError> {
        let mut rest = data;
        for (at, count) in Self::pieces(file, offset, data.len())? {
            let (now, later) = rest.split_at(count);
            write_bytes(&mut self.disk, at, now)?;
            rest = later;
        }
        Ok(())
    }

    pub fn flush(&mut self) -> Result<(), FatError> {
        self.disk.flush().map_err(FatError::Disk)
    }

    pub fn into_disk(self) -> D {
        self.disk
    }
}
