mod support;

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use hxnic::intel::{self, Family, Intel};
use hxnic::{Card, ETHERNET_MTU, Fault, Signal, Station};
use support::{Chip, FakeBoard, Host, Noise, frame, send};

const CTRL: usize = 0x0;
const STATUS: usize = 0x8;
const MDIC: usize = 0x20;
const ICR: usize = 0xc0;
const IMS: usize = 0xd0;
const RCTL: usize = 0x100;
const RX: usize = 0x2800;
const TX: usize = 0x3800;
const RAL0: usize = 0x5400;
const HEAD: usize = 0x10;
const TAIL: usize = 0x18;
const RESET: u32 = 1 << 26;
const ENTRIES: u32 = 64;
const MAC: Station = [0x52, 0x54, 0, 0x12, 0x34, 0x56];
const FALLBACK: Station = [2, 1, 1, 1, 1, 1];
const E1000: u16 = 0x100e;
const E1000E: u16 = 0x10d3;
const I219: u16 = 0x156f;
const IGB: u16 = 0x10c9;
const IGC: u16 = 0x15f3;
const EVERY: [u16; 5] = [E1000, E1000E, I219, IGB, IGC];

struct Nic {
    advanced: bool,
    dead: Cell<bool>,
    stuck: bool,
    holds_sent: Cell<bool>,
    sent: RefCell<Vec<Vec<u8>>>,
}

impl Nic {
    fn new(device: u16) -> Self {
        Self {
            advanced: [IGB, IGC].contains(&device),
            dead: Cell::new(false),
            stuck: false,
            holds_sent: Cell::new(false),
            sent: RefCell::default(),
        }
    }

    fn descriptor(host: &Host, base: usize, index: u32) -> u64 {
        (u64::from(host.get(base + 4, 4)) << 32 | u64::from(host.get(base, 4))) + u64::from(index) * 16
    }

    fn drain(&self, host: &Host) {
        while host.get(TX + HEAD, 4) != host.get(TX + TAIL, 4) {
            let head = host.get(TX + HEAD, 4);
            let at = Self::descriptor(host, TX, head);
            let address = u64::from(host.dma_word(at + 4)) << 32 | u64::from(host.dma_word(at));
            let command = host.dma_word(at + 8);
            assert_eq!(command >> 29 & 1 != 0, self.advanced);
            self.sent
                .borrow_mut()
                .push(host.dma_read(address, (command & 0xffff) as usize));
            if !self.holds_sent.get() {
                host.dma_put(at + 12, 1);
            }
            host.set(TX + HEAD, 4, (head + 1) % ENTRIES);
        }
    }

    fn complete(&self, host: &Host, data: &[u8], status: u32, length: u32) -> bool {
        let head = host.get(RX + HEAD, 4);
        if head == host.get(RX + TAIL, 4) || host.get(RCTL, 4) & 2 == 0 {
            return false;
        }
        let at = Self::descriptor(host, RX, head);
        let address = u64::from(host.dma_word(at + 4)) << 32 | u64::from(host.dma_word(at));
        host.dma_write(address, data);
        let (status_at, length_at) = if self.advanced { (8, 12) } else { (12, 8) };
        host.dma_put(at + length_at, length);
        host.dma_put(at + status_at, status);
        host.set(RX + HEAD, 4, (head + 1) % ENTRIES);
        true
    }

    fn deliver(&self, host: &Host, data: &[u8]) -> bool {
        self.complete(host, data, 0b11, data.len() as u32)
    }
}

impl Chip for Nic {
    fn read(&self, host: &Host, at: usize, bytes: usize) -> u32 {
        match self.dead.get() {
            true => u32::MAX,
            false => host.get(at, bytes),
        }
    }

    fn write(&self, host: &Host, at: usize, bytes: usize, value: u32) {
        match at {
            CTRL if value & RESET != 0 && !self.stuck => {
                host.set(RAL0, 4, u32::from_le_bytes([MAC[0], MAC[1], MAC[2], MAC[3]]));
                host.set(RAL0 + 4, 4, u32::from_le_bytes([MAC[4], MAC[5], 0, 0x80]));
                host.set(CTRL, 4, value & !RESET);
            }
            MDIC => host.set(MDIC, 4, value | 1 << 28),
            ICR => host.set(ICR, 4, host.get(ICR, 4) & !value),
            _ => host.set(at, bytes, value),
        }
        if at == TX + TAIL {
            self.drain(host);
        }
    }
}

type Machine = (Rc<Host>, Rc<Nic>, Intel<FakeBoard<Nic>>);

fn open(device: u16) -> Machine {
    let (host, chip) = (Host::new(intel::REGISTER_BYTES), Rc::new(Nic::new(device)));
    let board = FakeBoard {
        host: host.clone(),
        chip: chip.clone(),
    };
    let card = Intel::open(board, device, Signal::MessageTable, FALLBACK).unwrap();
    (host, chip, card)
}

#[test]
fn frames_travel_both_ways_through_many_ring_turns() {
    for device in EVERY {
        let (host, chip, mut card) = open(device);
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
fn a_full_receive_ring_keeps_order_and_recovers() {
    for device in EVERY {
        let (host, chip, mut card) = open(device);
        for _ in 0..3 {
            let accepted = (0..100u8)
                .take_while(|&seed| chip.deliver(&host, &frame(100, seed)))
                .count();
            assert_eq!(accepted, ENTRIES as usize - 1);
            for seed in 0..accepted {
                assert_eq!(card.take_frame(), Some(frame(100, seed as u8)));
            }
            assert_eq!(card.take_frame(), None);
        }
    }
}

#[test]
fn unfinished_sends_are_never_overwritten() {
    for device in EVERY {
        let (_, chip, mut card) = open(device);
        chip.holds_sent.set(true);
        let sent = (0..200u8).take_while(|&seed| send(&mut card, &frame(64, seed))).count();
        assert_eq!(sent, ENTRIES as usize - 1);
        assert!(card.outgoing().is_none());
        card.submit(64);
        assert_eq!(chip.sent.borrow().len(), sent);
    }
}

#[test]
fn damaged_split_and_impossible_frames_are_dropped() {
    for device in EVERY {
        let (host, chip, mut card) = open(device);
        let error = if chip.advanced { 1 << 31 } else { 1 << 15 };
        assert!(chip.complete(&host, &frame(100, 1), 0b11 | error, 100));
        assert!(chip.complete(&host, &frame(2048, 2), 0b01, 2048));
        assert!(chip.complete(&host, &frame(100, 3), 0b11, 100));
        assert!(chip.complete(&host, &[], 0b11, 0));
        assert!(chip.complete(&host, &[], 0b11, 13));
        assert!(chip.complete(&host, &[], 0b11, 0xffff));
        assert!(chip.deliver(&host, &frame(100, 4)));
        assert_eq!(card.take_frame(), Some(frame(100, 4)));
        assert_eq!(card.take_frame(), None);
    }
}

#[test]
fn a_hostile_card_cannot_break_the_driver() {
    let mut noise = Noise(0x9e37_79b9_7f4a_7c15);
    for device in EVERY {
        let (host, _, mut card) = open(device);
        for _ in 0..20_000 {
            let base = if noise.next() & 1 == 0 { RX } else { TX };
            let at = Nic::descriptor(&host, base, noise.next() % ENTRIES) + u64::from(noise.next() % 4) * 4;
            host.dma_put(at, noise.next());
            if let Some(frame) = card.take_frame() {
                assert!((14..=2048).contains(&frame.len()));
            }
            send(&mut card, &frame(64, 0));
            card.acknowledge();
        }
    }
}

#[test]
fn dead_and_unknown_cards_are_refused() {
    let host = Host::new(intel::REGISTER_BYTES);
    let board = |chip: Nic| FakeBoard {
        host: host.clone(),
        chip: Rc::new(chip),
    };
    let dead = Nic::new(E1000E);
    dead.dead.set(true);
    let refused = Intel::open(board(dead), E1000E, Signal::Polled, FALLBACK).err();
    assert_eq!(refused, Some(Fault::Unresponsive));
    let stuck = Nic {
        stuck: true,
        ..Nic::new(E1000E)
    };
    let refused = Intel::open(board(stuck), E1000E, Signal::Polled, FALLBACK).err();
    assert_eq!(refused, Some(Fault::Unresponsive));
    let refused = Intel::open(board(Nic::new(0x10fb)), 0x10fb, Signal::Polled, FALLBACK).err();
    assert_eq!(refused, Some(Fault::Unsupported));
}

#[test]
fn a_card_that_leaves_the_bus_loses_its_carrier() {
    let (host, chip, card) = open(I219);
    host.set(STATUS, 4, 2);
    assert!(card.carrier());
    chip.dead.set(true);
    assert!(!card.carrier());
}

#[test]
fn a_mask_the_card_cleared_is_set_again() {
    for device in EVERY {
        let (host, _, mut card) = open(device);
        let armed = host.get(IMS, 4);
        assert_ne!(armed, 0);
        host.set(IMS, 4, 0);
        card.acknowledge();
        assert_eq!(host.get(IMS, 4), armed);
    }
}

#[test]
fn a_missing_link_is_negotiated_and_a_live_one_is_left_alone() {
    for (status, negotiates) in [(0, true), (2, false)] {
        let host = Host::new(intel::REGISTER_BYTES);
        host.set(STATUS, 4, status);
        let board = FakeBoard {
            host: host.clone(),
            chip: Rc::new(Nic::new(IGB)),
        };
        let card = Intel::open(board, IGB, Signal::Polled, FALLBACK).unwrap();
        assert_eq!(card.carrier(), !negotiates);
        let restart = |&(at, value): &(usize, u32)| at == MDIC && value & 1 << 26 != 0 && value & 1 << 9 != 0;
        assert_eq!(host.writes.borrow().iter().any(restart), negotiates);
    }
}

#[test]
fn closing_stops_the_receiver() {
    let (host, chip, card) = open(IGC);
    drop(card);
    assert!(!chip.deliver(&host, &frame(64, 0)));
}

#[test]
fn families_do_not_overlap() {
    let known = (0..=u16::MAX).filter(|&device| Family::of(device).is_some()).count();
    assert_eq!(known, 19 + 12 + 29 + 53 + 9 + 7);
}
