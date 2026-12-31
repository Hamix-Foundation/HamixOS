use alloc::vec::Vec;

use super::chip::dma_address;
use crate::board::{Board, Fault, Memory};

pub const ENTRIES: usize = 256;
const DESCRIPTOR_BYTES: usize = 128;
const PIECE_BYTES: usize = 6;
const PIECES_AT: usize = 4;
const PIECES_MAX: usize = 4;
const PIECE_COUNT_AT: usize = 3;
const PIECE_LENGTH_MAX: usize = 0xfff;
pub const SLOT_BYTES: usize = 4096;
const BLOCK_BYTES: usize = 0x8000;
const SLOTS_IN_BLOCK: usize = BLOCK_BYTES / SLOT_BYTES;
const QUEUES: usize = 31;
const LENGTH_ROW: usize = ENTRIES + LENGTHS_REPEATED;
const LENGTHS_REPEATED: usize = 64;
const LENGTH_OVERHEAD: usize = 8;
const STATION_SHIFT: u32 = 12;
const RECEIVE_BLOCKS: usize = ENTRIES / SLOTS_IN_BLOCK;
const CLOSED_MASK: u32 = 0xfff;

struct Slots<M> {
    blocks: Vec<M>,
}

impl<M: Memory> Slots<M> {
    fn new(board: &impl Board<Memory = M>, blocks: usize) -> Result<Self, Fault> {
        let blocks = (0..blocks).map(|_| board.contiguous(BLOCK_BYTES));
        let blocks = blocks.collect::<Result<Vec<_>, _>>()?;
        for block in &blocks {
            dma_address(block.address() + BLOCK_BYTES as u64)?;
        }
        Ok(Self { blocks })
    }

    fn count(&self) -> usize {
        self.blocks.len() * SLOTS_IN_BLOCK
    }

    fn address(&self, slot: usize) -> u64 {
        self.blocks[slot / SLOTS_IN_BLOCK].address() + (slot % SLOTS_IN_BLOCK * SLOT_BYTES) as u64
    }

    fn bytes_mut(&mut self, slot: usize) -> &mut [u8] {
        self.blocks[slot / SLOTS_IN_BLOCK].bytes_mut(slot % SLOTS_IN_BLOCK * SLOT_BYTES, SLOT_BYTES)
    }

    fn copy_out(&self, slot: usize, out: &mut [u8]) {
        self.blocks[slot / SLOTS_IN_BLOCK].copy_out(slot % SLOTS_IN_BLOCK * SLOT_BYTES, out);
    }
}

pub struct Lengths<M> {
    table: M,
    is_short: bool,
}

impl<M: Memory> Lengths<M> {
    pub fn new(board: &impl Board<Memory = M>, is_short: bool) -> Result<Self, Fault> {
        let table = board.contiguous(QUEUES * LENGTH_ROW * size_of::<u16>())?;
        Ok(Self { table, is_short })
    }

    pub fn address(&self) -> u64 {
        self.table.address()
    }

    pub fn set(&mut self, queue: usize, index: usize, station: u8, length: usize) {
        let length = length + LENGTH_OVERHEAD;
        let length = if self.is_short { length.div_ceil(4) } else { length };
        let value = (u16::from(station) << STATION_SHIFT | length as u16).to_le_bytes();
        let row = queue * LENGTH_ROW;
        let repeated = (index < LENGTHS_REPEATED).then_some(ENTRIES + index);
        for index in core::iter::once(index).chain(repeated) {
            let at = (row + index) * value.len();
            self.table.bytes_mut(at, value.len()).copy_from_slice(&value);
        }
    }
}

pub struct Queue<M> {
    pub id: usize,
    ring: M,
    slots: Slots<M>,
    oldest: usize,
    pending: usize,
}

impl<M: Memory> Queue<M> {
    pub fn new(board: &impl Board<Memory = M>, id: usize, blocks: usize) -> Result<Self, Fault> {
        Ok(Self {
            id,
            ring: board.contiguous(ENTRIES * DESCRIPTOR_BYTES)?,
            slots: Slots::new(board, blocks)?,
            oldest: 0,
            pending: 0,
        })
    }

    pub fn ring(&self) -> (usize, u64) {
        (self.id, self.ring.address())
    }

    pub fn rewind(&mut self) {
        self.oldest = 0;
        self.pending = 0;
    }

    pub fn has_room(&self) -> bool {
        self.pending < self.slots.count()
    }

    pub fn is_idle(&self) -> bool {
        self.pending == 0
    }

    pub fn next(&self) -> usize {
        (self.oldest + self.pending) % ENTRIES
    }

    pub fn address(&self) -> u64 {
        self.slots.address(self.next() % self.slots.count())
    }

    pub fn buffer(&mut self) -> &mut [u8] {
        let slot = self.next() % self.slots.count();
        self.slots.bytes_mut(slot)
    }

    pub fn put(&mut self, lengths: &[usize]) -> usize {
        let index = self.next();
        let mut descriptor = [0; PIECES_AT + PIECES_MAX * PIECE_BYTES];
        descriptor[PIECE_COUNT_AT] = lengths.len().min(PIECES_MAX) as u8;
        let mut address = self.address();
        for (piece, &length) in descriptor[PIECES_AT..]
            .as_chunks_mut::<PIECE_BYTES>()
            .0
            .iter_mut()
            .zip(lengths)
        {
            piece[..4].copy_from_slice(&(address as u32).to_le_bytes());
            let shape = (address >> 32) as u16 & 0xf | (length.min(PIECE_LENGTH_MAX) as u16) << 4;
            piece[4..].copy_from_slice(&shape.to_le_bytes());
            address += length as u64;
        }
        self.ring
            .bytes_mut(index * DESCRIPTOR_BYTES, descriptor.len())
            .copy_from_slice(&descriptor);
        self.pending += 1;
        self.next()
    }

    pub fn retire_until(&mut self, index: usize) -> usize {
        let done = (index + ENTRIES - self.oldest) % ENTRIES;
        if done > self.pending {
            return 0;
        }
        self.oldest = index % ENTRIES;
        self.pending -= done;
        done
    }
}

pub struct Receiver<M> {
    entries: M,
    status: M,
    slots: Slots<M>,
    current: usize,
}

impl<M: Memory> Receiver<M> {
    pub fn new(board: &impl Board<Memory = M>) -> Result<Self, Fault> {
        let entries = board.contiguous(ENTRIES * size_of::<u32>())?;
        let slots = Slots::new(board, RECEIVE_BLOCKS)?;
        for slot in 0..ENTRIES {
            entries.write(slot * size_of::<u32>(), (slots.address(slot) >> 8) as u32);
        }
        Ok(Self {
            entries,
            status: board.contiguous(size_of::<u128>())?,
            slots,
            current: 0,
        })
    }

    pub fn addresses(&self) -> (u64, u64) {
        (self.entries.address(), self.status.address())
    }

    pub fn rewind(&mut self) {
        self.current = 0;
        self.status.write(0, 0);
    }

    pub fn closed(&self) -> usize {
        let closed = (self.status.read(0) & CLOSED_MASK) as usize % ENTRIES;
        M::settle();
        closed
    }

    pub fn take(&mut self, closed: usize, out: &mut [u8; SLOT_BYTES]) -> bool {
        if self.current == closed {
            return false;
        }
        self.slots.copy_out(self.current, out);
        self.current = (self.current + 1) % ENTRIES;
        true
    }
}

const PACKET_HEADER_BYTES: usize = 8;
const PACKET_LENGTH_MASK: u32 = 0x3fff;
const PACKET_INVALID: u32 = 0x5555_0000;
const PACKET_ALIGNMENT: usize = 64;
const COMMAND_HEADER_BYTES: usize = 4;
const FAILED: u8 = 0x40;
const UNASKED: u8 = 0x80;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Packet<'a> {
    pub code: u16,
    pub queue: u8,
    pub index: u8,
    pub is_answer: bool,
    pub has_failed: bool,
    pub body: &'a [u8],
}

pub struct Packets<'a> {
    bytes: &'a [u8],
}

pub fn packets(bytes: &[u8]) -> Packets<'_> {
    Packets { bytes }
}

impl<'a> Iterator for Packets<'a> {
    type Item = Packet<'a>;

    fn next(&mut self) -> Option<Packet<'a>> {
        let (header, rest) = self.bytes.split_first_chunk::<PACKET_HEADER_BYTES>()?;
        let [a, b, c, d, code, flags, index, queue] = *header;
        let shape = u32::from_le_bytes([a, b, c, d]);
        if shape == PACKET_INVALID || [code, flags, index, queue & !UNASKED] == [0; 4] {
            return None;
        }
        let length = (shape & PACKET_LENGTH_MASK) as usize;
        let body = rest.get(..length.checked_sub(COMMAND_HEADER_BYTES)?)?;
        let next = (length + COMMAND_HEADER_BYTES).next_multiple_of(PACKET_ALIGNMENT);
        self.bytes = self.bytes.get(next..).unwrap_or_default();
        Some(Packet {
            code: u16::from(flags & !FAILED) << 8 | u16::from(code),
            queue: queue & !UNASKED,
            index,
            is_answer: queue & UNASKED == 0,
            has_failed: flags & FAILED != 0,
            body,
        })
    }
}
