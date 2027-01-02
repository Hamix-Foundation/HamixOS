use alloc::vec;

use hxfs_volume::{BLOCK, Disk, DiskError};

pub const SECTOR: usize = 512;
pub const SECTORS_PER_BLOCK: u64 = (BLOCK / SECTOR) as u64;

pub fn read_sectors(disk: &mut impl Disk, sector: u64, out: &mut [u8]) -> Result<(), DiskError> {
    let skip = (sector % SECTORS_PER_BLOCK) as usize * SECTOR;
    let mut blocks = vec![0; (skip + out.len()).next_multiple_of(BLOCK)];
    disk.read(sector / SECTORS_PER_BLOCK, &mut blocks)?;
    out.copy_from_slice(&blocks[skip..skip + out.len()]);
    Ok(())
}

pub fn write_sectors(disk: &mut impl Disk, sector: u64, data: &[u8]) -> Result<(), DiskError> {
    let skip = (sector % SECTORS_PER_BLOCK) as usize * SECTOR;
    let first = sector / SECTORS_PER_BLOCK;
    let length = (skip + data.len()).next_multiple_of(BLOCK);
    if skip == 0 && length == data.len() {
        return disk.write(first, data);
    }
    let mut blocks = vec![0; length];
    disk.read(first, &mut blocks)?;
    blocks[skip..skip + data.len()].copy_from_slice(data);
    disk.write(first, &blocks)
}
