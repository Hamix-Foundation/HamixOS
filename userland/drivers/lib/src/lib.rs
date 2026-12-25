#![no_std]

extern crate alloc;

pub mod confine;
pub mod dma;
mod mmio;
pub mod pci;
pub mod virtio;
pub mod wake;

pub use mmio::{DeviceError, Mmio};
