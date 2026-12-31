#![no_std]

extern crate alloc;

mod codec;
mod widget;

pub use codec::{Codec, Jack};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    Silent,
    NoOutput,
}

pub trait Link {
    fn command(&mut self, word: u32) -> Result<u32, Error>;
}

pub const RATE: u32 = 48_000;
pub const CHANNELS: usize = 2;
pub const SAMPLE_BYTES: usize = 2;
pub const STREAM_FORMAT: u16 = 0x0011;
