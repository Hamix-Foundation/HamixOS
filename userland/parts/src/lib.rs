#![no_std]

extern crate alloc;

mod classic;
mod guid;
mod sectors;
mod sketch;
mod table;

use hxfs_volume::DiskError;

pub use guid::Guid;
pub use sectors::{SECTOR, SECTORS_PER_BLOCK, read_sectors, write_sectors};
pub use sketch::{ALIGNMENT, Sketch};
pub use table::Table;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scheme {
    Classic,
    Guid,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Boot,
    Volume,
    Swap,
    Windows,
    Linux,
    Extended,
    Other,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Range {
    pub start: u64,
    pub sectors: u64,
}

impl Range {
    pub const fn end(self) -> u64 {
        self.start.saturating_add(self.sectors)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Part {
    pub number: u32,
    pub kind: Kind,
    pub range: Range,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PartError {
    Disk(DiskError),
    Damaged,
    Full,
    Occupied,
    TooLarge,
    NotFound,
}

impl From<DiskError> for PartError {
    fn from(e: DiskError) -> Self {
        Self::Disk(e)
    }
}
