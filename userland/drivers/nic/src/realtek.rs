use alloc::vec::Vec;

use crate::board::{Board, Fault, Memory, Signal};
use crate::buffers::Buffers;
use crate::ring::{Ring, Window};
use crate::{Card, ETHERNET_MTU, Station, choose_station, station_of, station_words};

pub const VENDOR: u16 = 0x10ec;

const STATION: usize = 0x00;
const MULTICAST: usize = 0x08;
const TRANSMIT_RING: usize = 0x20;
const COMMAND: usize = 0x37;
const DOORBELL: usize = 0x38;
const INTERRUPT_MASK: usize = 0x3c;
const INTERRUPT_STATUS: usize = 0x3e;
const TRANSMIT_CONFIG: usize = 0x40;
const RECEIVE_CONFIG: usize = 0x44;
const CONFIG_LOCK: usize = 0x50;
const CONFIG_1: usize = 0x52;
const CONFIG_2: usize = 0x53;
const CONFIG_5: usize = 0x56;
const PHY_ACCESS: usize = 0x60;
const PHY_STATUS: usize = 0x6c;
const PHY_POWER: usize = 0x6f;
const MAC_BUS: usize = 0xb0;
const PHY_BUS: usize = 0xb8;
const LINK_LIST: usize = 0xd2;
const CONTROLLER: usize = 0xd3;
const RECEIVE_LIMIT: usize = 0xda;
const CPLUS_COMMAND: usize = 0xe0;
const RECEIVE_RING: usize = 0xe4;
const TRANSMIT_LIMIT: usize = 0xec;
const MISC: usize = 0xf0;

const INTERRUPT_CONFIG_8125: usize = 0x34;
const INTERRUPT_MASK_8125: usize = 0x38;
const INTERRUPT_STATUS_8125: usize = 0x3c;
const INTERRUPT_CONFIG_1_8125: usize = 0x7a;
const DOORBELL_8125: usize = 0x90;
const DESCRIPTOR_FORMAT_8125: usize = 0xd8;
const DESCRIPTOR_FORMAT_SECOND: u8 = 1 << 1;
const TIMING_8125: usize = 0x382;
const MODERATION_8125: core::ops::Range<usize> = 0xa00..0xb00;
const PACKET_CLOCK_8125: usize = 0x1880;
const STATION_BACKUP_8125: usize = 0x19e0;
const SPREADING_8125: usize = 0x4500;
const QUEUES_8125: usize = 0x4800;

const REGISTERS: usize = 0x100;
const REGISTERS_8125: usize = 0x5000;

const COMMAND_TRANSMIT: u8 = 1 << 2;
const COMMAND_RECEIVE: u8 = 1 << 3;
const COMMAND_RESET: u8 = 1 << 4;
const COMMAND_STOP: u8 = 1 << 7;
const CONFIG_UNLOCKED: u8 = 0xc0;
const CONFIG_LOCKED: u8 = 0;
const CONFIG_1_SPEED_DOWN: u8 = 1 << 4;
const CONFIG_2_CLOCK_REQUEST: u8 = 1 << 7;
const CONFIG_5_SLEEP: u8 = 1 << 0;
const DOORBELL_NORMAL: u8 = 1 << 6;
const DOORBELL_NORMAL_8125: u16 = 1 << 0;
const LINK_UP: u8 = 1 << 1;
const FIFOS_EMPTY: u8 = 1 << 4 | 1 << 5;
const OUT_OF_BAND: u8 = 1 << 7;
const FIFO_FULL: u16 = 0x03d0;
const LINK_LIST_READY: u16 = 1 << 9;
const RECEIVE_GATED: u32 = 1 << 19;
const PHY_POWER_CLASSIC: u8 = 1 << 7;
const PHY_POWER_GATED: u8 = 1 << 7 | 1 << 6;
const CPLUS_WIDE_ADDRESS: u16 = 1 << 4;
const CPLUS_BURST: u16 = 1 << 3;
const CPLUS_CONVENTIONAL: u16 = CPLUS_WIDE_ADDRESS | CPLUS_BURST | 0b11;
const CPLUS_OFFLOADS: u16 = 1 << 6 | 1 << 5;
const RECEIVE_LIMIT_OFF: u16 = 0x4000;
const TRANSMIT_LIMIT_EARLY: u8 = 0x27;
const TRANSMIT_LIMIT_FULL: u8 = 0x3f;

const TRANSMIT_BURST: u32 = 7 << 8;
const TRANSMIT_GAP: u32 = 3 << 24;
const TRANSMIT_AUTO_FIFO: u32 = 1 << 7;
const RECEIVE_BURST: u32 = 7 << 8;
const RECEIVE_WHOLE_PACKET: u32 = 7 << 13;
const RECEIVE_INTERRUPT_128: u32 = 1 << 15;
const RECEIVE_MANY: u32 = 1 << 14;
const RECEIVE_EARLY_OFF: u32 = 1 << 11;
const RECEIVE_PAUSE_SLOT_8125: u32 = 1 << 11;
const RECEIVE_FETCH_8125: u32 = 8 << 27;
const ACCEPT: u32 = 1 << 1 | 1 << 2 | 1 << 3;

const CAUSES: u16 = 1 << 0 | 1 << 1 | 1 << 2 | 1 << 3 | 1 << 4 | 1 << 5;

const OWNED: u32 = 1 << 31;
const RING_END: u32 = 1 << 30;
const FIRST: u32 = 1 << 29;
const LAST: u32 = 1 << 28;
const RECEIVE_ERROR: u32 = 1 << 21;
const LENGTH_MASK: u32 = 0x3fff;
const CHECKSUM_BYTES: usize = 4;
const COMMAND_WORD: usize = 0;
const OPTIONS_WORD: usize = 1;
const ADDRESS_WORD: usize = 2;

const BUS_BUSY: u32 = 1 << 31;
const PHY_CONTROL: u16 = 0;
const PHY_GIGABIT: u16 = 9;
const PHY_NEGOTIATE: u16 = 1 << 12 | 1 << 9;
const PHY_GIGABIT_MODES: u16 = 0b11 << 8;
const PHY_STANDARD_BASE: u16 = 0xa400;
const PHY_FAST_MODES: u16 = 0xa5d4;
const PHY_FAST_2500: u16 = 1 << 7;

const RECEIVE_ENTRIES: usize = 32;
const TRANSMIT_ENTRIES: usize = 64;
const RECEIVE_BYTES: usize = 16 << 10;
const RECEIVE_ROOM: u32 = RECEIVE_BYTES as u32 - 8;
const TRANSMIT_BYTES: usize = 2048;
const SHORTEST_FRAME: usize = 60;
const MILLISECOND: u32 = 1000;
const POLLS: u32 = 100;
const POLL_INTERVAL: u32 = 100;
const FIFO_POLLS: u32 = 42;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Generation {
    Conventional,
    Express,
    ExpressAutoFifo,
    Gated,
    TwoAndHalfA,
    TwoAndHalfB,
}

const CONVENTIONAL_DEVICES: [u16; 2] = [0x8167, 0x8169];
const EXPRESS_DEVICES: [u16; 5] = [0x2502, 0x2600, 0x8136, 0x8161, 0x8168];
const TWO_AND_HALF_DEVICES: [u16; 2] = [0x8125, 0x3000];

pub fn is_supported(device: u16) -> bool {
    [&CONVENTIONAL_DEVICES[..], &EXPRESS_DEVICES, &TWO_AND_HALF_DEVICES]
        .iter()
        .any(|devices| devices.contains(&device))
}

pub fn register_bytes(device: u16) -> usize {
    match TWO_AND_HALF_DEVICES.contains(&device) {
        true => REGISTERS_8125,
        false => REGISTERS,
    }
}

impl Generation {
    pub fn of(device: u16, transmit_config: u32) -> Option<Self> {
        let revision = transmit_config >> 20 & 0x7cf;
        if CONVENTIONAL_DEVICES.contains(&device) {
            return Some(Self::Conventional);
        }
        if TWO_AND_HALF_DEVICES.contains(&device) {
            return match revision {
                0x608 | 0x609 => Some(Self::TwoAndHalfA),
                0x640 | 0x641 | 0x681 | 0x688 | 0x689 => Some(Self::TwoAndHalfB),
                _ => None,
            };
        }
        if !EXPRESS_DEVICES.contains(&device) {
            return None;
        }
        Some(match (revision & 0x7c0, revision & 0x7c8) {
            (0x4c0 | 0x500 | 0x540 | 0x5c0 | 0x6c0, _) => Self::Gated,
            (0x480, _) | (_, 0x2c8 | 0x440) => Self::ExpressAutoFifo,
            _ => Self::Express,
        })
    }

    const fn is_two_and_half(self) -> bool {
        matches!(self, Self::TwoAndHalfA | Self::TwoAndHalfB)
    }

    const fn is_gated(self) -> bool {
        matches!(self, Self::Gated | Self::TwoAndHalfA | Self::TwoAndHalfB)
    }

    const fn name(self) -> &'static str {
        match self {
            Self::Conventional => "realtek 8169",
            Self::Express | Self::ExpressAutoFifo | Self::Gated => "realtek 8168",
            Self::TwoAndHalfA | Self::TwoAndHalfB => "realtek 8125",
        }
    }

    const fn receive_config(self) -> u32 {
        let how = match self {
            Self::Conventional | Self::Express => RECEIVE_WHOLE_PACKET,
            Self::ExpressAutoFifo => RECEIVE_INTERRUPT_128 | RECEIVE_MANY,
            Self::Gated => RECEIVE_INTERRUPT_128 | RECEIVE_MANY | RECEIVE_EARLY_OFF,
            Self::TwoAndHalfA => RECEIVE_FETCH_8125,
            Self::TwoAndHalfB => RECEIVE_FETCH_8125 | RECEIVE_PAUSE_SLOT_8125,
        };
        how | RECEIVE_BURST | ACCEPT
    }

    const fn transmit_config(self) -> u32 {
        let fifo = match self {
            Self::Conventional | Self::Express => 0,
            _ => TRANSMIT_AUTO_FIFO,
        };
        TRANSMIT_BURST | TRANSMIT_GAP | fifo
    }
}

struct Change {
    register: u16,
    clear: u16,
    set: u16,
}

const fn change(register: u16, clear: u16, set: u16) -> Change {
    Change { register, clear, set }
}

const MAC_8125: [Change; 21] = [
    change(0xd40a, 0x0010, 0x0000),
    change(0xc140, 0xffff, 0xffff),
    change(0xc142, 0xffff, 0xffff),
    change(0xeb58, 0x0001, 0x0000),
    change(0xe63e, 0x0c30, 0x0020),
    change(0xc0b4, 0x0000, 0x000d),
    change(0xeb6a, 0x00ff, 0x0033),
    change(0xeb50, 0x03e0, 0x0040),
    change(0xe056, 0x00f0, 0x0000),
    change(0xe040, 0x1000, 0x0000),
    change(0xea1c, 0x0007, 0x0001),
    change(0xe0c0, 0xffff, 0x4400),
    change(0xe052, 0x0088, 0x0060),
    change(0xd430, 0x0fff, 0x045f),
    change(0xe080, 0x0002, 0x0000),
    change(0xeb54, 0x0000, 0x0001),
    change(0xeb54, 0x0001, 0x0000),
    change(0xc0ac, 0x0000, 0x1f80),
    change(0xe098, 0xffff, 0xc302),
    change(0xe032, 0x0003, 0x0000),
    change(0xe092, 0x00ff, 0x0000),
];
const MAC_8125A: [Change; 1] = [change(0xe614, 0x0700, 0x0300)];
const MAC_8125B: [Change; 1] = [change(0xe614, 0x0700, 0x0200)];

fn mac_read(board: &impl Board, register: u16) -> u16 {
    board.write32(MAC_BUS, u32::from(register >> 1) << 16);
    board.read32(MAC_BUS) as u16
}

fn mac_write(board: &impl Board, register: u16, value: u16) {
    board.write32(MAC_BUS, BUS_BUSY | u32::from(register >> 1) << 16 | u32::from(value));
}

fn mac_change(board: &impl Board, change: &Change) {
    let value = mac_read(board, change.register);
    mac_write(board, change.register, value & !change.clear | change.set);
}

struct Phy<'a, B> {
    board: &'a B,
    is_bus: bool,
}

impl<B: Board> Phy<'_, B> {
    fn port(&self) -> usize {
        if self.is_bus { PHY_BUS } else { PHY_ACCESS }
    }

    fn select(&self, register: u16) -> u32 {
        match self.is_bus {
            true => u32::from((PHY_STANDARD_BASE + register * 2) >> 1) << 16,
            false => u32::from(register) << 16,
        }
    }

    fn read_at(&self, select: u32) -> Option<u16> {
        let port = self.port();
        self.board.write32(port, select);
        self.board
            .settles(POLLS, POLL_INTERVAL, |b| b.read32(port) & BUS_BUSY != 0)
            .then(|| self.board.read32(port) as u16)
    }

    fn write_at(&self, select: u32, value: u16) {
        let port = self.port();
        self.board.write32(port, BUS_BUSY | select | u32::from(value));
        self.board
            .settles(POLLS, POLL_INTERVAL, |b| b.read32(port) & BUS_BUSY == 0);
    }

    fn negotiate(&self, generation: Generation) {
        if generation.is_two_and_half() {
            let fast = u32::from(PHY_FAST_MODES >> 1) << 16;
            if let Some(modes) = self.read_at(fast) {
                self.write_at(fast, modes | PHY_FAST_2500);
            }
        }
        let gigabit = self.select(PHY_GIGABIT);
        if let Some(modes) = self.read_at(gigabit) {
            self.write_at(gigabit, modes | PHY_GIGABIT_MODES);
        }
        self.write_at(self.select(PHY_CONTROL), PHY_NEGOTIATE);
    }
}

pub struct Realtek<B: Board> {
    board: B,
    generation: Generation,
    station: Station,
    receive: Ring<B::Memory>,
    transmit: Ring<B::Memory>,
    incoming: Buffers<B::Memory>,
    leaving: Buffers<B::Memory>,
    next: usize,
    window: Window,
}

fn silence(board: &impl Board, generation: Generation) {
    match generation.is_two_and_half() {
        true => {
            board.write32(INTERRUPT_MASK_8125, 0);
            board.write32(INTERRUPT_STATUS_8125, u32::MAX);
        }
        false => {
            board.write16(INTERRUPT_MASK, 0);
            board.write16(INTERRUPT_STATUS, u16::MAX);
        }
    }
}

fn await_link_list(board: &impl Board) {
    board.settles(FIFO_POLLS, POLL_INTERVAL, |b| {
        b.read16(LINK_LIST) & LINK_LIST_READY != 0
    });
}

fn stop(board: &impl Board, generation: Generation) {
    board.change32(RECEIVE_CONFIG, 0x3f, 0);
    if !generation.is_gated() {
        return;
    }
    board.change32(MISC, 0, RECEIVE_GATED);
    board.pause(2 * MILLISECOND);
    if generation == Generation::TwoAndHalfB {
        board.change8(COMMAND, 0, COMMAND_STOP);
    }
    board.settles(FIFO_POLLS, POLL_INTERVAL, |b| {
        b.read8(CONTROLLER) & FIFOS_EMPTY == FIFOS_EMPTY
    });
    board.change8(COMMAND, COMMAND_TRANSMIT | COMMAND_RECEIVE, 0);
    board.pause(MILLISECOND);
}

fn reset(board: &impl Board) -> Result<(), Fault> {
    board.write8(COMMAND, COMMAND_RESET);
    match board.settles(POLLS, MILLISECOND, |b| b.read8(COMMAND) & COMMAND_RESET == 0) {
        true => Ok(()),
        false => Err(Fault::Unresponsive),
    }
}

fn leave_out_of_band(board: &impl Board, generation: Generation) {
    board.change8(CONTROLLER, OUT_OF_BAND, 0);
    if !generation.is_two_and_half() {
        return;
    }
    mac_change(board, &change(0xe8de, 0x4000, 0));
    await_link_list(board);
    mac_write(board, 0xc0aa, 0x06be);
    mac_write(board, 0xc0a6, FIFO_FULL);
    mac_write(board, 0xc01e, 0x5555);
    await_link_list(board);
}

fn configure_8125(board: &impl Board, generation: Generation) {
    board.write8(INTERRUPT_CONFIG_8125, 0);
    MODERATION_8125
        .step_by(size_of::<u32>())
        .take(match generation {
            Generation::TwoAndHalfA => 64,
            _ => 32,
        })
        .for_each(|at| board.write32(at, 0));
    if generation == Generation::TwoAndHalfB {
        board.write16(INTERRUPT_CONFIG_1_8125, 0);
        board.change8(DESCRIPTOR_FORMAT_8125, DESCRIPTOR_FORMAT_SECOND, 0);
    }
    board.write16(TIMING_8125, 0x221b);
    board.write8(SPREADING_8125, 0);
    board.write16(QUEUES_8125, 0);
    board.change8(CONFIG_1, CONFIG_1_SPEED_DOWN, 0);
    let own: &[Change] = match generation {
        Generation::TwoAndHalfA => &MAC_8125A,
        _ => &MAC_8125B,
    };
    MAC_8125.iter().chain(own).for_each(|change| mac_change(board, change));
    let clock = board.read16(PACKET_CLOCK_8125);
    board.write16(PACKET_CLOCK_8125, clock & !0x0030);
}

fn read_station(board: &impl Board, at: usize) -> Station {
    station_of(board.read32(at), board.read32(at + 4))
}

fn descriptor_end<M: Memory>(ring: &Ring<M>, index: usize) -> u32 {
    if ring.is_last(index) { RING_END } else { 0 }
}

impl<B: Board> Realtek<B> {
    pub fn open(board: B, device: u16, signal: Signal, fallback: Station) -> Result<Self, Fault> {
        let identity = board.read32(TRANSMIT_CONFIG);
        if identity == u32::MAX {
            return Err(Fault::Unresponsive);
        }
        let generation = Generation::of(device, identity).ok_or(Fault::Unsupported)?;
        let backup = match generation.is_two_and_half() {
            true => read_station(&board, STATION_BACKUP_8125),
            false => Station::default(),
        };
        let station = choose_station([read_station(&board, STATION), backup], fallback);
        silence(&board, generation);
        stop(&board, generation);
        if generation.is_gated() {
            leave_out_of_band(&board, generation);
        }
        reset(&board)?;
        silence(&board, generation);
        let card = Self {
            receive: Ring::new(&board, RECEIVE_ENTRIES)?,
            transmit: Ring::new(&board, TRANSMIT_ENTRIES)?,
            incoming: Buffers::new(&board, RECEIVE_ENTRIES, RECEIVE_BYTES)?,
            leaving: Buffers::new(&board, TRANSMIT_ENTRIES, TRANSMIT_BYTES)?,
            board,
            generation,
            station,
            next: 0,
            window: Window::default(),
        };
        card.start(signal);
        Ok(card)
    }

    fn start(&self, signal: Signal) {
        let (board, generation) = (&self.board, self.generation);
        (0..self.receive.entries()).for_each(|index| self.offer(index));
        (0..self.transmit.entries()).for_each(|index| {
            self.transmit
                .put(index, COMMAND_WORD, descriptor_end(&self.transmit, index))
        });
        self.receive.publish();
        board.write8(CONFIG_LOCK, CONFIG_UNLOCKED);
        let (low, high) = station_words(self.station);
        board.write32(STATION + 4, high);
        board.write32(STATION, low);
        if generation.is_gated() {
            board.change8(CONFIG_2, CONFIG_2_CLOCK_REQUEST, 0);
            board.change8(CONFIG_5, CONFIG_5_SLEEP, 0);
        }
        let cplus = board.read16(CPLUS_COMMAND) & !CPLUS_OFFLOADS;
        match generation {
            Generation::Conventional => board.write16(CPLUS_COMMAND, cplus | CPLUS_CONVENTIONAL),
            _ => board.write16(CPLUS_COMMAND, cplus),
        }
        match generation {
            Generation::Conventional => {}
            Generation::Express => board.write8(TRANSMIT_LIMIT, TRANSMIT_LIMIT_FULL),
            Generation::ExpressAutoFifo | Generation::Gated => board.write8(TRANSMIT_LIMIT, TRANSMIT_LIMIT_EARLY),
            Generation::TwoAndHalfA | Generation::TwoAndHalfB => configure_8125(board, generation),
        }
        if generation != Generation::Conventional {
            board.change32(MISC, RECEIVE_GATED, 0);
        }
        board.write16(RECEIVE_LIMIT, RECEIVE_LIMIT_OFF);
        for (at, ring) in [(TRANSMIT_RING, &self.transmit), (RECEIVE_RING, &self.receive)] {
            board.write32(at + 4, (ring.address() >> 32) as u32);
            board.write32(at, ring.address() as u32);
        }
        board.write8(CONFIG_LOCK, CONFIG_LOCKED);
        self.start_link();
        board.write8(COMMAND, COMMAND_TRANSMIT | COMMAND_RECEIVE);
        board.write32(MULTICAST, u32::MAX);
        board.write32(MULTICAST + 4, u32::MAX);
        board.write32(TRANSMIT_CONFIG, generation.transmit_config());
        board.write32(RECEIVE_CONFIG, generation.receive_config());
        if signal == Signal::Polled {
            return;
        }
        match generation.is_two_and_half() {
            true => board.write32(INTERRUPT_MASK_8125, u32::from(CAUSES)),
            false => board.write16(INTERRUPT_MASK, CAUSES),
        }
    }

    fn start_link(&self) {
        let (board, generation) = (&self.board, self.generation);
        match generation {
            Generation::Conventional => {}
            Generation::Express | Generation::ExpressAutoFifo => board.change8(PHY_POWER, 0, PHY_POWER_CLASSIC),
            _ => board.change8(PHY_POWER, 0, PHY_POWER_GATED),
        }
        if self.carrier() {
            return;
        }
        let phy = Phy {
            board,
            is_bus: generation.is_gated(),
        };
        phy.negotiate(generation);
    }

    fn offer(&self, index: usize) {
        let ring = &self.receive;
        ring.put(index, OPTIONS_WORD, 0);
        ring.put_address(index, ADDRESS_WORD, self.incoming.address(index));
        ring.publish();
        ring.put(index, COMMAND_WORD, OWNED | descriptor_end(ring, index) | RECEIVE_ROOM);
    }

    fn reclaim(&mut self) {
        while let Some(oldest) = self.window.oldest() {
            if self.transmit.word(oldest, COMMAND_WORD) & OWNED != 0 {
                return;
            }
            self.window.retire(self.transmit.entries());
        }
    }
}

impl<B: Board> Card for Realtek<B> {
    fn name(&self) -> &'static str {
        self.generation.name()
    }

    fn station(&self) -> Station {
        self.station
    }

    fn carrier(&self) -> bool {
        let status = self.board.read8(PHY_STATUS);
        status != u8::MAX && status & LINK_UP != 0
    }

    fn acknowledge(&mut self) {
        match self.generation.is_two_and_half() {
            true => {
                let causes = self.board.read32(INTERRUPT_STATUS_8125);
                self.board.write32(INTERRUPT_STATUS_8125, causes);
            }
            false => {
                let causes = self.board.read16(INTERRUPT_STATUS);
                self.board.write16(INTERRUPT_STATUS, causes);
            }
        }
    }

    fn take_frame(&mut self) -> Option<Vec<u8>> {
        for _ in 0..self.receive.entries() {
            let index = self.next;
            let status = self.receive.word(index, COMMAND_WORD);
            if status & OWNED != 0 {
                return None;
            }
            let is_whole = status & (FIRST | LAST) == FIRST | LAST && status & RECEIVE_ERROR == 0;
            let length = ((status & LENGTH_MASK) as usize).checked_sub(CHECKSUM_BYTES);
            let frame = length
                .filter(|_| is_whole)
                .and_then(|length| self.incoming.frame(index, length));
            self.offer(index);
            self.next = self.receive.after(index);
            if frame.is_some() {
                return frame;
            }
        }
        None
    }

    fn outgoing(&mut self) -> Option<&mut [u8]> {
        self.reclaim();
        let index = self.window.free(self.transmit.entries())?;
        Some(self.leaving.bytes_mut(index, ETHERNET_MTU))
    }

    fn submit(&mut self, length: usize) {
        let Some(index) = self.window.free(self.transmit.entries()) else {
            return;
        };
        let length = length.min(ETHERNET_MTU);
        let padded = length.max(SHORTEST_FRAME);
        self.leaving.bytes_mut(index, padded)[length..].fill(0);
        self.transmit.put(index, OPTIONS_WORD, 0);
        self.transmit
            .put_address(index, ADDRESS_WORD, self.leaving.address(index));
        self.transmit.publish();
        let end = descriptor_end(&self.transmit, index);
        self.transmit
            .put(index, COMMAND_WORD, OWNED | end | FIRST | LAST | padded as u32);
        self.transmit.publish();
        self.window.take();
        match self.generation.is_two_and_half() {
            true => self.board.write16(DOORBELL_8125, DOORBELL_NORMAL_8125),
            false => self.board.write8(DOORBELL, DOORBELL_NORMAL),
        }
    }
}

impl<B: Board> Drop for Realtek<B> {
    fn drop(&mut self) {
        silence(&self.board, self.generation);
        stop(&self.board, self.generation);
        let _ = reset(&self.board);
    }
}
