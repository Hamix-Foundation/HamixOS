use alloc::vec::Vec;

use crate::board::{Board, Fault, Memory};
use crate::buffers::Buffers;
use crate::ring::{DESCRIPTOR_BYTES, Ring, Window};
use crate::{Card, ETHERNET_MTU, Station, station_words};

pub const REGISTER_BYTES: usize = 0x100;

const LINK_MODE: usize = 0x00;
const BUS_MODE: usize = 0x04;
const INTERRUPT_STATUS: usize = 0x08;
const INTERRUPT_MASK: usize = 0x0c;
const TRANSMIT_CONTROL: usize = 0x10;
const TRANSMIT_DMA: usize = 0x14;
const TRANSMIT_RING: usize = 0x20;
const RECEIVE_CONTROL: usize = 0x24;
const RECEIVE_DMA: usize = 0x28;
const RECEIVE_RING: usize = 0x34;
const RECEIVE_FILTER: usize = 0x38;
const PHY_COMMAND: usize = 0x48;
const PHY_DATA: usize = 0x4c;
const STATION_HIGH: usize = 0x50;
const STATION_LOW: usize = 0x54;

const FULL_DUPLEX: u32 = 1 << 0;
const SPEED_10: u32 = 0b10 << 2;
const SPEED_100: u32 = 0b11 << 2;
const BUS_RESET: u32 = 1 << 0;
const BURST_OF_EIGHT: u32 = 8 << 24;
const ENGINE_ON: u32 = 1 << 31;
const DMA_WAKE: u32 = 1 << 31;
const DMA_ON: u32 = 1 << 30;
const WHOLE_FRAMES: u32 = 1 << 1;
const ALL_MULTICAST: u32 = 1 << 16;
const PHY_BUSY: u32 = 1 << 0;
const PHY_WRITE: u32 = 1 << 1;
const PHY_CLOCK_DIVIDER: u32 = 3 << 20;

const STATUS_WORD: usize = 0;
const SIZE_WORD: usize = 1;
const ADDRESS_WORD: usize = 2;
const NEXT_WORD: usize = 3;
const OWNED: u32 = 1 << 31;
const CHAINED: u32 = 1 << 24;
const TRANSMIT_FIRST: u32 = 1 << 29;
const TRANSMIT_LAST: u32 = 1 << 30;
const RECEIVE_WHOLE: u32 = 1 << 8 | 1 << 9;
const RECEIVE_ERRORS: u32 = 1 << 15 | 1 << 12 | 1 << 3;
const LENGTH_SHIFT: u32 = 16;
const LENGTH_MASK: u32 = 0x3fff;
const CHECKSUM_BYTES: usize = 4;
const SHORTEST_FRAME: usize = 60;
const BUFFER_BYTES: usize = 2048;
const RECEIVE_ROOM: u32 = 1536;
const RECEIVE_ENTRIES: usize = 64;
const TRANSMIT_ENTRIES: usize = 32;

const PHY_ADDRESSES: u32 = 32;
const PHY_REVISION_MASK: u32 = !0xf;
const PHY_IDENTITY: u32 = 0x0044_1400;
const WRAPPER_IDENTITY: u32 = 0xc000_0000;
const CONTROL: u32 = 0x00;
const STATUS: u32 = 0x01;
const IDENTITY_HIGH: u32 = 0x02;
const IDENTITY_LOW: u32 = 0x03;
const ADVERTISED: u32 = 0x04;
const PARTNER: u32 = 0x05;
const EXTENDED_CONTROL: u32 = 0x0d;
const EXTENDED_DATA: u32 = 0x0e;
const PAGE: u32 = 0x1f;
const NEGOTIATE: u16 = 1 << 12 | 1 << 9;
const LINK_UP: u16 = 1 << 2;
const FULL_100: u16 = 1 << 8;
const HALF_100: u16 = 1 << 7;
const FULL_10: u16 = 1 << 6;
const ENERGY_DEVICE: u16 = 0x07;
const ENERGY_ADVERTISED: u16 = 0x3c;
const EXTENDED_READ: u16 = 1 << 14;
const ENERGY_100: u16 = 1 << 1;

const WRAPPER_ADDRESS: u32 = 16;
const WRAPPER_RESET: u32 = 0x00;
const WRAPPER_CLOCK: u32 = 0x05;
const WRAPPER_CONTROL: u32 = 0x06;
const WRAPPER_RESET_RELEASED: u16 = 0x1f83;
const WRAPPER_CLOCKS_ON: u16 = 0x1fb7;
const WRAPPER_CLOCK_ON: u16 = 0xa819;
const WRAPPER_RESET_ASSERTED: u16 = 0x1f40;
const WRAPPER_CLOCK_OFF: u16 = 0xa800;
const WRAPPER_POWERED_DOWN: u16 = 1 << 0;
const WRAPPER_LIGHT_ACTIVE_LOW: u16 = 1 << 1;
const WRAPPER_REDUCED_INTERFACE: u16 = 1 << 11;
const CALIBRATION_SHIFT: u32 = 12;
const CALIBRATION_MASK: u16 = 0xf;
const CALIBRATION_BIAS: u16 = 3;
const CALIBRATION_IS_LOW: u16 = 1 << 9;

const POLLS: u32 = 1000;
const POLL_INTERVAL: u32 = 10;
const MILLISECOND: u32 = 1000;
const RESET_POLLS: u32 = 100;
const WRAPPER_STEP: u32 = 10 * MILLISECOND;
const WRAPPER_START: u32 = 1000 * MILLISECOND;

const ANALOG_NORMAL: [(u32, u16); 9] = [
    (PAGE, 0x0100),
    (0x12, 0x4824),
    (PAGE, 0x0200),
    (0x18, 0x0000),
    (PAGE, 0x0600),
    (0x14, 0x708b),
    (0x13, 0xf000),
    (0x15, 0x1530),
    (PAGE, 0x0800),
];
const ANALOG_LOW: [(u32, u16); 11] = [
    (PAGE, 0x0100),
    (0x12, 0x4824),
    (PAGE, 0x0200),
    (0x18, 0x0000),
    (PAGE, 0x0600),
    (0x14, 0x7809),
    (0x13, 0xf000),
    (0x10, 0x5523),
    (0x15, 0x3533),
    (PAGE, 0x0800),
    (0x1d, 0x0844),
];
const ANALOG_END: (u32, u16) = (0x18, 0x00bc);
const SMART_ENERGY_PAGE: u16 = 0x0100;
const SMART_ENERGY: u32 = 0x17;
const SMART_ENERGY_ON: u16 = 1 << 3;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Identity {
    pub station: Station,
    pub calibration: u16,
}

struct PhyBus<'a, B>(&'a B);

impl<B: Board> PhyBus<'_, B> {
    fn run(&self, command: u32) -> Result<(), Fault> {
        let is_idle = |b: &B| b.read32(PHY_COMMAND) & PHY_BUSY == 0;
        if !self.0.settles(POLLS, POLL_INTERVAL, is_idle) {
            return Err(Fault::Unresponsive);
        }
        self.0.write32(PHY_COMMAND, command | PHY_CLOCK_DIVIDER | PHY_BUSY);
        match self.0.settles(POLLS, POLL_INTERVAL, is_idle) {
            true => Ok(()),
            false => Err(Fault::Unresponsive),
        }
    }

    fn read(&self, phy: u32, register: u32) -> Result<u16, Fault> {
        self.run(phy << 12 | register << 4)?;
        Ok(self.0.read32(PHY_DATA) as u16)
    }

    fn write(&self, phy: u32, register: u32, value: u16) -> Result<(), Fault> {
        self.0.write32(PHY_DATA, value.into());
        self.run(phy << 12 | register << 4 | PHY_WRITE)
    }

    fn find(&self, identity: u32) -> Result<Option<u32>, Fault> {
        for phy in 0..PHY_ADDRESSES {
            let high = u32::from(self.read(phy, IDENTITY_HIGH)?);
            let low = u32::from(self.read(phy, IDENTITY_LOW)?);
            if (high << 16 | low) & PHY_REVISION_MASK == identity {
                return Ok(Some(phy));
            }
        }
        Ok(None)
    }

    fn start_wrapper(&self, wrapper: u32, calibration: u16) -> Result<(), Fault> {
        let trim = (calibration.wrapping_add(CALIBRATION_BIAS) & CALIBRATION_MASK) << CALIBRATION_SHIFT;
        for (register, value) in [
            (WRAPPER_RESET, WRAPPER_RESET_RELEASED),
            (WRAPPER_RESET, WRAPPER_CLOCKS_ON),
            (WRAPPER_CLOCK, WRAPPER_CLOCK_ON),
            (
                WRAPPER_CONTROL,
                trim | WRAPPER_REDUCED_INTERFACE | WRAPPER_LIGHT_ACTIVE_LOW,
            ),
        ] {
            self.write(wrapper, register, value)?;
            self.0.pause(WRAPPER_STEP);
        }
        self.0.pause(WRAPPER_START);
        Ok(())
    }

    fn stop_wrapper(&self, wrapper: u32) -> Result<(), Fault> {
        self.write(wrapper, WRAPPER_RESET, WRAPPER_RESET_ASSERTED)?;
        self.write(wrapper, WRAPPER_CLOCK, WRAPPER_CLOCK_OFF)?;
        self.write(wrapper, WRAPPER_CONTROL, WRAPPER_POWERED_DOWN)
    }

    fn select_energy(&self, phy: u32) -> Result<(), Fault> {
        self.write(phy, EXTENDED_CONTROL, ENERGY_DEVICE)?;
        self.write(phy, EXTENDED_DATA, ENERGY_ADVERTISED)?;
        self.write(phy, EXTENDED_CONTROL, EXTENDED_READ | ENERGY_DEVICE)
    }

    fn tune(&self, phy: u32, calibration: u16) -> Result<(), Fault> {
        let analog: &[(u32, u16)] = match calibration & CALIBRATION_IS_LOW {
            0 => &ANALOG_NORMAL,
            _ => &ANALOG_LOW,
        };
        for &(register, value) in analog.iter().chain([&ANALOG_END]) {
            self.write(phy, register, value)?;
        }
        self.write(phy, PAGE, SMART_ENERGY_PAGE)?;
        let smart = self.read(phy, SMART_ENERGY)?;
        self.write(phy, SMART_ENERGY, smart & !SMART_ENERGY_ON)?;
        self.write(phy, PAGE, 0)?;
        self.select_energy(phy)?;
        let modes = self.read(phy, EXTENDED_DATA)?;
        self.select_energy(phy)?;
        self.write(phy, EXTENDED_DATA, modes & !ENERGY_100)
    }

    fn link(&self, phy: u32) -> Result<Option<u32>, Fault> {
        self.read(phy, STATUS)?;
        if self.read(phy, STATUS)? & LINK_UP == 0 {
            return Ok(None);
        }
        let common = self.read(phy, ADVERTISED)? & self.read(phy, PARTNER)?;
        Ok(Some(match common {
            modes if modes & FULL_100 != 0 => SPEED_100 | FULL_DUPLEX,
            modes if modes & HALF_100 != 0 => SPEED_100,
            modes if modes & FULL_10 != 0 => SPEED_10 | FULL_DUPLEX,
            _ => SPEED_10,
        }))
    }
}

pub struct Allwinner<B: Board> {
    board: B,
    station: Station,
    phy: u32,
    wrapper: u32,
    receive: Ring<B::Memory>,
    transmit: Ring<B::Memory>,
    incoming: Buffers<B::Memory>,
    leaving: Buffers<B::Memory>,
    next: usize,
    window: Window,
}

fn stop(board: &impl Board) {
    board.write32(INTERRUPT_MASK, 0);
    board.change32(TRANSMIT_DMA, DMA_ON, 0);
    board.change32(RECEIVE_DMA, DMA_ON, 0);
    board.change32(TRANSMIT_CONTROL, ENGINE_ON, 0);
    board.change32(RECEIVE_CONTROL, ENGINE_ON, 0);
}

fn reset(board: &impl Board) -> Result<(), Fault> {
    board.change32(BUS_MODE, 0, BUS_RESET);
    match board.settles(RESET_POLLS, MILLISECOND, |b| b.read32(BUS_MODE) & BUS_RESET == 0) {
        true => Ok(()),
        false => Err(Fault::Unresponsive),
    }
}

fn is_reachable<M: Memory>(ring: &Ring<M>, buffers: &Buffers<M>) -> bool {
    let reaches = |address: u64, bytes: usize| address + bytes as u64 <= 1 << u32::BITS;
    reaches(ring.address(), ring.entries() * DESCRIPTOR_BYTES)
        && (0..ring.entries()).all(|index| reaches(buffers.address(index), BUFFER_BYTES))
}

fn chain<M: Memory>(ring: &Ring<M>, buffers: &Buffers<M>) {
    for index in 0..ring.entries() {
        ring.put(index, STATUS_WORD, 0);
        ring.put(index, SIZE_WORD, CHAINED);
        ring.put(index, ADDRESS_WORD, buffers.address(index) as u32);
        let next = ring.address() + (ring.after(index) * DESCRIPTOR_BYTES) as u64;
        ring.put(index, NEXT_WORD, next as u32);
    }
}

impl<B: Board> Allwinner<B> {
    pub fn open(board: B, identity: Identity) -> Result<Self, Fault> {
        stop(&board);
        let bus = PhyBus(&board);
        bus.write(WRAPPER_ADDRESS, WRAPPER_RESET, WRAPPER_RESET_RELEASED)?;
        board.pause(WRAPPER_STEP);
        let wrapper = bus.find(WRAPPER_IDENTITY)?.ok_or(Fault::Unsupported)?;
        bus.start_wrapper(wrapper, identity.calibration)?;
        let phy = bus.find(PHY_IDENTITY)?.ok_or(Fault::Unsupported)?;
        bus.tune(phy, identity.calibration)?;
        reset(&board)?;
        let card = Self {
            receive: Ring::new(&board, RECEIVE_ENTRIES)?,
            transmit: Ring::new(&board, TRANSMIT_ENTRIES)?,
            incoming: Buffers::new(&board, RECEIVE_ENTRIES, BUFFER_BYTES)?,
            leaving: Buffers::new(&board, TRANSMIT_ENTRIES, BUFFER_BYTES)?,
            board,
            station: identity.station,
            phy,
            wrapper,
            next: 0,
            window: Window::default(),
        };
        if !is_reachable(&card.receive, &card.incoming) || !is_reachable(&card.transmit, &card.leaving) {
            return Err(Fault::OutOfMemory);
        }
        card.start()?;
        Ok(card)
    }

    fn start(&self) -> Result<(), Fault> {
        let board = &self.board;
        chain(&self.receive, &self.incoming);
        chain(&self.transmit, &self.leaving);
        (0..self.receive.entries()).for_each(|index| self.offer(index));
        let (low, high) = station_words(self.station);
        board.write32(STATION_HIGH, high);
        board.write32(STATION_LOW, low);
        board.write32(BUS_MODE, BURST_OF_EIGHT);
        board.write32(INTERRUPT_MASK, 0);
        board.write32(RECEIVE_FILTER, ALL_MULTICAST);
        board.write32(LINK_MODE, SPEED_100 | FULL_DUPLEX);
        board.write32(TRANSMIT_RING, self.transmit.address() as u32);
        board.write32(RECEIVE_RING, self.receive.address() as u32);
        board.change32(TRANSMIT_DMA, 0, WHOLE_FRAMES | DMA_ON);
        board.change32(RECEIVE_DMA, 0, WHOLE_FRAMES | DMA_ON);
        board.change32(TRANSMIT_CONTROL, 0, ENGINE_ON);
        board.change32(RECEIVE_CONTROL, 0, ENGINE_ON);
        PhyBus(board).write(self.phy, CONTROL, NEGOTIATE)
    }

    fn offer(&self, index: usize) {
        self.receive.put(index, SIZE_WORD, CHAINED | RECEIVE_ROOM);
        self.receive.publish();
        self.receive.put(index, STATUS_WORD, OWNED);
        self.receive.publish();
    }

    fn reclaim(&mut self) {
        while let Some(oldest) = self.window.oldest() {
            if self.transmit.word(oldest, STATUS_WORD) & OWNED != 0 {
                return;
            }
            self.window.retire(self.transmit.entries());
        }
    }
}

impl<B: Board> Card for Allwinner<B> {
    fn name(&self) -> &'static str {
        "Allwinner EMAC"
    }

    fn station(&self) -> Station {
        self.station
    }

    fn carrier(&self) -> bool {
        let Ok(Some(mode)) = PhyBus(&self.board).link(self.phy) else {
            return false;
        };
        if self.board.read32(LINK_MODE) != mode {
            self.board.write32(LINK_MODE, mode);
        }
        true
    }

    fn acknowledge(&mut self) {
        let causes = self.board.read32(INTERRUPT_STATUS);
        self.board.write32(INTERRUPT_STATUS, causes);
    }

    fn take_frame(&mut self) -> Option<Vec<u8>> {
        for _ in 0..self.receive.entries() {
            let index = self.next;
            let status = self.receive.word(index, STATUS_WORD);
            if status & OWNED != 0 {
                return None;
            }
            let is_whole = status & RECEIVE_WHOLE == RECEIVE_WHOLE && status & RECEIVE_ERRORS == 0;
            let length = ((status >> LENGTH_SHIFT & LENGTH_MASK) as usize).checked_sub(CHECKSUM_BYTES);
            let frame = length
                .filter(|_| is_whole)
                .and_then(|length| self.incoming.frame(index, length));
            self.offer(index);
            self.board.change32(RECEIVE_DMA, 0, DMA_WAKE);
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
        self.transmit.put(
            index,
            SIZE_WORD,
            CHAINED | TRANSMIT_FIRST | TRANSMIT_LAST | padded as u32,
        );
        self.transmit.publish();
        self.transmit.put(index, STATUS_WORD, OWNED);
        self.transmit.publish();
        self.window.take();
        self.board.change32(TRANSMIT_DMA, 0, DMA_WAKE);
    }
}

impl<B: Board> Drop for Allwinner<B> {
    fn drop(&mut self) {
        stop(&self.board);
        let _ = reset(&self.board);
        let _ = PhyBus(&self.board).stop_wrapper(self.wrapper);
    }
}
