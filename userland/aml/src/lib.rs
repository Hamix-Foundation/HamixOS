#![no_std]

extern crate alloc;

mod convert;
mod field;
mod interpreter;
mod namespace;
mod power;
mod reader;
mod table;
mod value;

pub use interpreter::Interpreter;
pub use namespace::{NodeId, ROOT};
pub use power::{Battery, Flow, ports_of, soft_off};
pub use table::{Fixed, Header, tables_of_root};
pub use value::Value;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    Truncated,
    UnknownOpcode(u8),
    BadName,
    NotFound,
    WrongType,
    OutOfRange,
    TooDeep,
    TooLong,
    TooLarge,
    Refused,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Space {
    Memory,
    Port,
    PciConfig { device: u16, function: u16, bus: u8 },
    EmbeddedController,
    Cmos,
}

pub trait Host {
    fn read(&mut self, space: Space, address: u64, bytes: u8) -> Result<u64, Error>;
    fn write(&mut self, space: Space, address: u64, bytes: u8, value: u64) -> Result<(), Error>;
    fn pause(&mut self, microseconds: u64);
    fn now(&mut self) -> u64;
}
