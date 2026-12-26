use alloc::vec::Vec;

use super::{COMMAND, COMMAND_RECEIVE, DIAGNOSTICS, NO_RECEPTION, header_bytes, low_address, padding};
use crate::board::{Board, Fault, Memory};
use crate::buffers::Buffers;

const FIRST_DESCRIPTOR: usize = 0x000c;
const COUNT: usize = 64;
const DESCRIPTOR_BYTES: usize = 64;
const RING_BYTES: usize = 4096;
const BUFFER_BYTES: usize = 4096;
const FRAME_MOST: usize = 3872;
const CHECK_BYTES: usize = 4;
const LINK: usize = 0;
const DATA: usize = 1;
const LENGTH: usize = 3;
const STATUS_LENGTH: usize = 5;
const STATUS_SIGNAL: usize = 8;
const STATUS_LAST: usize = 12;
const STATUS_WORDS: core::ops::RangeInclusive<usize> = 4..=STATUS_LAST;
const LENGTH_MASK: u32 = 0xfff;
const CONTINUES: u32 = 0x1000;
const DONE: u32 = 1;
const GOOD: u32 = 1 << 1;
const DAMAGED: u32 = 1 << 2 | 1 << 4;
const NOISE: i32 = -95;
const WORST_SIGNAL: i8 = -95;
const SIGNAL_BROKEN: u32 = 0x80;
const _: () = assert!(COUNT * DESCRIPTOR_BYTES <= RING_BYTES);

pub struct Receiver<M> {
    ring: M,
    buffers: Buffers<M>,
    next: usize,
    held: Option<usize>,
    last: usize,
}

impl<M: Memory> Receiver<M> {
    pub fn new(board: &impl Board<Memory = M>) -> Result<Self, Fault> {
        let ring = board.contiguous(RING_BYTES)?;
        let buffers = Buffers::new(board, COUNT, BUFFER_BYTES)?;
        low_address(ring.address() + RING_BYTES as u64)?;
        for index in 0..COUNT {
            low_address(buffers.address(index) + BUFFER_BYTES as u64)?;
        }
        let mut receiver = Self {
            ring,
            buffers,
            next: 0,
            held: None,
            last: 0,
        };
        receiver.rewind();
        Ok(receiver)
    }

    fn word(&self, index: usize, word: usize) -> u32 {
        let value = self.ring.read(index * DESCRIPTOR_BYTES + word * 4);
        M::settle();
        value
    }

    fn put(&self, index: usize, word: usize, value: u32) {
        self.ring.write(index * DESCRIPTOR_BYTES + word * 4, value);
    }

    fn address(&self, index: usize) -> u32 {
        (self.ring.address() + (index * DESCRIPTOR_BYTES) as u64) as u32
    }

    fn clear(&self, index: usize) {
        self.put(index, LINK, 0);
        self.put(index, DATA, self.buffers.address(index) as u32);
        self.put(index, 2, 0);
        self.put(index, LENGTH, FRAME_MOST as u32);
        for word in STATUS_WORDS {
            self.put(index, word, 0);
        }
        M::settle();
    }

    pub fn rewind(&mut self) {
        for index in 0..COUNT {
            self.clear(index);
        }
        for index in 0..COUNT - 1 {
            self.put(index, LINK, self.address(index + 1));
        }
        M::settle();
        self.next = 0;
        self.held = None;
        self.last = COUNT - 1;
    }

    pub fn start(&self, board: &impl Board) {
        board.write32(FIRST_DESCRIPTOR, self.address(self.next));
        board.write32(COMMAND, COMMAND_RECEIVE);
        board.change32(DIAGNOSTICS, NO_RECEPTION, 0);
    }

    fn recycle(&mut self, board: &impl Board, index: usize) {
        self.clear(index);
        self.put(self.last, LINK, self.address(index));
        M::settle();
        self.last = index;
        board.write32(COMMAND, COMMAND_RECEIVE);
    }

    fn frame(&self, index: usize) -> Option<(Vec<u8>, i8)> {
        let (status, length) = (self.word(index, STATUS_LAST), self.word(index, STATUS_LENGTH));
        if status & GOOD == 0 || status & DAMAGED != 0 || length & CONTINUES != 0 {
            return None;
        }
        let length = ((length & LENGTH_MASK) as usize).checked_sub(CHECK_BYTES)?;
        let mut frame = self.buffers.frame(index, length).filter(|_| length <= FRAME_MOST)?;
        let header = header_bytes(frame.first_chunk()?);
        let gap = padding(header);
        if gap != 0 && frame.len() >= header + gap {
            frame.drain(header..header + gap);
        }
        let signal = match self.word(index, STATUS_SIGNAL) >> 24 {
            SIGNAL_BROKEN.. => WORST_SIGNAL,
            strength => (strength as i32 + NOISE).min(0) as i8,
        };
        Some((frame, signal))
    }

    pub fn take(&mut self, board: &impl Board) -> Option<(Vec<u8>, i8)> {
        for _ in 0..COUNT {
            let index = self.next;
            if self.word(index, STATUS_LAST) & DONE == 0 {
                return None;
            }
            let frame = self.frame(index);
            self.next = (index + 1) % COUNT;
            if let Some(previous) = self.held.replace(index) {
                self.recycle(board, previous);
            }
            if frame.is_some() {
                return frame;
            }
        }
        None
    }
}
