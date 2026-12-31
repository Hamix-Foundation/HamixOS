#![no_std]

extern crate alloc;

pub mod alps;
mod descriptor;
mod keys;
mod report;
pub mod synaptics;
mod touch;

pub use descriptor::{InputMode, Layout, ParseError, parse};
pub use keys::{KeyChange, KeySet, Keyboard, evdev_code};
pub use report::{Pointer, Report, Touches};
pub use touch::{Contact, Contacts, Gesture, MAX_CONTACTS, Touchpad};
