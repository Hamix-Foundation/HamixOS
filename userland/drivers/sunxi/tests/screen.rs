use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;

use hxsunxi::Soc;
use hxsunxi::screen::{self, ByteSoc, EDID_BYTES, Fault, Mode};

const HDMI: u32 = 0x0600_0000;
const PHY_STATUS: u32 = HDMI + 0x3004;
const PHY_POWER: u32 = HDMI + 0x3000;
const LAYER: u32 = 0x011c_1000;
const TIMING: u32 = 0x0651_5000;
const FRAME: u32 = 0x7000_0000;

struct Board {
    words: RefCell<BTreeMap<u32, u32>>,
    bytes: RefCell<BTreeMap<u32, u8>>,
    edid: Option<[u8; EDID_BYTES]>,
    has_monitor: bool,
    locks: bool,
    phy_writes: Cell<usize>,
}

impl Board {
    fn new(edid: Option<[u8; EDID_BYTES]>) -> Self {
        Self {
            words: RefCell::default(),
            bytes: RefCell::default(),
            edid,
            has_monitor: true,
            locks: true,
            phy_writes: Cell::new(0),
        }
    }

    fn shows_a_picture(&self) -> bool {
        self.read_byte(PHY_STATUS) & 1 != 0 && self.read(TIMING) >> 31 == 1
    }

    fn byte(&self, address: u32) -> u8 {
        self.bytes.borrow().get(&address).copied().unwrap_or(0)
    }

    fn set(&self, address: u32, value: u8) {
        self.bytes.borrow_mut().insert(address, value);
    }
}

impl Soc for Board {
    fn read(&self, address: u32) -> u32 {
        self.words.borrow().get(&address).copied().unwrap_or(0)
    }

    fn write(&self, address: u32, value: u32) {
        assert_eq!(address % 4, 0);
        self.words.borrow_mut().insert(address, value);
    }

    fn pause(&self, _: u32) {}
}

impl ByteSoc for Board {
    fn read_byte(&self, address: u32) -> u8 {
        match address {
            PHY_STATUS => {
                let transmits = self.byte(PHY_POWER) & 0b11000 == 0b01000;
                u8::from(self.has_monitor) << 1 | u8::from(self.locks && transmits)
            }
            _ => self.byte(address),
        }
    }

    fn write_byte(&self, address: u32, value: u8) {
        match address - HDMI {
            0x105 | 0x108 => self.set(address, self.byte(address) & !value),
            0x3026 => {
                self.phy_writes.set(self.phy_writes.get() + 1);
                self.set(HDMI + 0x108, 2);
            }
            0x7e04 => match self.edid.filter(|_| self.shows_a_picture()) {
                Some(edid) => {
                    self.set(HDMI + 0x7e03, edid[usize::from(self.byte(HDMI + 0x7e01))]);
                    self.set(HDMI + 0x105, 2);
                }
                None => self.set(HDMI + 0x105, 1),
            },
            _ => self.set(address, value),
        }
    }
}

fn edid(width: u16, height: u16) -> [u8; EDID_BYTES] {
    let mut edid = [0; EDID_BYTES];
    edid[1..7].fill(0xff);
    edid[54..56].copy_from_slice(&14850u16.to_le_bytes());
    edid[56] = width as u8;
    edid[58] = (width >> 8 << 4) as u8;
    edid[59] = height as u8;
    edid[61] = (height >> 8 << 4) as u8;
    edid[127] = edid.iter().fold(0u8, |sum, &byte| sum.wrapping_sub(byte));
    edid
}

#[test]
fn the_monitor_chooses_the_mode() {
    let mut damaged = edid(1920, 1080);
    damaged[60] ^= 1;
    for (told, mode) in [
        (Some(edid(1920, 1080)), Mode::FULL_HD),
        (Some(edid(2560, 1440)), Mode::FULL_HD),
        (Some(edid(1366, 768)), Mode::HD),
        (Some(edid(1280, 1024)), Mode::HD),
        (Some(damaged), Mode::HD),
        (None, Mode::HD),
    ] {
        assert_eq!(screen::start(&Board::new(told), FRAME), Ok(mode));
    }
}

#[test]
fn an_empty_socket_is_reported() {
    let board = Board {
        has_monitor: false,
        ..Board::new(None)
    };
    assert_eq!(screen::find_monitor(&board), Err(Fault::NoMonitor));
}

#[test]
fn the_picture_comes_from_the_given_frame() {
    for (told, mode, across, down, syncs) in [
        (None, Mode::HD, 1649 << 16 | 259, 1500 << 16 | 24, 39 << 16 | 4),
        (
            Some(edid(1920, 1080)),
            Mode::FULL_HD,
            2199 << 16 | 191,
            2250 << 16 | 40,
            43 << 16 | 4,
        ),
    ] {
        let board = Board::new(told);
        assert_eq!(screen::start(&board, FRAME), Ok(mode));
        assert_eq!(board.read(LAYER + 0x10), FRAME);
        assert_eq!(board.read(LAYER + 0x0c), mode.width() * 4);
        assert_eq!(board.read(LAYER + 0x04), (mode.height() - 1) << 16 | (mode.width() - 1));
        assert_eq!(board.read(LAYER), 0xff00_0401);
        assert_eq!(board.read(TIMING + 0xa0), across);
        assert_eq!(board.read(TIMING + 0xa4), down);
        assert_eq!(board.read(TIMING + 0xa8), syncs);
        assert_eq!(board.read(TIMING) >> 31, 1);
        assert_eq!(board.phy_writes.get(), if told.is_some() { 36 } else { 18 });
        assert_eq!(board.byte(HDMI + 0x4001), 0x7c);
        assert_eq!(
            u32::from(board.byte(HDMI + 0x1002)) << 8 | u32::from(board.byte(HDMI + 0x1001)),
            mode.width()
        );
    }
}

#[test]
fn an_unlocked_transmitter_is_an_error() {
    let board = Board {
        locks: false,
        ..Board::new(None)
    };
    assert_eq!(screen::start(&board, FRAME), Err(Fault::TransmitterUnlocked));
}
