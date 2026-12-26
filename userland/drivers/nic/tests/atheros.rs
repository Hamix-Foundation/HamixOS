mod support;

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use hxnic::atheros::{Atheros, EEPROM_WORDS, REGISTER_BYTES, detector};
use hxnic::wireless::Antenna;
use hxnic::{Fault, Station};
use support::{Chip, FakeBoard, Host, frame};

const COMMAND: usize = 0x0008;
const RECEIVE_FIRST: usize = 0x000c;
const TRANSMIT_FIRST: usize = 0x0800;
const TRANSMIT_START: usize = 0x0840;
const EEPROM: usize = 0x2000;
const EEPROM_END: usize = 0x3000;
const IDENTITY: usize = 0x4020;
const EEPROM_STATUS: usize = 0x407c;
const CLOCK_STATUS: usize = 0x7044;
const NETWORK_LOW: usize = 0x8008;
const AGC: usize = 0x9860;
const SYNTHESIZER: usize = 0x9874;
const BUS_GRANT: usize = 0x9c20;
const AR9285_REVISION_2: u32 = 0x000c_02ff;
const MAC: Station = [0x00, 0x15, 0xaf, 0x11, 0x22, 0x33];
const FALLBACK: Station = [2, 0, 0, 0, 0, 1];
const STATUS_GOOD: u32 = 3;
const STATUS_DAMAGED: u32 = 5;
const DESCRIPTORS: usize = 64;
const SAMPLE_OVERLAP: u8 = 2;
const SAMPLE_CHANNEL: u8 = 6;
const SAMPLE: [u8; 63] = [
    119, 133, 166, 5, 15, 20, 25, 35, 13, 23, 29, 37, 44, 18, 57, 94, 98, 115, 40, 60, 68, 108, 118, 6, 11, 13, 20, 30,
    16, 24, 33, 42, 47, 42, 61, 68, 112, 145, 39, 54, 64, 92, 105, 3, 13, 15, 24, 29, 11, 14, 21, 26, 34, 49, 68, 83,
    121, 142, 53, 97, 140, 177, 196,
];
const SAMPLE_EDGES: [u8; 4] = [11, 17, 58, 58];
const SAMPLE_VALUES: [u8; 128] = [
    22, 29, 36, 43, 50, 57, 64, 74, 86, 98, 111, 117, 124, 144, 56, 61, 67, 70, 72, 75, 77, 82, 87, 92, 92, 92, 92, 92,
    92, 92, 92, 92, 92, 92, 92, 92, 92, 92, 92, 92, 92, 92, 92, 92, 92, 92, 92, 92, 92, 92, 92, 92, 92, 92, 92, 92, 92,
    92, 92, 92, 92, 92, 92, 92, 92, 92, 92, 92, 92, 92, 92, 92, 92, 92, 92, 92, 92, 92, 92, 92, 92, 92, 92, 92, 92, 92,
    92, 92, 92, 92, 92, 92, 92, 92, 92, 92, 92, 92, 92, 92, 92, 92, 92, 92, 92, 92, 92, 92, 92, 92, 92, 92, 92, 92, 92,
    92, 92, 92, 92, 92, 92, 92, 92, 92, 92, 92, 92, 92,
];

fn eeprom() -> [u16; EEPROM_WORDS] {
    let mut bytes = [0u8; EEPROM_WORDS * 2];
    bytes[..2].copy_from_slice(&(EEPROM_WORDS as u16 * 2).to_le_bytes());
    bytes[4..6].copy_from_slice(&0xe003u16.to_le_bytes());
    bytes[12..18].copy_from_slice(&MAC);
    bytes[52 + 20] = 3;
    bytes[52 + 24] = SAMPLE_OVERLAP;
    bytes[52 + 37] = 3;
    bytes[120..183].copy_from_slice(&SAMPLE);
    bytes[183..188].copy_from_slice(&[112, 36, 36, 34, 32]);
    bytes[188] = 0xff;
    bytes[198..203].copy_from_slice(&[112, 34, 30, 28, 20]);
    bytes[203] = 0xff;
    let mut words: [u16; EEPROM_WORDS] = core::array::from_fn(|i| u16::from_le_bytes([bytes[2 * i], bytes[2 * i + 1]]));
    words[1] = words.iter().fold(0xffff, |sum, word| sum ^ word);
    words
}

struct Radio {
    words: [u16; EEPROM_WORDS],
    identity: u32,
    is_asleep: bool,
    never_calibrates: Cell<bool>,
    receive_at: Cell<u64>,
    received_at: Cell<u64>,
    transmit_at: Cell<u64>,
    sent: RefCell<Vec<(Vec<u8>, u32)>>,
}

impl Default for Radio {
    fn default() -> Self {
        Self {
            words: eeprom(),
            identity: AR9285_REVISION_2,
            is_asleep: false,
            never_calibrates: Cell::new(false),
            receive_at: Cell::new(0),
            received_at: Cell::new(0),
            transmit_at: Cell::new(0),
            sent: RefCell::default(),
        }
    }
}

impl Radio {
    fn drain(&self, host: &Host) {
        loop {
            let at = match self.transmit_at.get() {
                0 => host.get(TRANSMIT_FIRST, 4).into(),
                last => match host.dma_word(last) {
                    0 => return,
                    next => next.into(),
                },
            };
            let length = host.dma_word(at + 12) & 0xfff;
            assert_eq!(host.dma_word(at + 8) & 0xfff, length + 4);
            let data = host.dma_read(host.dma_word(at + 4).into(), length as usize);
            self.sent.borrow_mut().push((data, host.dma_word(at + 20)));
            host.dma_put(at + 92, 1);
            self.transmit_at.set(at);
        }
    }

    fn hear(&self, host: &Host, frame: &[u8], status: u32) -> bool {
        let at = self.receive_at.get();
        if at == 0 {
            return false;
        }
        let whole = [frame, &[0; 4]].concat();
        host.dma_write(host.dma_word(at + 4).into(), &whole);
        host.dma_put(at + 20, whole.len() as u32);
        host.dma_put(at + 32, 45 << 24);
        host.dma_put(at + 48, status);
        self.received_at.set(at);
        self.receive_at.set(host.dma_word(at).into());
        true
    }
}

impl Chip for Radio {
    fn read(&self, host: &Host, at: usize, bytes: usize) -> u32 {
        match at {
            EEPROM..EEPROM_END => {
                let word = (at - EEPROM) / 4;
                let value = match word {
                    0 => 0xa55a,
                    64.. => self.words.get(word - 64).copied().unwrap_or(0xffff),
                    _ => 0,
                };
                host.set(EEPROM_STATUS, 4, value.into());
                0
            }
            IDENTITY => self.identity,
            CLOCK_STATUS => match self.is_asleep {
                true => 4,
                false => 2,
            },
            BUS_GRANT => 1,
            AGC if !self.never_calibrates.get() => host.get(AGC, 4) & !3,
            _ => host.get(at, bytes),
        }
    }

    fn write(&self, host: &Host, at: usize, bytes: usize, value: u32) {
        host.set(at, bytes, value);
        match at {
            COMMAND if value & 0x20 != 0 => {
                host.set(COMMAND, 4, 0);
                self.receive_at.set(0);
                self.received_at.set(0);
            }
            COMMAND if self.receive_at.get() == 0 && self.received_at.get() != 0 => {
                self.receive_at.set(host.dma_word(self.received_at.get()).into());
            }
            RECEIVE_FIRST => self.receive_at.set(value.into()),
            TRANSMIT_FIRST => self.transmit_at.set(0),
            TRANSMIT_START if value != 0 => self.drain(host),
            _ => {}
        }
    }
}

type Card = Atheros<FakeBoard<Radio>>;

fn open(radio: Radio) -> Result<(Card, Rc<Host>, Rc<Radio>), Fault> {
    let (host, chip) = (Host::low(REGISTER_BYTES), Rc::new(radio));
    let board = FakeBoard {
        host: host.clone(),
        chip: chip.clone(),
    };
    Atheros::open(board, FALLBACK).map(|card| (card, host, chip))
}

fn data(length: usize, seed: u8) -> Vec<u8> {
    let mut bytes = frame(length, seed);
    bytes[..5].copy_from_slice(&[0x08, 0x01, 0, 0, 0x06]);
    bytes
}

#[test]
fn power_curve_matches_the_reference() {
    let found = detector(&eeprom(), SAMPLE_CHANNEL, 0).unwrap();
    assert_eq!(found.boundaries, SAMPLE_EDGES);
    assert_eq!(found.values, SAMPLE_VALUES);
}

#[test]
fn station_comes_from_the_chip() {
    let (card, host, _) = open(Radio::default()).ok().unwrap();
    assert_eq!(card.station(), MAC);
    assert_eq!(host.get(0x8000, 4), 0x11af_1500);
    assert_eq!(host.get(0x8004, 2), 0x3322);
}

#[test]
fn transmit_power_is_limited() {
    let (_, host, _) = open(Radio::default()).ok().unwrap();
    assert_eq!(host.get(0x9934, 4), 0x2828_2828);
    assert_eq!(host.get(0x9938, 4), 0x1e26_2828);
}

#[test]
fn unusable_chips_are_refused() {
    let mut damaged = Radio::default();
    damaged.words[40] ^= 1;
    assert_eq!(open(damaged).err(), Some(Fault::Unsupported));
    let other = Radio {
        identity: 0x0008_02ff,
        ..Radio::default()
    };
    assert_eq!(open(other).err(), Some(Fault::Unsupported));
    let asleep = Radio {
        is_asleep: true,
        ..Radio::default()
    };
    assert_eq!(open(asleep).err(), Some(Fault::Unresponsive));
    let stuck = Radio::default();
    stuck.never_calibrates.set(true);
    assert_eq!(open(stuck).err(), Some(Fault::Unresponsive));
}

#[test]
fn memory_out_of_reach_is_refused() {
    let (host, chip) = (Host::new(REGISTER_BYTES), Rc::new(Radio::default()));
    let board = FakeBoard { host, chip };
    assert_eq!(Atheros::open(board, FALLBACK).err(), Some(Fault::Unsupported));
}

#[test]
fn frames_leave_in_order() {
    let (mut card, host, radio) = open(Radio::default()).ok().unwrap();
    let frames: Vec<_> = (0..200).map(|i| data(24 + i * 7, i as u8)).collect();
    for sent in &frames {
        assert!(card.can_transmit());
        assert!(card.transmit(sent));
    }
    let sent = radio.sent.borrow();
    assert!(sent.iter().map(|(bytes, _)| bytes).eq(&frames));
    assert!(sent.iter().all(|&(_, rates)| rates == 0x1a18_090c));
    assert_eq!(host.violations.get(), 0);
    assert!(!card.transmit(&frame(10, 0)));
    assert!(!card.transmit(&data(2100, 0)));
}

#[test]
fn a_header_with_service_bits_is_aligned() {
    let (mut card, host, radio) = open(Radio::default()).ok().unwrap();
    let mut whole = data(80, 3);
    whole[0] = 0x88;
    assert!(card.transmit(&whole));
    let padded = [&whole[..26], &[0, 0], &whole[26..]].concat();
    assert_eq!(radio.sent.borrow()[0].0, padded);
    assert!(radio.hear(&host, &padded, STATUS_GOOD));
    assert_eq!(card.receive().map(|(bytes, _)| bytes), Some(whole));
}

#[test]
fn received_frames_keep_their_order_around_the_ring() {
    let (mut card, host, radio) = open(Radio::default()).ok().unwrap();
    for i in 0..500usize {
        let sent = data(24 + i % 1500, i as u8);
        assert!(radio.hear(&host, &sent, STATUS_GOOD));
        assert_eq!(card.receive(), Some((sent, -50)));
        assert_eq!(card.receive(), None);
    }
    assert_eq!(host.violations.get(), 0);
}

#[test]
fn an_overrun_loses_frames_but_not_reception() {
    let (mut card, host, radio) = open(Radio::default()).ok().unwrap();
    for round in 0..5u8 {
        let heard = (0..DESCRIPTORS * 2)
            .take_while(|&i| radio.hear(&host, &data(40, i as u8), STATUS_GOOD))
            .count();
        assert!(heard >= DESCRIPTORS - 1, "round {round}");
        for i in 0..heard {
            assert_eq!(card.receive().map(|(bytes, _)| bytes), Some(data(40, i as u8)));
        }
        assert_eq!(card.receive(), None);
    }
}

#[test]
fn damaged_frames_are_dropped() {
    let (mut card, host, radio) = open(Radio::default()).ok().unwrap();
    assert!(radio.hear(&host, &data(60, 1), STATUS_DAMAGED));
    assert!(radio.hear(&host, &data(60, 2), STATUS_GOOD));
    assert_eq!(card.receive().map(|(bytes, _)| bytes), Some(data(60, 2)));
    assert_eq!(card.receive(), None);
}

#[test]
fn tuning_moves_the_synthesizer_and_keeps_the_card_working() {
    let (mut card, host, radio) = open(Radio::default()).ok().unwrap();
    for channel in [6u8, 11, 13, 1] {
        assert!(card.transmit(&data(50, channel)));
        card.tune(channel);
        let frequency = 2407 + 5 * u32::from(channel);
        assert_eq!(host.get(SYNTHESIZER, 4) & 0x0fff_ffff, (frequency << 16) / 15);
        assert!(radio.hear(&host, &data(70, channel), STATUS_GOOD));
        assert_eq!(card.receive().map(|(bytes, _)| bytes), Some(data(70, channel)));
    }
    let before = host.get(SYNTHESIZER, 4);
    card.tune(40);
    assert_eq!(host.get(SYNTHESIZER, 4), before);
    assert_eq!(radio.sent.borrow().len(), 4);
}

#[test]
fn the_followed_network_reaches_the_chip() {
    let (mut card, host, _) = open(Radio::default()).ok().unwrap();
    card.follow(Some([1, 2, 3, 4, 5, 6]));
    assert_eq!(host.get(NETWORK_LOW, 4), 0x0403_0201);
    card.follow(None);
    assert_eq!(host.get(NETWORK_LOW, 4), 0);
}
