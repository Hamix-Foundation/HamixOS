#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

mod address;
mod canvas;
mod files;
mod find;
mod tab;

pub use address::{SEARCH, START, resolve, shown};
pub use canvas::Canvas;
pub use files::{kind_of_name, safe_name};
pub use tab::{Changes, Life, Link, Pick, Save, Tab};
