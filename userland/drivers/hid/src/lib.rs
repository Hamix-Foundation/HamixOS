#![no_std]

extern crate alloc;

mod descriptor;
mod keys;
mod report;

pub use descriptor::{Layout, ParseError, parse};
pub use keys::{KeyChange, KeySet, Keyboard, evdev_code};
pub use report::{Pointer, Report};
