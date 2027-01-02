use std::ffi::c_int;

use hxfs_volume::{BLOCK, Disk, DiskError};
use hxinstall_plan::{DiskState, FoundDisk};
use hxparts::{PartError, Range, SECTORS_PER_BLOCK, Table};
use hxposix::setup::{self, Target};

#[derive(Clone)]
pub struct Drive {
    number: c_int,
    first: u64,
    blocks: u64,
}

impl Drive {
    pub fn whole(number: c_int, target: &Target) -> Self {
        Self {
            number,
            first: 0,
            blocks: target.blocks,
        }
    }

    pub fn part(&self, range: Range) -> Self {
        Self {
            number: self.number,
            first: range.start / SECTORS_PER_BLOCK,
            blocks: range.sectors / SECTORS_PER_BLOCK,
        }
    }

    fn place(&self, first: u64, bytes: usize) -> Result<u64, DiskError> {
        first
            .checked_add((bytes / BLOCK) as u64)
            .filter(|&end| end <= self.blocks)
            .map(|_| self.first + first)
            .ok_or(DiskError::OutOfRange)
    }

    pub fn clear(&mut self, first: u64, blocks: u64) -> Result<(), DiskError> {
        let zeros = vec![0; BLOCK];
        (first..(first + blocks).min(self.blocks)).try_for_each(|at| self.write(at, &zeros))
    }
}

impl Disk for Drive {
    fn blocks(&self) -> u64 {
        self.blocks
    }

    fn read(&mut self, first: u64, out: &mut [u8]) -> Result<(), DiskError> {
        setup::read(self.number, self.place(first, out.len())?, out).map_err(|_| DiskError::Io)
    }

    fn write(&mut self, first: u64, data: &[u8]) -> Result<(), DiskError> {
        setup::write(self.number, self.place(first, data.len())?, data).map_err(|_| DiskError::Io)
    }

    fn flush(&mut self) -> Result<(), DiskError> {
        setup::flush(self.number).map_err(|_| DiskError::Io)
    }
}

pub fn look(number: c_int) -> hxposix::Result<FoundDisk> {
    let target = setup::target(number)?;
    let table = Table::read(&mut Drive::whole(number, &target));
    let state = match &table {
        _ if target.is_medium != 0 => DiskState::Medium,
        _ if target.read_only != 0 => DiskState::ReadOnly,
        Ok(Some(table)) => DiskState::Labelled(table.scheme()),
        Ok(None) => DiskState::Empty,
        Err(PartError::Disk(_)) => return Err(hxposix::EIO),
        Err(_) => DiskState::Damaged,
    };
    Ok(FoundDisk {
        number: number as u32,
        sectors: target.blocks * SECTORS_PER_BLOCK,
        state,
        sketch: table.ok().flatten().map(|table| table.sketch()),
    })
}
