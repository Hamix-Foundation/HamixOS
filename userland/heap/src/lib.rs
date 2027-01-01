#![no_std]

extern crate alloc;

mod cache;
mod class;
mod directory;
mod heap;
mod random;
mod spans;

pub use cache::{Cache, MAGAZINE};
pub use class::{CLASSES, MAX_SMALL, class_for, class_size, magazine_limit};
pub use directory::{Directory, Misuse, Retired};
pub use heap::{Backing, Block, Heap, Regions, maps_bytes, records_bytes};
pub use spans::Spans;

pub const PAGE_SIZE: usize = 4096;
