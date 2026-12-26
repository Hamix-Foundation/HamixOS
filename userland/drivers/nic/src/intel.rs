use alloc::vec::Vec;

use crate::board::{Board, Fault, Signal};
use crate::buffers::Buffers;
use crate::ring::{ENTRIES, RING_BYTES, Ring, Window};
use crate::{Card, ETHERNET_MTU, Station, choose_station, station_of, station_words};

pub const VENDOR: u16 = 0x8086;
pub const REGISTER_BYTES: usize = 0x6000;

const CTRL: usize = 0x0000;
const STATUS: usize = 0x0008;
const CTRL_EXT: usize = 0x0018;
const MDIC: usize = 0x0020;
const ICR: usize = 0x00c0;
const IMS: usize = 0x00d0;
const IMC: usize = 0x00d8;
const EIAC_82574: usize = 0x00dc;
const IVAR_82574: usize = 0x00e4;
const RCTL: usize = 0x0100;
const TCTL: usize = 0x0400;
const TIPG: usize = 0x0410;
const EIMS: usize = 0x1524;
const EIMC: usize = 0x1528;
const EIAC: usize = 0x152c;
const EIAM: usize = 0x1530;
const GPIE: usize = 0x1514;
const EICR: usize = 0x1580;
const IVAR0: usize = 0x1700;
const IVAR_MISC: usize = 0x1740;
const RXPBS: usize = 0x2404;
const TXPBS: usize = 0x3404;
const RECEIVE: usize = 0x2800;
const TRANSMIT: usize = 0x3800;
const RAL0: usize = 0x5400;
const RAH0: usize = 0x5404;
const FEXTNVM11: usize = 0x5bbc;

const RING_LOW: usize = 0x00;
const RING_HIGH: usize = 0x04;
const RING_LENGTH: usize = 0x08;
const RING_SPLIT: usize = 0x0c;
const RING_HEAD: usize = 0x10;
const RING_TAIL: usize = 0x18;
const RING_CONTROL: usize = 0x28;

const CTRL_MASTER_DISABLE: u32 = 1 << 2;
const CTRL_LINK_RESET: u32 = 1 << 3;
const CTRL_AUTO_SPEED: u32 = 1 << 5;
const CTRL_LINK_UP: u32 = 1 << 6;
const CTRL_FORCE_SPEED: u32 = 1 << 11;
const CTRL_FORCE_DUPLEX: u32 = 1 << 12;
const CTRL_RESET: u32 = 1 << 26;
const CTRL_VLAN: u32 = 1 << 30;
const CTRL_PHY_RESET: u32 = 1 << 31;
const STATUS_LINK_UP: u32 = 1 << 1;
const STATUS_MASTER_ACTIVE: u32 = 1 << 19;
const CTRL_EXT_DRIVER_LOADED: u32 = 1 << 28;
const CTRL_EXT_CLEAR_PENDING: u32 = 1 << 31;
const FEXTNVM11_KEEP_RINGS: u32 = 1 << 13;
const RXPBS_DEFAULT: u32 = 0xa2;
const TXPBS_DEFAULT: u32 = 0x0400_0014;
const TIPG_COPPER: u32 = 8 | 8 << 10 | 6 << 20;

const RCTL_ENABLE: u32 = 1 << 1;
const RCTL_ALL_MULTICAST: u32 = 1 << 4;
const RCTL_BROADCAST: u32 = 1 << 15;
const RCTL_STRIP_CHECKSUM: u32 = 1 << 26;
const TCTL_ENABLE: u32 = 1 << 1;
const TCTL_PAD_SHORT: u32 = 1 << 3;
const TCTL_COLLISIONS: u32 = 0x0f << 4 | 0x40 << 12;
const TCTL_COLLISIONS_MASK: u32 = 0xff << 4 | 0x3ff << 12;
const RING_ENABLE: u32 = 1 << 25;
const TRANSMIT_COUNT_DESCRIPTORS: u32 = 1 << 22;
const SPLIT_ONE_BUFFER_2K: u32 = 1 << 25 | 2;
const STATION_VALID: u32 = 1 << 31;

const CAUSE_SENT: u32 = 1 << 0;
const CAUSE_LINK: u32 = 1 << 2;
const CAUSE_RECEIVE_LOW: u32 = 1 << 4;
const CAUSE_OVERRUN: u32 = 1 << 6;
const CAUSE_RECEIVED: u32 = 1 << 7;
const CAUSES: u32 = CAUSE_SENT | CAUSE_LINK | CAUSE_RECEIVE_LOW | CAUSE_OVERRUN | CAUSE_RECEIVED;
const CAUSES_82574: u32 = 1 << 20 | 1 << 22 | 1 << 24;
const IVAR_82574_VECTOR_0: u32 = 1 << 3 | 1 << 11 | 1 << 19 | 1 << 31;
const GPIE_TABLE: u32 = 1 << 0 | 1 << 4 | 1 << 31;
const IVAR_QUEUE_VECTOR_0: u32 = 0x80 | 0x80 << 8;
const IVAR_MISC_VECTOR_0: u32 = 0x80 << 8;
const VECTOR_0: u32 = 1;

const MDIC_PHY: u32 = 1 << 21;
const MDIC_WRITE: u32 = 1 << 26;
const MDIC_READ: u32 = 2 << 26;
const MDIC_READY: u32 = 1 << 28;
const MDIC_ERROR: u32 = 1 << 30;
const PHY_POWER_DOWN: u16 = 1 << 11;
const PHY_NEGOTIATE: u16 = 1 << 12 | 1 << 9;

const DONE: u32 = 1 << 0;
const END_OF_PACKET: u32 = 1 << 1;
const LEGACY_ERRORS: u32 = 0x97 << 8;
const ADVANCED_ERRORS: u32 = 1 << 31;
const SEND_END: u32 = 1 << 24;
const SEND_CHECKSUM: u32 = 1 << 25;
const SEND_REPORT: u32 = 1 << 27;
const SEND_ADVANCED: u32 = 1 << 29 | 0b11 << 20;
const PAYLOAD_SHIFT: u32 = 14;

const LENGTH_WORD: usize = 2;
const STATUS_WORD: usize = 3;

const BUFFER_BYTES: usize = 2048;
const ALL: u32 = u32::MAX;
const MILLISECOND: u32 = 1000;
const RESET_PAUSE: u32 = 20 * MILLISECOND;
const RESET_POLLS: u32 = 100;
const MDIC_POLLS: u32 = 200;
const MDIC_INTERVAL: u32 = 50;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Family {
    Conventional,
    Express,
    Platform,
    PlatformI219,
    Gigabit,
    TwoAndHalf,
}

const CONVENTIONAL: [u16; 19] = [
    0x100e, 0x100f, 0x1010, 0x1013, 0x1014, 0x1015, 0x1016, 0x1017, 0x1018, 0x101d, 0x101e, 0x1026, 0x1076, 0x1077,
    0x1078, 0x1079, 0x107c, 0x1099, 0x10b5,
];
const EXPRESS: [u16; 12] = [
    0x105e, 0x107d, 0x108b, 0x108c, 0x109a, 0x10a4, 0x10b9, 0x10bc, 0x10d3, 0x10d5, 0x10f6, 0x150c,
];
const PLATFORM: [u16; 29] = [
    0x10bd, 0x10bf, 0x10c0, 0x10c2, 0x10c3, 0x10cb, 0x10cc, 0x10cd, 0x10ce, 0x10de, 0x10df, 0x10e5, 0x10ea, 0x10eb,
    0x10ef, 0x10f0, 0x10f5, 0x1502, 0x1503, 0x1525, 0x153a, 0x153b, 0x1559, 0x155a, 0x15a0, 0x15a1, 0x15a2, 0x15a3,
    0x294c,
];
const PLATFORM_I219: [u16; 53] = [
    0x0d4c, 0x0d4d, 0x0d4e, 0x0d4f, 0x0d53, 0x0d55, 0x0dc5, 0x0dc6, 0x156f, 0x1570, 0x15b7, 0x15b8, 0x15b9, 0x15bb,
    0x15bc, 0x15bd, 0x15be, 0x15d6, 0x15d7, 0x15d8, 0x15df, 0x15e0, 0x15e1, 0x15e2, 0x15e3, 0x15f4, 0x15f5, 0x15f9,
    0x15fa, 0x15fb, 0x15fc, 0x1a1c, 0x1a1d, 0x1a1e, 0x1a1f, 0x550a, 0x550b, 0x550c, 0x550d, 0x550e, 0x550f, 0x5510,
    0x5511, 0x57a0, 0x57a1, 0x57b3, 0x57b4, 0x57b5, 0x57b6, 0x57b7, 0x57b8, 0x57b9, 0x57ba,
];
const GIGABIT: [u16; 9] = [0x10c9, 0x10e8, 0x1526, 0x150e, 0x1516, 0x1521, 0x1533, 0x1539, 0x157b];
const TWO_AND_HALF: [u16; 7] = [0x0d9f, 0x125b, 0x125c, 0x125d, 0x15f2, 0x15f3, 0x5502];
const BUFFER_SPLIT_KEPT_OVER_RESET: [u16; 2] = [0x1533, 0x157b];
const TABLE_OF_82574: [u16; 2] = [0x10d3, 0x10f6];

impl Family {
    pub fn of(device: u16) -> Option<Self> {
        [
            (Self::Conventional, CONVENTIONAL.as_slice()),
            (Self::Express, &EXPRESS),
            (Self::Platform, &PLATFORM),
            (Self::PlatformI219, &PLATFORM_I219),
            (Self::Gigabit, &GIGABIT),
            (Self::TwoAndHalf, &TWO_AND_HALF),
        ]
        .into_iter()
        .find(|(_, devices)| devices.contains(&device))
        .map(|(family, _)| family)
    }

    const fn name(self) -> &'static str {
        match self {
            Self::Conventional => "intel e1000",
            Self::Express | Self::Platform | Self::PlatformI219 => "intel e1000e",
            Self::Gigabit => "intel igb",
            Self::TwoAndHalf => "intel igc",
        }
    }

    const fn is_advanced(self) -> bool {
        matches!(self, Self::Gigabit | Self::TwoAndHalf)
    }

    const fn has_own_phy(self) -> bool {
        matches!(self, Self::Conventional | Self::Express | Self::Gigabit)
    }
}

pub struct Intel<B: Board> {
    board: B,
    family: Family,
    signal: Signal,
    causes: u32,
    station: Station,
    receive: Ring<B::Memory>,
    transmit: Ring<B::Memory>,
    incoming: Buffers<B::Memory>,
    leaving: Buffers<B::Memory>,
    next: usize,
    window: Window,
    is_mid_packet: bool,
}

fn silence(board: &impl Board, family: Family) {
    board.write32(IMC, ALL);
    if family.is_advanced() {
        board.write32(EIMC, ALL);
    }
}

fn reset(board: &impl Board, family: Family, device: u16) -> Result<(), Fault> {
    if board.read32(STATUS) == ALL {
        return Err(Fault::Unresponsive);
    }
    silence(board, family);
    board.write32(RCTL, 0);
    board.write32(TCTL, TCTL_PAD_SHORT);
    if family != Family::Conventional {
        board.change32(CTRL, 0, CTRL_MASTER_DISABLE);
        board.settles(RESET_POLLS, MILLISECOND, |b| {
            b.read32(STATUS) & STATUS_MASTER_ACTIVE == 0
        });
    }
    if family == Family::TwoAndHalf || BUFFER_SPLIT_KEPT_OVER_RESET.contains(&device) {
        board.write32(RXPBS, RXPBS_DEFAULT);
        board.write32(TXPBS, TXPBS_DEFAULT);
    }
    board.change32(CTRL, CTRL_PHY_RESET, CTRL_RESET);
    board.pause(RESET_PAUSE);
    if !board.settles(RESET_POLLS, MILLISECOND, |b| b.read32(CTRL) & CTRL_RESET == 0) {
        return Err(Fault::Unresponsive);
    }
    silence(board, family);
    board.read32(ICR);
    if family == Family::PlatformI219 {
        board.change32(FEXTNVM11, 0, FEXTNVM11_KEEP_RINGS);
    }
    let speed = if family == Family::Conventional {
        CTRL_AUTO_SPEED
    } else {
        0
    };
    let forced = CTRL_LINK_RESET | CTRL_FORCE_SPEED | CTRL_FORCE_DUPLEX;
    board.change32(
        CTRL,
        forced | CTRL_VLAN | CTRL_PHY_RESET | CTRL_MASTER_DISABLE,
        CTRL_LINK_UP | speed,
    );
    if family != Family::Conventional {
        board.change32(CTRL_EXT, 0, CTRL_EXT_DRIVER_LOADED);
    }
    Ok(())
}

fn phy(board: &impl Board, command: u32) -> Option<u16> {
    board.write32(MDIC, command | MDIC_PHY);
    let ready = board.settles(MDIC_POLLS, MDIC_INTERVAL, |b| b.read32(MDIC) & MDIC_READY != 0);
    let answer = board.read32(MDIC);
    (ready && answer & MDIC_ERROR == 0).then_some(answer as u16)
}

fn start_link(board: &impl Board) {
    let is_asleep = phy(board, MDIC_READ).is_some_and(|control| control & PHY_POWER_DOWN != 0);
    if is_asleep || board.read32(STATUS) & STATUS_LINK_UP == 0 {
        phy(board, MDIC_WRITE | u32::from(PHY_NEGOTIATE));
    }
}

fn read_station(board: &impl Board) -> Station {
    station_of(board.read32(RAL0), board.read32(RAH0))
}

impl<B: Board> Intel<B> {
    pub fn open(board: B, device: u16, signal: Signal, fallback: Station) -> Result<Self, Fault> {
        let family = Family::of(device).ok_or(Fault::Unsupported)?;
        let from_firmware = read_station(&board);
        reset(&board, family, device)?;
        if family.has_own_phy() {
            start_link(&board);
        }
        let station = choose_station([read_station(&board), from_firmware], fallback);
        let mut card = Self {
            receive: Ring::new(&board, ENTRIES)?,
            transmit: Ring::new(&board, ENTRIES)?,
            incoming: Buffers::new(&board, ENTRIES, BUFFER_BYTES)?,
            leaving: Buffers::new(&board, ENTRIES, BUFFER_BYTES)?,
            board,
            family,
            signal,
            causes: 0,
            station,
            next: 0,
            window: Window::default(),
            is_mid_packet: false,
        };
        card.start(device)?;
        Ok(card)
    }

    fn start(&mut self, device: u16) -> Result<(), Fault> {
        let board = &self.board;
        let (low, high) = station_words(self.station);
        board.write32(RAL0, low);
        board.write32(RAH0, high | STATION_VALID);
        self.place(TRANSMIT, &self.transmit)?;
        (0..self.receive.entries()).for_each(|index| self.offer(index));
        self.receive.publish();
        if self.family.is_advanced() {
            board.write32(RECEIVE + RING_SPLIT, SPLIT_ONE_BUFFER_2K);
        }
        self.place(RECEIVE, &self.receive)?;
        match self.family {
            Family::Conventional => board.write32(TIPG, TIPG_COPPER),
            Family::Express | Family::Platform | Family::PlatformI219 => {
                board.change32(TRANSMIT + RING_CONTROL, 0, TRANSMIT_COUNT_DESCRIPTORS);
            }
            Family::Gigabit | Family::TwoAndHalf => {}
        }
        board.change32(
            TCTL,
            TCTL_COLLISIONS_MASK,
            TCTL_COLLISIONS | TCTL_PAD_SHORT | TCTL_ENABLE,
        );
        board.write32(
            RCTL,
            RCTL_ENABLE | RCTL_BROADCAST | RCTL_ALL_MULTICAST | RCTL_STRIP_CHECKSUM,
        );
        board.write32(RECEIVE + RING_TAIL, self.receive.entries() as u32 - 1);
        self.route_interrupts(device);
        Ok(())
    }

    fn place(&self, base: usize, ring: &Ring<B::Memory>) -> Result<(), Fault> {
        let board = &self.board;
        let address = ring.address();
        board.write32(base + RING_LOW, address as u32);
        board.write32(base + RING_HIGH, (address >> 32) as u32);
        board.write32(base + RING_LENGTH, RING_BYTES as u32);
        board.write32(base + RING_HEAD, 0);
        board.write32(base + RING_TAIL, 0);
        if !self.family.is_advanced() {
            return Ok(());
        }
        board.change32(base + RING_CONTROL, 0, RING_ENABLE);
        match board.settles(RESET_POLLS, MILLISECOND, |b| {
            b.read32(base + RING_CONTROL) & RING_ENABLE != 0
        }) {
            true => Ok(()),
            false => Err(Fault::Unresponsive),
        }
    }

    fn route_interrupts(&mut self, device: u16) {
        let board = &self.board;
        self.causes = match self.signal {
            Signal::Polled => 0,
            Signal::MessageTable if self.family.is_advanced() => {
                board.write32(GPIE, GPIE_TABLE);
                board.write32(IVAR0, IVAR_QUEUE_VECTOR_0);
                board.write32(IVAR_MISC, IVAR_MISC_VECTOR_0);
                board.write32(EIAM, 0);
                board.write32(EIAC, VECTOR_0);
                CAUSE_LINK
            }
            Signal::MessageTable if TABLE_OF_82574.contains(&device) => {
                board.change32(CTRL_EXT, 0, CTRL_EXT_CLEAR_PENDING);
                board.write32(EIAC_82574, CAUSES_82574);
                board.write32(IVAR_82574, IVAR_82574_VECTOR_0);
                CAUSES_82574 | CAUSE_LINK
            }
            Signal::Message | Signal::MessageTable => CAUSES,
        };
        self.arm();
    }

    fn has_vectors(&self) -> bool {
        self.family.is_advanced() && self.signal == Signal::MessageTable
    }

    fn arm(&self) {
        if self.causes == 0 {
            return;
        }
        if self.has_vectors() {
            self.board.write32(EIMS, VECTOR_0);
        }
        self.board.write32(IMS, self.causes);
    }

    fn offer(&self, index: usize) {
        self.receive.put_address(index, 0, self.incoming.address(index));
        self.receive.put_address(index, LENGTH_WORD, 0);
    }

    fn received(&self, index: usize) -> Option<(u32, usize)> {
        let ring = &self.receive;
        match self.family.is_advanced() {
            true => {
                let status = ring.word(index, LENGTH_WORD);
                (status & DONE != 0).then(|| (status, ring.word(index, STATUS_WORD) as u16 as usize))
            }
            false => {
                let status = ring.word(index, STATUS_WORD);
                (status & DONE != 0).then(|| (status, ring.word(index, LENGTH_WORD) as u16 as usize))
            }
        }
    }

    fn reclaim(&mut self) {
        while let Some(oldest) = self.window.oldest() {
            if self.transmit.word(oldest, STATUS_WORD) & DONE == 0 {
                return;
            }
            self.window.retire(self.transmit.entries());
        }
    }
}

impl<B: Board> Card for Intel<B> {
    fn name(&self) -> &'static str {
        self.family.name()
    }

    fn station(&self) -> Station {
        self.station
    }

    fn carrier(&self) -> bool {
        let status = self.board.read32(STATUS);
        status != ALL && status & STATUS_LINK_UP != 0
    }

    fn acknowledge(&mut self) {
        let causes = self.board.read32(ICR);
        self.board.write32(ICR, causes);
        if self.has_vectors() {
            self.board.write32(EICR, VECTOR_0);
        }
        self.arm();
    }

    fn take_frame(&mut self) -> Option<Vec<u8>> {
        let errors = match self.family.is_advanced() {
            true => ADVANCED_ERRORS,
            false => LEGACY_ERRORS,
        };
        for _ in 0..self.receive.entries() {
            let index = self.next;
            let (status, length) = self.received(index)?;
            let ends = status & END_OF_PACKET != 0;
            let is_whole = ends && !self.is_mid_packet && status & errors == 0;
            self.is_mid_packet = !ends;
            let frame = match is_whole {
                true => self.incoming.frame(index, length),
                false => None,
            };
            self.offer(index);
            self.receive.publish();
            self.board.write32(RECEIVE + RING_TAIL, index as u32);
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
        let length = length.min(ETHERNET_MTU) as u32;
        let command = length | SEND_END | SEND_CHECKSUM | SEND_REPORT;
        let (command, payload) = match self.family.is_advanced() {
            true => (command | SEND_ADVANCED, length << PAYLOAD_SHIFT),
            false => (command, 0),
        };
        self.transmit.put_address(index, 0, self.leaving.address(index));
        self.transmit.put(index, STATUS_WORD, payload);
        self.transmit.put(index, LENGTH_WORD, command);
        self.transmit.publish();
        self.window.take();
        self.board
            .write32(TRANSMIT + RING_TAIL, self.transmit.after(index) as u32);
    }
}

impl<B: Board> Drop for Intel<B> {
    fn drop(&mut self) {
        silence(&self.board, self.family);
        self.board.write32(RCTL, 0);
        self.board.write32(TCTL, TCTL_PAD_SHORT);
        self.board.pause(RESET_PAUSE);
    }
}
