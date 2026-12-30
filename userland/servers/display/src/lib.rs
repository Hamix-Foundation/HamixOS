#![no_std]

extern crate alloc;

mod card;
mod client;

pub use card::{card_area, close_area};
pub use client::{Connection, Window, WindowError};
