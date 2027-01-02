#![no_std]

extern crate alloc;

pub mod fat;
pub mod format;
pub mod slots;

pub use slots::{Part, Slot, SlotError, Slots};
