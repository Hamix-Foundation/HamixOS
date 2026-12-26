use super::{header_bytes, low_address, padding};
use crate::board::{Board, Fault, Memory};
use crate::buffers::Buffers;

const FIRST_DESCRIPTOR: usize = 0x0800;
const START: usize = 0x0840;
const STOP: usize = 0x0880;
const COUNT: usize = 32;
const DESCRIPTOR_BYTES: usize = 128;
const RING_BYTES: usize = 4096;
const BUFFER_BYTES: usize = 2048;
const SHORTEST: usize = 24;
const CHECK_BYTES: usize = 4;
const LINK: usize = 0;
const DATA: usize = 1;
const CONTROL_FRAME: usize = 2;
const CONTROL_BUFFER: usize = 3;
const CONTROL_TRIES: usize = 4;
const CONTROL_RATES: usize = 5;
const CONTROL_CHAINS: usize = 9;
const WORDS: usize = 24;
const STATUS_LAST: usize = 23;
const DONE: u32 = 1;
const POWER: u32 = 63 << 16;
const WAKES_STATION: u32 = 1 << 24;
const NEEDS_NO_ANSWER: u32 = 1 << 24;
const CHAINS: u32 = 1 << 2 | 1 << 7 | 1 << 12 | 1 << 17;
const RATE_1: u8 = 0x1b;
const RATE_2: u8 = 0x1a;
const RATE_11: u8 = 0x18;
const RATE_24: u8 = 0x09;
const RATE_54: u8 = 0x0c;
const GROUP: Plan = Plan {
    rates: [RATE_1, 0, 0, 0],
    tries: [1, 0, 0, 0],
    is_answered: false,
};
const MANAGEMENT: Plan = Plan {
    rates: [RATE_1, 0, 0, 0],
    tries: [8, 0, 0, 0],
    is_answered: true,
};
const TRAFFIC: Plan = Plan {
    rates: [RATE_54, RATE_24, RATE_11, RATE_2],
    tries: [2, 2, 3, 4],
    is_answered: true,
};
const DATA_KIND: u8 = 2;
const RECEIVER_AT: usize = 4;
const DRAIN_POLLS: u32 = 200;
const DRAIN_INTERVAL: u32 = 100;
const _: () = assert!(COUNT * DESCRIPTOR_BYTES <= RING_BYTES);

struct Plan {
    rates: [u8; 4],
    tries: [u8; 4],
    is_answered: bool,
}

impl Plan {
    fn of(frame: &[u8]) -> &'static Self {
        let is_group = frame[RECEIVER_AT] & 1 != 0;
        let is_data = frame[0] >> 2 & 3 == DATA_KIND;
        match (is_group, is_data) {
            (true, _) => &GROUP,
            (false, true) => &TRAFFIC,
            (false, false) => &MANAGEMENT,
        }
    }

    fn tries(&self) -> u32 {
        (self.tries.iter().rev()).fold(0, |word, &tries| word << 4 | u32::from(tries)) << 16
    }
}

pub struct Transmitter<M> {
    ring: M,
    buffers: Buffers<M>,
    oldest: usize,
    pending: usize,
    is_linked: bool,
}

impl<M: Memory> Transmitter<M> {
    pub fn new(board: &impl Board<Memory = M>) -> Result<Self, Fault> {
        let ring = board.contiguous(RING_BYTES)?;
        let buffers = Buffers::new(board, COUNT, BUFFER_BYTES)?;
        low_address(ring.address() + RING_BYTES as u64)?;
        for index in 0..COUNT {
            low_address(buffers.address(index) + BUFFER_BYTES as u64)?;
        }
        Ok(Self {
            ring,
            buffers,
            oldest: 0,
            pending: 0,
            is_linked: false,
        })
    }

    fn put(&self, index: usize, word: usize, value: u32) {
        self.ring.write(index * DESCRIPTOR_BYTES + word * 4, value);
    }

    fn address(&self, index: usize) -> u32 {
        (self.ring.address() + (index * DESCRIPTOR_BYTES) as u64) as u32
    }

    fn is_done(&self, index: usize) -> bool {
        let status = self.ring.read(index * DESCRIPTOR_BYTES + STATUS_LAST * 4);
        M::settle();
        status & DONE != 0
    }

    fn newest(&self) -> usize {
        (self.oldest + self.pending + COUNT - 1) % COUNT
    }

    fn reclaim(&mut self) {
        while self.pending > 1 && self.is_done(self.oldest) {
            self.oldest = (self.oldest + 1) % COUNT;
            self.pending -= 1;
        }
    }

    pub fn has_room(&mut self) -> bool {
        self.reclaim();
        self.pending < COUNT
    }

    pub fn rewind(&mut self) {
        self.oldest = 0;
        self.pending = 0;
        self.is_linked = false;
    }

    pub fn drain(&mut self, board: &impl Board) -> Result<(), Fault> {
        if self.pending == 0 {
            return Ok(());
        }
        let newest = self.newest();
        if board.settles(DRAIN_POLLS, DRAIN_INTERVAL, |_| self.is_done(newest)) {
            return Ok(());
        }
        board.write32(STOP, 1);
        let has_stopped = board.settles(DRAIN_POLLS, DRAIN_INTERVAL, |b| b.read32(START) & 1 == 0);
        board.write32(STOP, 0);
        self.rewind();
        match has_stopped {
            true => Ok(()),
            false => Err(Fault::Unresponsive),
        }
    }

    pub fn send(&mut self, board: &impl Board, frame: &[u8]) -> bool {
        if frame.len() < SHORTEST || !self.has_room() {
            return false;
        }
        let header = header_bytes(&[frame[0], frame[1]]).min(frame.len());
        let gap = if frame.len() > header { padding(header) } else { 0 };
        let length = frame.len() + gap;
        if length > BUFFER_BYTES {
            return false;
        }
        let index = (self.oldest + self.pending) % COUNT;
        let buffer = self.buffers.bytes_mut(index, length);
        buffer[..header].copy_from_slice(&frame[..header]);
        buffer[header..header + gap].fill(0);
        buffer[header + gap..].copy_from_slice(&frame[header..]);
        self.describe(index, length, Plan::of(frame));
        match self.is_linked {
            true => self.put(self.newest(), LINK, self.address(index)),
            false => board.write32(FIRST_DESCRIPTOR, self.address(index)),
        }
        M::settle();
        self.is_linked = true;
        self.pending += 1;
        board.write32(START, 1);
        true
    }

    fn describe(&self, index: usize, length: usize, plan: &Plan) {
        for word in 0..WORDS {
            self.put(index, word, 0);
        }
        let no_answer = if plan.is_answered { 0 } else { NEEDS_NO_ANSWER };
        self.put(index, DATA, self.buffers.address(index) as u32);
        self.put(
            index,
            CONTROL_FRAME,
            (length + CHECK_BYTES) as u32 | POWER | WAKES_STATION,
        );
        self.put(index, CONTROL_BUFFER, length as u32 | no_answer);
        self.put(index, CONTROL_TRIES, plan.tries());
        self.put(index, CONTROL_RATES, u32::from_le_bytes(plan.rates));
        self.put(index, CONTROL_CHAINS, CHAINS);
        M::settle();
    }
}
