#![no_std]

extern crate alloc;

mod delay;
mod dma;
mod firmware;
mod interrupt;
mod locks;
mod memory;
mod parking;
mod pci;
mod print;
mod timers;
mod work;

pub use pci::{Launch, start};

use core::ffi::c_int;

pub(crate) const EIO: c_int = 5;
pub(crate) const ENOENT: c_int = 2;
pub(crate) const ENOMEM: c_int = 12;
pub(crate) const EBUSY: c_int = 16;
pub(crate) const ENODEV: c_int = 19;
pub(crate) const EINVAL: c_int = 22;
pub(crate) const ENOSPC: c_int = 28;
