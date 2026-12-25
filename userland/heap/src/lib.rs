#![no_std]

mod cache;
mod class;
mod directory;
mod heap;
mod random;

pub use cache::{Cache, MAGAZINE};
pub use class::{CLASSES, MAX_SMALL, class_for, class_size, magazine_limit};
pub use directory::{Directory, Misuse, Retired};
pub use heap::{Backing, Block, Heap, Regions, maps_bytes, records_bytes};

pub const PAGE_SIZE: usize = 4096;
