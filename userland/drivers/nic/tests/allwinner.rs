mod support;

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use hxnic::allwinner::{Allwinner, Identity, REGISTER_BYTES};
use hxnic::{Card, Fault};
use support::{Chip, FakeBoard, Host, frame, send};

const LINK_MODE: usize = 0x00;
const BUS_MODE: usize = 0x04;
const TX_DMA: usize = 0x14;
const TX_RING: usize = 0x20;
const RX_DMA: usize = 0x28;
const RX_RING: usize = 0x34;
const PHY_COMMAND: usize = 0x48;
const PHY_DATA: usize = 0x4c;
const OWNED: u32 = 1 << 31;
const DMA_ON: u32 = 1 << 30;
const PHY: u32 = 0;
const WRAPPER: u32 = 16;
const IDENTITY: Identity = Identity {
    station: [2, 0x11, 0x22, 0x33, 0x44, 0x55],
    calibration: 0x0005,
};

struct Nic {
    has_wrapper: bool,
    stuck: bool,
    partner: Cell<u16>,
    linked: Cell<bool>,
    wrapper_writes: RefCell<Vec<(u32, u16)>>,
    receive_at: Cell<u64>,
    transmit_at: Cell<u64>,
    holds_sent: Cell<bool>,
    sent: RefCell<Vec<Vec<u8>>>,
}

impl Default for Nic {
    fn default() -> Self {
        Self {
            has_wrapper: true,
            stuck: false,
            partner: Cell::new(0x01e1),
            linked: Cell::new(true),
            wrapper_writes: RefCell::default(),
            receive_at: Cell::new(0),
            transmit_at: Cell::new(0),
            holds_sent: Cell::new(false),
            sent: RefCell::default(),
        }
    }
}

impl Nic {
    fn wrapper_answers(&self) -> bool {
        let released = |&(register, value): &(u32, u16)| register == 0 && value & 0b11 == 0b11;
        self.has_wrapper && self.wrapper_writes.borrow().iter().any(released)
    }

    fn is_awake(&self) -> bool {
        self.wrapper_writes.borrow().iter().any(|&(register, _)| register == 6)
    }

    fn phy_read(&self, phy: u32, register: u32) -> u16 {
        match (phy, register) {
            (WRAPPER, 2) if self.wrapper_answers() => 0xc000,
            (WRAPPER, 3) if self.wrapper_answers() => 0,
            (PHY, _) if !self.is_awake() => 0xffff,
            (PHY, 1) => u16::from(self.linked.get()) << 2,
            (PHY, 2) => 0x0044,
            (PHY, 3) => 0x1400,
            (PHY, 4) => 0x01e1,
            (PHY, 5) => self.partner.get(),
            (PHY, _) => 0,
            _ => 0xffff,
        }
    }

    fn drain(&self, host: &Host) {
        loop {
            let at = match self.transmit_at.get() {
                0 => host.get(TX_RING, 4).into(),
                at => at,
            };
            if host.dma_word(at) & OWNED == 0 {
                return;
            }
            let size = host.dma_word(at + 4);
            assert_eq!(size & 0x6100_0000, 0x6100_0000);
            let address = host.dma_word(at + 8).into();
            self.sent
                .borrow_mut()
                .push(host.dma_read(address, (size & 0x7ff) as usize));
            self.transmit_at.set(host.dma_word(at + 12).into());
            if self.holds_sent.get() {
                return;
            }
            host.dma_put(at, 0);
        }
    }

    fn complete(&self, host: &Host, data: &[u8], flags: u32) -> bool {
        let at = match self.receive_at.get() {
            0 => host.get(RX_RING, 4).into(),
            at => at,
        };
        if host.dma_word(at) & OWNED == 0 {
            return false;
        }
        assert!(data.len() <= (host.dma_word(at + 4) & 0x7ff) as usize);
        host.dma_write(host.dma_word(at + 8).into(), data);
        host.dma_put(at, flags | (data.len() as u32 + 4) << 16);
        self.receive_at.set(host.dma_word(at + 12).into());
        true
    }

    fn deliver(&self, host: &Host, data: &[u8]) -> bool {
        self.complete(host, data, 0x300)
    }
}

impl Chip for Nic {
    fn write(&self, host: &Host, at: usize, bytes: usize, value: u32) {
        match at {
            BUS_MODE if !self.stuck => host.set(at, bytes, value & !1),
            PHY_COMMAND => {
                let (phy, register) = (value >> 12 & 0x1f, value >> 4 & 0x1f);
                match value & 2 != 0 {
                    true if phy == WRAPPER => {
                        let data = host.get(PHY_DATA, 4) as u16;
                        self.wrapper_writes.borrow_mut().push((register, data));
                    }
                    true => {}
                    false => host.set(PHY_DATA, 4, self.phy_read(phy, register).into()),
                }
                host.set(at, bytes, value & !1);
            }
            TX_DMA => {
                host.set(at, bytes, value & !OWNED);
                if value & DMA_ON != 0 {
                    self.drain(host);
                }
            }
            RX_DMA => host.set(at, bytes, value & !OWNED),
            _ => host.set(at, bytes, value),
        }
    }
}

type Opened = Result<Allwinner<FakeBoard<Nic>>, Fault>;

fn open(chip: Nic) -> (Rc<Host>, Rc<Nic>, Opened) {
    open_at(Host::low(REGISTER_BYTES), chip)
}

fn open_at(host: Rc<Host>, chip: Nic) -> (Rc<Host>, Rc<Nic>, Opened) {
    let chip = Rc::new(chip);
    let board = FakeBoard {
        host: host.clone(),
        chip: chip.clone(),
    };
    let card = Allwinner::open(board, IDENTITY);
    (host, chip, card)
}

fn working() -> (Rc<Host>, Rc<Nic>, Allwinner<FakeBoard<Nic>>) {
    let (host, chip, card) = open(Nic::default());
    (host, chip, card.unwrap())
}

#[test]
fn wakes_the_phy_and_takes_the_station() {
    let (host, chip, card) = working();
    assert_eq!(card.station(), IDENTITY.station);
    assert_eq!(host.get(0x54, 4), 0x3322_1102);
    assert_eq!(host.get(0x50, 4), 0x5544);
    let writes = chip.wrapper_writes.borrow();
    assert_eq!(
        *writes,
        [(0, 0x1f83), (0, 0x1f83), (0, 0x1fb7), (5, 0xa819), (6, 0x8802)],
        "calibration 5 plus the bias of 3"
    );
}

#[test]
fn moves_frames_around_both_rings() {
    let (host, chip, mut card) = working();
    for i in 0..300usize {
        let data = frame(60 + i * 4 % 1454, i as u8);
        assert!(send(&mut card, &data));
        assert_eq!(chip.sent.borrow_mut().pop().unwrap(), data);
        assert!(chip.deliver(&host, &data));
        assert_eq!(card.take_frame().unwrap(), data);
        assert!(card.take_frame().is_none());
    }
    assert_eq!(host.violations.get(), 0);
}

#[test]
fn pads_short_frames_with_zeros() {
    let (_, chip, mut card) = working();
    assert!(send(&mut card, &frame(20, 9)));
    let sent = chip.sent.borrow_mut().pop().unwrap();
    assert_eq!(sent.len(), 60);
    assert_eq!(sent[..20], frame(20, 9));
    assert!(sent[20..].iter().all(|&byte| byte == 0));
}

#[test]
fn stops_when_the_ring_is_full() {
    let (_, chip, mut card) = working();
    chip.holds_sent.set(true);
    let accepted = (0..100).take_while(|_| send(&mut card, &frame(60, 1))).count();
    assert_eq!(accepted, 31);
}

#[test]
fn drops_damaged_frames() {
    let (host, chip, mut card) = working();
    for damage in [1 << 15, 1 << 12, 1 << 3] {
        assert!(chip.complete(&host, &frame(80, 1), 0x300 | damage));
    }
    assert!(chip.complete(&host, &frame(80, 1), 0x100));
    assert!(chip.complete(&host, &[], 0x300));
    assert!(chip.deliver(&host, &frame(90, 2)));
    assert_eq!(card.take_frame().unwrap(), frame(90, 2));
    assert!(card.take_frame().is_none());
}

#[test]
fn follows_the_negotiated_mode() {
    let (host, chip, card) = working();
    for (partner, mode) in [(0x01e1, 0b1101), (0x00a1, 0b1100), (0x0061, 0b1001), (0x0021, 0b1000)] {
        chip.partner.set(partner);
        assert!(card.carrier());
        assert_eq!(host.get(LINK_MODE, 4), mode, "partner {partner:#x}");
    }
    chip.linked.set(false);
    assert!(!card.carrier());
}

#[test]
fn refuses_boards_it_cannot_drive() {
    let without_wrapper = Nic {
        has_wrapper: false,
        ..Nic::default()
    };
    assert_eq!(open(without_wrapper).2.err(), Some(Fault::Unsupported));
    let stuck = Nic {
        stuck: true,
        ..Nic::default()
    };
    assert_eq!(open(stuck).2.err(), Some(Fault::Unresponsive));
    let beyond_reach = open_at(Host::new(REGISTER_BYTES), Nic::default());
    assert_eq!(beyond_reach.2.err(), Some(Fault::OutOfMemory));
}

#[test]
fn stops_the_engine_when_closed() {
    let (host, chip, card) = working();
    drop(card);
    assert_eq!(host.get(TX_DMA, 4) & DMA_ON, 0);
    assert_eq!(host.get(RX_DMA, 4) & DMA_ON, 0);
    assert_eq!(chip.wrapper_writes.borrow().last(), Some(&(6, 1)));
}
