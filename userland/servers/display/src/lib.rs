#![no_std]

extern crate alloc;

mod client;

pub use client::{Connection, Window, WindowError};
