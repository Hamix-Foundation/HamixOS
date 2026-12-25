use alloc::vec;
use alloc::vec::Vec;

use crate::ETHERNET_HEADER_BYTES;
use crate::board::{Board, Fault, Memory};

const BLOCK_BYTES: usize = 4096;

pub struct Buffers<M> {
    blocks: Vec<M>,
    each: usize,
    per_block: usize,
}

impl<M: Memory> Buffers<M> {
    pub fn new(board: &impl Board<Memory = M>, count: usize, each: usize) -> Result<Self, Fault> {
        let block = each.max(BLOCK_BYTES);
        let per_block = block / each;
        let blocks = (0..count.div_ceil(per_block))
            .map(|_| board.contiguous(block))
            .collect::<Result<_, _>>()?;
        Ok(Self {
            blocks,
            each,
            per_block,
        })
    }

    pub fn address(&self, index: usize) -> u64 {
        self.blocks[index / self.per_block].address() + (index % self.per_block * self.each) as u64
    }

    pub fn frame(&self, index: usize, length: usize) -> Option<Vec<u8>> {
        if !(ETHERNET_HEADER_BYTES..=self.each).contains(&length) {
            return None;
        }
        let mut frame = vec![0u8; length];
        self.blocks[index / self.per_block].copy_out(index % self.per_block * self.each, &mut frame);
        Some(frame)
    }

    pub fn bytes_mut(&mut self, index: usize, length: usize) -> &mut [u8] {
        let length = length.min(self.each);
        self.blocks[index / self.per_block].bytes_mut(index % self.per_block * self.each, length)
    }
}
