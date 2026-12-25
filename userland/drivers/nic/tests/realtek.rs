mod support;

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use hxnic::realtek::{self, Generation, Realtek};
use hxnic::{Card, ETHERNET_MTU, Fault, Signal, Station};
use support::{Chip, FakeBoard, Host, Noise, frame, send};

const COMMAND: usize = 0x37;
const TX_CONFIG: usize = 0x40;
const PHY_ACCESS: usize = 0x60;
const EXTENDED: usize = 0x74;
const PHY_BUS: usize = 0xb8;
const MISC: usize = 0xf0;
const TX_RING: usize = 0x20;
const RX_RING: usize = 0xe4;
const RESET: u32 = 0x10;
const OWNED: u32 = 1 << 31;
const RING_END: u32 = 1 << 30;
const WHOLE: u32 = 0b11 << 28;
const MAC: Station = [0, 0xe0, 0x4c, 0x68, 0, 1];
const FALLBACK: Station = [2, 1, 1, 1, 1, 1];
const EVERY: [(u16, u32, Generation); 6] = [
    (0x8169, 0x100, Generation::Conventional),
    (0x8168, 0x281, Generation::Express),
    (0x8168, 0x2c8, Generation::ExpressAutoFifo),
    (0x8168, 0x541, Generation::Gated),
    (0x8125, 0x609, Generation::TwoAndHalfA),
    (0x8125, 0x641, Generation::TwoAndHalfB),
];

struct Nic {
    doorbell: usize,
    stuck: bool,
    holds_sent: Cell<bool>,
    receive_at: Cell<u64>,
    transmit_at: Cell<u64>,
    sent: RefCell<Vec<Vec<u8>>>,
}

impl Nic {
    fn new(device: u16) -> Self {
        Self {
            doorbell: if device == 0x8125 { 0x90 } else { 0x38 },
            stuck: false,
            holds_sent: Cell::new(false),
            receive_at: Cell::new(0),
            transmit_at: Cell::new(0),
            sent: RefCell::default(),
        }
    }

    fn ring(host: &Host, at: usize) -> u64 {
        u64::from(host.get(at + 4, 4)) << 32 | u64::from(host.get(at, 4))
    }

    fn advance(at: &Cell<u64>, command: u32) {
        at.set(if command & RING_END != 0 { 0 } else { at.get() + 1 });
    }

    fn drain(&self, host: &Host) {
        loop {
            let at = Self::ring(host, TX_RING) + self.transmit_at.get() * 16;
            let command = host.dma_word(at);
            if command & OWNED == 0 {
                return;
            }
            assert_eq!(command & WHOLE, WHOLE);
            let address = u64::from(host.dma_word(at + 12)) << 32 | u64::from(host.dma_word(at + 8));
            self.sent
                .borrow_mut()
                .push(host.dma_read(address, (command & 0xffff) as usize));
            Self::advance(&self.transmit_at, command);
            if self.holds_sent.get() {
                return;
            }
            host.dma_put(at, command & !OWNED);
        }
    }

    fn complete(&self, host: &Host, data: &[u8], flags: u32, length: u32) -> bool {
        let at = Self::ring(host, RX_RING) + self.receive_at.get() * 16;
        let command = host.dma_word(at);
        if command & OWNED == 0 {
            return false;
        }
        let address = u64::from(host.dma_word(at + 12)) << 32 | u64::from(host.dma_word(at + 8));
        host.dma_write(address, data);
        host.dma_put(at, command & RING_END | flags | length);
        Self::advance(&self.receive_at, command);
        true
    }

    fn deliver(&self, host: &Host, data: &[u8]) -> bool {
        self.complete(host, data, WHOLE, data.len() as u32 + 4)
    }
}

impl Chip for Nic {
    fn write(&self, host: &Host, at: usize, bytes: usize, value: u32) {
        match at {
            COMMAND if !self.stuck => host.set(at, bytes, value & !RESET),
            PHY_ACCESS | PHY_BUS | EXTENDED => host.set(at, bytes, value ^ OWNED),
            _ => host.set(at, bytes, value),
        }
        if at == self.doorbell && host.get(COMMAND, 1) & 4 != 0 {
            self.drain(host);
        }
    }
}

type Machine = (Rc<Host>, Rc<Nic>, Realtek<FakeBoard<Nic>>);

fn host_of(device: u16, revision: u32) -> Rc<Host> {
    let host = Host::new(realtek::register_bytes(device));
    host.set(TX_CONFIG, 4, revision << 20);
    host.set(0, 4, u32::from_le_bytes([MAC[0], MAC[1], MAC[2], MAC[3]]));
    host.set(4, 4, u32::from_le_bytes([MAC[4], MAC[5], 0, 0]));
    host
}

fn open(device: u16, revision: u32) -> Machine {
    let (host, chip) = (host_of(device, revision), Rc::new(Nic::new(device)));
    let board = FakeBoard {
        host: host.clone(),
        chip: chip.clone(),
    };
    let card = Realtek::open(board, device, Signal::Message, FALLBACK).unwrap();
    (host, chip, card)
}

#[test]
fn frames_travel_both_ways_through_many_ring_turns() {
    for (device, revision, _) in EVERY {
        let (host, chip, mut card) = open(device, revision);
        assert_eq!(card.station(), MAC);
        for round in 0..300usize {
            let data = frame(60 + round * 7 % (ETHERNET_MTU - 60), round as u8);
            assert!(chip.deliver(&host, &data));
            assert_eq!(card.take_frame().as_deref(), Some(&data[..]));
            assert_eq!(card.take_frame(), None);
            assert!(send(&mut card, &data));
            assert_eq!(chip.sent.borrow_mut().pop(), Some(data));
        }
        assert_eq!(host.violations.get(), 0);
    }
}

#[test]
fn short_frames_are_padded_with_zeroes() {
    for (device, revision, _) in EVERY {
        let (_, chip, mut card) = open(device, revision);
        (0..200u8).for_each(|seed| assert!(send(&mut card, &frame(1000, seed | 1))));
        assert!(send(&mut card, &frame(42, 9)));
        let sent = chip.sent.borrow_mut().pop().unwrap();
        assert_eq!((sent.len(), &sent[..42]), (60, &frame(42, 9)[..]));
        assert!(sent[42..].iter().all(|&byte| byte == 0));
    }
}

#[test]
fn an_oversized_frame_stays_inside_its_buffer() {
    for (device, revision, _) in EVERY {
        let (host, chip, mut card) = open(device, revision);
        assert!(chip.complete(&host, &frame(16 << 10, 7), 1 << 29, 0x3fff));
        assert!(chip.complete(&host, &frame(16 << 10, 7), WHOLE | 1 << 21, 0x3fff));
        assert!(chip.complete(&host, &[], WHOLE, 0));
        assert!(chip.complete(&host, &[], WHOLE, 3));
        assert!(chip.deliver(&host, &frame(100, 4)));
        assert_eq!(card.take_frame(), Some(frame(100, 4)));
        assert_eq!(host.violations.get(), 0);
    }
}

#[test]
fn unfinished_sends_are_never_overwritten() {
    for (device, revision, _) in EVERY {
        let (_, chip, mut card) = open(device, revision);
        chip.holds_sent.set(true);
        let sent = (0..200u8).take_while(|&seed| send(&mut card, &frame(64, seed))).count();
        assert_eq!(sent, 63);
        assert!(card.outgoing().is_none());
    }
}

#[test]
fn a_hostile_card_cannot_break_the_driver() {
    let mut noise = Noise(0x9e37_79b9_7f4a_7c15);
    for (device, revision, _) in EVERY {
        let (host, _, mut card) = open(device, revision);
        for _ in 0..5_000 {
            let (ring, entries) = if noise.next() & 1 == 0 {
                (RX_RING, 32)
            } else {
                (TX_RING, 64)
            };
            let at = Nic::ring(&host, ring) + u64::from(noise.next() % entries) * 16;
            host.dma_put(at, noise.next() & !(noise.next() & OWNED));
            if let Some(frame) = card.take_frame() {
                assert!((14..=16 << 10).contains(&frame.len()));
            }
            if let Some(out) = card.outgoing() {
                assert_eq!(out.len(), ETHERNET_MTU);
            }
            card.acknowledge();
        }
    }
}

#[test]
fn every_generation_is_recognised_and_ungated() {
    for (device, revision, generation) in EVERY {
        assert_eq!(Generation::of(device, revision << 20), Some(generation));
        let (host, _, card) = open(device, revision);
        assert_eq!(card.station(), MAC);
        assert_eq!(host.get(MISC, 4) & 1 << 19, 0);
        assert_eq!(host.get(COMMAND, 1), 0x0c);
    }
    assert_eq!(Generation::of(0x8125, 0x649 << 20), None);
    assert_eq!(Generation::of(0x8139, 0), None);
}

#[test]
fn a_card_that_never_leaves_reset_is_refused() {
    let chip = Nic {
        stuck: true,
        ..Nic::new(0x8168)
    };
    let board = FakeBoard {
        host: host_of(0x8168, 0x541),
        chip: Rc::new(chip),
    };
    let refused = Realtek::open(board, 0x8168, Signal::Polled, FALLBACK).err();
    assert_eq!(refused, Some(Fault::Unresponsive));
}
