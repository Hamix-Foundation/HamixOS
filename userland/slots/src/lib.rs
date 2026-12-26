#![no_std]

extern crate alloc;

pub mod fat;
pub mod slots;

pub use slots::{Part, Slot, SlotError, Slots};
