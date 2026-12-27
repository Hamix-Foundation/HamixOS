#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

mod address;
mod canvas;
mod tab;

pub use address::{START, resolve, shown};
pub use canvas::Canvas;
pub use tab::{Changes, Life, Link, Tab};
