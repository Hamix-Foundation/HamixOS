mod assembler;
mod packet_buffer;
mod ring_buffer;

pub use self::assembler::Assembler;
pub use self::packet_buffer::{PacketBuffer, PacketMetadata};
pub use self::ring_buffer::RingBuffer;

pub trait Resettable {
    fn reset(&mut self);
}

#[derive(Debug, PartialEq, Eq, Clone, Copy)]

pub struct Full;

#[derive(Debug, PartialEq, Eq, Clone, Copy)]

pub struct Empty;
