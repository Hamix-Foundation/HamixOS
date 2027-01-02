#![no_std]

extern crate alloc;

mod check;
mod checksum;
mod codec;
mod disk;
mod hash;
mod inode;
pub mod partition;
mod space;
mod store;
mod superblock;
mod volume;

pub use check::Report;
pub use checksum::{assume_accelerated, crc32, is_accelerated};
pub use disk::{BLOCK, Disk, DiskError};
pub use inode::{Inode, Kind, Owner, Time};
pub use space::MINIMUM_BLOCKS;
pub use superblock::{Identity, LABEL_BYTES, probe};
pub use volume::{Entry, NAME_LIMIT, ROOT, TARGET_LIMIT, Usage, Volume};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FsError {
    NotFound,
    Exists,
    NotDirectory,
    IsDirectory,
    NotEmpty,
    NoSpace,
    NameTooLong,
    TooLarge,
    Invalid,
    NotPermitted,
    ReadOnly,
    Corrupt,
    NotVolume,
    TooSmall,
    Disk(DiskError),
}

impl From<DiskError> for FsError {
    fn from(e: DiskError) -> Self {
        Self::Disk(e)
    }
}
