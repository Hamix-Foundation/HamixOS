mod support;

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::rc::Rc;

use hxnic::intel_wireless::firmware::{Firmware, Kind, Malformed};
use hxnic::intel_wireless::{IntelWireless, REGISTER_BYTES};
use hxnic::wireless::Antenna;
use hxnic::{Signal, Station};
use support::{Chip, FakeBoard, Host, Noise};

const CAUSES: usize = 0x008;
const CAUSE_MASK: usize = 0x00c;
const RESET: usize = 0x020;
const CONTROL: usize = 0x024;
const PERIPHERY_WRITE_ADDRESS: usize = 0x444;
const PERIPHERY_READ_ADDRESS: usize = 0x448;
const PERIPHERY_READ: usize = 0x450;
const QUEUE_POINTER: usize = 0x460;
const LOAD_DESCRIPTOR: usize = 0x1948;
const LOAD_TARGET: usize = 0x19c8;
const QUEUE_BASES: usize = 0x19d0;
const LOADED_SECTIONS: usize = 0x1af0;
const RECEIVE_STATUS_BASE: usize = 0x1bc0;
const RECEIVE_BASE: usize = 0x1bc4;
const RECEIVE_STATUS: usize = 0x1c44;
const LOAD_CONTROL: usize = 0x1e20;
const TRANSMIT_STATUS: usize = 0x1eb0;
const ENABLE: u32 = 0x8000_0000;
const TRANSFERRED: u32 = 1 << 27;
const SOFTWARE_ERROR: u32 = 1 << 25;
const RESET_ALL: u32 = 0x80;
const CLOCK_READY: u32 = 1;
const RADIO_ALLOWED: u32 = 0x0800_0000;
const STATION_HIGH: u32 = 0x3080;
const STATION_LOW: u32 = 0x3084;
const SCHEDULER_BASE: u32 = 0x1000;
const UNASKED: u8 = 0x80;

const ALIVE: u16 = 0x01;
const STARTED: u16 = 0x04;
const CHANNEL_CONTEXT: u16 = 0x08;
const SCANNED: u16 = 0x0f;
const STATION: u16 = 0x18;
const REMOVE_STATION: u16 = 0x19;
const TRANSMIT: u16 = 0x1c;
const FLUSH: u16 = 0x1e;
const NETWORK_CONTEXT: u16 = 0x28;
const TIME_EVENT: u16 = 0x29;
const BINDING: u16 = 0x2b;
const QUOTA: u16 = 0x2c;
const RATES: u16 = 0x4e;
const RADIO_CONFIGURATION: u16 = 0x6a;
const CALIBRATION_RESULT: u16 = 0x6b;
const CALIBRATION: u16 = 0x6c;
const STORED: u16 = 0x88;
const SIGNAL: u16 = 0xc0;
const FRAME: u16 = 0xc1;
const COUNTRY: u16 = 0xc8;
const SCAN: u16 = 0x10d;
const PAGING: u16 = 0x14f;

const MAC: Station = [0x00, 0x28, 0xf8, 0x11, 0x22, 0x33];
const FALLBACK: Station = [2, 0, 0, 0, 0, 1];
const NETWORK: Station = [0x10, 0x20, 0x30, 0x40, 0x50, 0x60];
const SCAN_CHANNELS: usize = 40;
const START_CODE: [u8; 12] = [7; 12];

fn record(kind: u32, body: &[u8]) -> Vec<u8> {
    let mut record = [kind.to_le_bytes(), (body.len() as u32).to_le_bytes()].concat();
    record.extend_from_slice(body);
    record.resize(record.len().next_multiple_of(4), 0);
    record
}

fn words(values: &[u32]) -> Vec<u8> {
    values.iter().flat_map(|value| value.to_le_bytes()).collect()
}

fn runtime_code() -> Vec<u8> {
    support::frame(0x8000 + 100, 9)
}

fn image() -> Vec<u8> {
    let section = |address: u32, data: &[u8]| [&address.to_le_bytes(), data].concat();
    let mut image = words(&[0, 0x0a4c_5749]);
    image.resize(88, 0);
    let paged = support::frame(9 * 4096, 3);
    for (kind, body) in [
        (18, words(&[1 << 4])),
        (20, section(0x0040_4000, &START_CODE)),
        (20, section(0xffff_cccc, &[0; 4])),
        (20, section(0x0040_8000, &START_CODE)),
        (19, section(0x0040_4000, &runtime_code())),
        (19, section(0xffff_cccc, &[0; 4])),
        (19, section(0x0004_0000, &START_CODE)),
        (19, section(0xaaaa_bbbb, &[0; 4])),
        (19, section(0, &[5; 256])),
        (19, section(0x0100_0000, &paged)),
        (22, words(&[0, 11, 12])),
        (22, words(&[1, 21, 22])),
        (23, words(&[0x0033_0002])),
        (29, words(&[0, 1 << 30])),
        (29, words(&[1, 1 << 0 | 1 << 6])),
        (30, words(&[0, 1 << 2 | 1 << 12])),
        (30, words(&[2, 1 << 9])),
        (31, words(&[SCAN_CHANNELS as u32])),
        (32, words(&[paged.len() as u32])),
    ] {
        image.extend_from_slice(&record(kind, &body));
    }
    image
}

#[derive(Default)]
struct Model {
    loads: RefCell<Vec<(u32, Vec<u8>)>>,
    orders: RefCell<Vec<(u16, Vec<u8>)>>,
    sent: RefCell<Vec<Vec<u8>>>,
    pointers: RefCell<[usize; 31]>,
    filled: Cell<usize>,
    images_started: Cell<usize>,
    air: RefCell<VecDeque<Vec<u8>>>,
    refuses: Cell<Option<u16>>,
    loses_frames: Cell<bool>,
    keeps_frames: Cell<bool>,
    is_silenced: Cell<bool>,
}

impl Model {
    fn deliver(&self, host: &Host, code: u16, place: (u8, u8), body: &[u8]) {
        let slot = self.filled.get();
        let base = u64::from(host.get(RECEIVE_BASE, 4)) << 8;
        let buffer = u64::from(host.dma_word(base + slot as u64 * 4)) << 8;
        let [opcode, group] = code.to_le_bytes();
        let mut packet = words(&[body.len() as u32 + 4]);
        packet.extend_from_slice(&[opcode, group, place.1, place.0]);
        packet.extend_from_slice(body);
        packet.extend_from_slice(&0x5555_0000u32.to_le_bytes());
        packet.resize(packet.len().next_multiple_of(64) + 4, 0);
        let end = (body.len() + 8).next_multiple_of(64);
        packet[end..end + 4].copy_from_slice(&0x5555_0000u32.to_le_bytes());
        host.dma_write(buffer, &packet);
        self.filled.set((slot + 1) % 256);
        let status = u64::from(host.get(RECEIVE_STATUS_BASE, 4)) << 4;
        host.dma_put(status, self.filled.get() as u32);
    }

    fn tell(&self, host: &Host, code: u16, body: &[u8]) {
        self.deliver(host, code, (UNASKED, 0), body);
    }

    fn hear(&self, host: &Host, frame: &[u8]) {
        let mut signal = [0; 68];
        signal[4..8].copy_from_slice(&5000u32.to_le_bytes());
        signal[28..31].copy_from_slice(&[60, 47, 0]);
        self.tell(host, SIGNAL, &signal);
        let length = (frame.len() as u16).to_le_bytes();
        let body = [&length, &[0; 2], frame, &3u32.to_le_bytes()].concat();
        self.tell(host, FRAME, &body);
    }

    fn stored(section: u16) -> Vec<u8> {
        match section {
            1 => vec![0x40, 0x0e],
            3 => {
                let mut rules = vec![0; 0x507 * 2 + 2];
                rules[0x507 * 2] = 1;
                rules
            }
            12 => vec![0, 0, 0, 0x33],
            _ => Vec::new(),
        }
    }

    fn answer(&self, host: &Host, code: u16, payload: &[u8]) -> Vec<u8> {
        let half = |at: usize| u16::from_le_bytes([payload[at], payload[at + 1]]);
        match code {
            STATION => words(&[1]),
            TIME_EVENT => words(&[0, 0, 77, 0]),
            STORED => {
                let all = Self::stored(half(2));
                let part: Vec<u8> = all.into_iter().skip(half(4).into()).take(half(6).into()).collect();
                let header = [half(4), part.len() as u16, 0, 0];
                let header = header.into_iter().flat_map(u16::to_le_bytes);
                header.chain(part).collect()
            }
            FLUSH => {
                self.complete(host);
                words(&[0])
            }
            _ => words(&[0]),
        }
    }

    fn follow_up(&self, host: &Host, code: u16) {
        match code {
            RADIO_CONFIGURATION if self.images_started.get() % 3 == 2 => {
                self.tell(host, CALIBRATION_RESULT, &[1, 0, 2, 0, 0xaa, 0xbb]);
                self.tell(host, CALIBRATION_RESULT, &[4, 0, 3, 0, 1, 0, 0xcc]);
                self.tell(host, CALIBRATION_RESULT, &[4, 0, 200, 0, 1, 0]);
                self.tell(host, STARTED, &[]);
            }
            SCAN if !self.is_silenced.get() => {
                for frame in self.air.borrow_mut().drain(..) {
                    self.hear(host, &frame);
                }
                self.tell(host, SCANNED, &[0; 16]);
            }
            _ => {}
        }
    }

    fn complete(&self, host: &Host) {
        let next = self.pointers.borrow()[5];
        let mut body = [0; 40];
        body[0] = 1;
        body[3] = if self.loses_frames.get() { 5 } else { 0 };
        body[36] = if self.loses_frames.get() { 0x83 } else { 1 };
        let body = [&body[..], &(next as u32).to_le_bytes()].concat();
        self.deliver(host, TRANSMIT, (5, 0), &body);
    }

    fn gather(&self, host: &Host, queue: usize, index: usize) -> Vec<u8> {
        let ring = u64::from(host.get(QUEUE_BASES + queue * 4, 4)) << 8;
        let entry = host.dma_read(ring + index as u64 * 128, 128);
        let pieces = entry[4..].chunks(6).take(entry[3].into());
        pieces
            .flat_map(|piece| {
                let low = u32::from_le_bytes([piece[0], piece[1], piece[2], piece[3]]);
                let shape = u16::from_le_bytes([piece[4], piece[5]]);
                host.dma_read(u64::from(low) | u64::from(shape & 0xf) << 32, (shape >> 4).into())
            })
            .collect()
    }

    fn advance(&self, host: &Host, queue: usize, until: usize) {
        loop {
            let index = self.pointers.borrow()[queue];
            if index == until {
                return;
            }
            self.pointers.borrow_mut()[queue] = (index + 1) % 256;
            let bytes = self.gather(host, queue, index);
            assert_eq!((bytes[2], bytes[3]), (index as u8, queue as u8));
            if queue != 0 {
                self.sent.borrow_mut().push(bytes);
                if !self.keeps_frames.get() {
                    self.complete(host);
                }
                continue;
            }
            let code = u16::from_le_bytes([bytes[0], bytes[1]]);
            let payload = if bytes[1] == 0 {
                &bytes[4..]
            } else {
                assert_eq!(usize::from(u16::from_le_bytes([bytes[4], bytes[5]])), bytes.len() - 8);
                &bytes[8..]
            };
            self.orders.borrow_mut().push((code, payload.to_vec()));
            if self.refuses.get() == Some(code) {
                self.deliver(host, code | 0x4000, (0, index as u8), &[0; 4]);
                continue;
            }
            let answer = self.answer(host, code, payload);
            self.deliver(host, code, (0, index as u8), &answer);
            self.follow_up(host, code);
        }
    }

    fn codes(&self) -> Vec<u16> {
        self.orders.borrow().iter().map(|(code, _)| *code).collect()
    }

    fn last(&self, code: u16) -> Vec<u8> {
        let orders = self.orders.borrow();
        let found = orders.iter().rev().find(|(of, _)| *of == code);
        found.map(|(_, payload)| payload.clone()).unwrap()
    }
}

impl Chip for Model {
    fn read(&self, host: &Host, at: usize, bytes: usize) -> u32 {
        match at {
            CONTROL => host.get(at, bytes) | CLOCK_READY | RADIO_ALLOWED,
            RESET => 0x100,
            RECEIVE_STATUS | TRANSMIT_STATUS => 0xffff_ffff,
            PERIPHERY_READ => match host.get(PERIPHERY_READ_ADDRESS, 4) & 0xffff {
                STATION_HIGH => u32::from_be_bytes([MAC[0], MAC[1], MAC[2], MAC[3]]),
                STATION_LOW => u32::from_be_bytes([0, 0, MAC[4], MAC[5]]),
                _ => 0,
            },
            _ => host.get(at, bytes),
        }
    }

    fn write(&self, host: &Host, at: usize, bytes: usize, value: u32) {
        match at {
            CAUSES => return host.set(at, 4, host.get(at, 4) & !value),
            RESET if value & RESET_ALL != 0 => {
                self.filled.set(0);
                host.set(LOADED_SECTIONS, 4, 0);
                *self.pointers.borrow_mut() = [0; 31];
            }
            _ => {}
        }
        host.set(at, bytes, value);
        match at {
            LOAD_CONTROL if value & ENABLE != 0 => {
                let shape = host.get(LOAD_DESCRIPTOR + 4, 4);
                let source = u64::from(host.get(LOAD_DESCRIPTOR, 4)) | u64::from(shape & 0xf) << 32;
                let data = host.dma_read(source, (shape >> 4) as usize);
                self.loads.borrow_mut().push((host.get(LOAD_TARGET, 4), data));
                let shown = TRANSFERRED & host.get(CAUSE_MASK, 4);
                assert_ne!(shown, 0, "the card hides the causes that are masked");
                host.set(CAUSES, 4, host.get(CAUSES, 4) | shown);
            }
            LOADED_SECTIONS if value == 0xffff_ffff => {
                self.images_started.set(self.images_started.get() + 1);
                let mut body = [0; 48];
                body[..2].copy_from_slice(&0xcafeu16.to_le_bytes());
                body[40..44].copy_from_slice(&SCHEDULER_BASE.to_le_bytes());
                self.tell(host, ALIVE, &body);
            }
            QUEUE_POINTER => self.advance(host, (value >> 8) as usize, (value & 0xff) as usize),
            PERIPHERY_WRITE_ADDRESS => assert_eq!(value >> 24, 3),
            _ => {}
        }
    }
}

type Card = IntelWireless<FakeBoard<Model>>;

fn card() -> (Card, Rc<Model>, Rc<Host>) {
    let (host, chip) = (Host::new(REGISTER_BYTES), Rc::new(Model::default()));
    let board = FakeBoard {
        host: host.clone(),
        chip: chip.clone(),
    };
    let card = IntelWireless::open(board, Signal::Message, image(), FALLBACK).unwrap();
    assert_eq!(host.violations.get(), 0);
    (card, chip, host)
}

fn header(kind: u8) -> Vec<u8> {
    [&[kind, 0, 0, 0][..], &MAC, &NETWORK, &NETWORK, &[0, 0]].concat()
}

fn beacon() -> Vec<u8> {
    let fixed = [&7_000_000u64.to_le_bytes()[..], &[100, 0], &[0x20, 0x04]].concat();
    [header(0x80), fixed, vec![0, 1, b'x', 5, 4, 1, 3, 0, 0]].concat()
}

fn association(status: u8) -> Vec<u8> {
    [header(0x10), vec![1, 0, status, 0, 5, 0xc0, 0]].concat()
}

fn data() -> Vec<u8> {
    let mut frame = vec![0x88, 0x01, 0, 0];
    frame.extend_from_slice(&[NETWORK, MAC, NETWORK].concat());
    frame.extend_from_slice(&[0, 0, 0, 0]);
    frame.extend_from_slice(&support::frame(300, 4));
    frame
}

fn joined() -> (Card, Rc<Model>, Rc<Host>) {
    let (mut card, chip, host) = card();
    card.tune(6);
    card.follow(Some(NETWORK));
    chip.hear(&host, &association(0));
    chip.hear(&host, &beacon());
    assert!(card.can_transmit());
    (card, chip, host)
}

#[test]
fn starts_both_images_and_carries_the_calibration_over() {
    let (card, chip, host) = card();
    assert_eq!(card.station(), MAC);
    assert_eq!(chip.images_started.get(), 3);
    let loads = chip.loads.borrow();
    let runtime = runtime_code();
    let last = &loads[loads.len() - 3..];
    assert_eq!(last[0], (0x0040_4000, runtime[..0x8000].to_vec()));
    assert_eq!(last[1], (0x0040_c000, runtime[0x8000..].to_vec()));
    assert_eq!(last[2], (0x0004_0000, START_CODE.to_vec()));
    let orders = chip.orders.borrow();
    let carried: Vec<_> = orders.iter().filter(|(code, _)| *code == CALIBRATION).collect();
    assert_eq!(carried.len(), 2);
    assert_eq!(carried[0].1, [1, 0, 2, 0, 0xaa, 0xbb]);
    assert_eq!(carried[1].1, [4, 0, 3, 0, 1, 0, 0xcc]);
    drop(orders);
    assert_eq!(chip.last(RADIO_CONFIGURATION), words(&[0x0033_0002, 11, 12]));
    assert!(chip.codes().contains(&COUNTRY));
    assert_eq!(host.violations.get(), 0);
}

#[test]
fn hands_the_paged_code_over() {
    let (_card, chip, host) = card();
    let order = chip.last(PAGING);
    assert_eq!(order.len(), 144);
    let word = |at: usize| u32::from_le_bytes(order[at * 4..][..4].try_into().unwrap());
    assert_eq!((word(0), word(1), word(2)), (1 << 9 | 1 << 8 | 1, 15, 2));
    let block = |index: usize| u64::from(word(3 + index)) << 12;
    let paged = support::frame(9 * 4096, 3);
    assert_eq!(host.dma_read(block(0), 256), [5; 256]);
    assert_eq!(host.dma_read(block(1), 0x8000), paged[..0x8000]);
    assert_eq!(host.dma_read(block(2), 4096), paged[0x8000..]);
}

#[test]
fn orders_have_the_sizes_of_the_firmware() {
    let (mut card, chip, _) = joined();
    card.follow(None);
    card.tune(3);
    let sizes = [
        (CHANNEL_CONTEXT, 36),
        (STATION, 48),
        (NETWORK_CONTEXT, 148),
        (TIME_EVENT, 36),
        (BINDING, 24),
        (QUOTA, 64),
        (RATES, 88),
        (0xd0, 12),
        (0xd1, 92),
        (0xd2, 44),
        (0xa9, 40),
        (0x1d, 12),
        (COUNTRY, 28),
        (0x404, 20),
        (0x10c, 36 + SCAN_CHANNELS),
        (SCAN, 48 + SCAN_CHANNELS * 8 + 1220),
    ];
    for (code, size) in sizes {
        for (_, payload) in chip.orders.borrow().iter().filter(|(of, _)| *of == code) {
            assert_eq!(payload.len(), size, "{code:#x}");
        }
        assert!(chip.codes().contains(&code), "{code:#x}");
    }
}

#[test]
fn hears_networks_while_scanning() {
    let (mut card, chip, _) = card();
    chip.air.borrow_mut().push_back(beacon());
    card.tune(6);
    assert_eq!(chip.last(SCAN)[52], 6);
    assert_eq!(card.receive(), Some((beacon(), -47)));
    assert_eq!(card.receive(), None);
    assert!(!card.transmit(&header(0x40)));
}

#[test]
fn joins_a_network_and_leaves_it() {
    let (mut card, chip, host) = joined();
    let membership = chip.last(NETWORK_CONTEXT)[100..].to_vec();
    let word = |at: usize| u32::from_le_bytes(membership[at..][..4].try_into().unwrap());
    assert_eq!(word(0), 1);
    assert_eq!(word(4), 5000 + 102_400);
    assert_eq!((word(8), word(16), word(24)), (7_102_400, 100, 300));
    assert_eq!(word(36), 5);
    assert_eq!(chip.last(QUOTA)[4], 128);
    chip.keeps_frames.set(true);
    assert!(card.transmit(&data()));
    card.follow(None);
    let codes = chip.codes();
    let left = [REMOVE_STATION, BINDING, NETWORK_CONTEXT];
    assert_eq!(codes[codes.len() - left.len()..], left);
    assert!(!card.transmit(&data()));
    card.follow(Some(NETWORK));
    chip.keeps_frames.set(false);
    assert!(card.transmit(&header(0xb0)));
    assert_eq!(host.violations.get(), 0);
}

#[test]
fn a_refused_association_is_not_a_membership() {
    let (mut card, chip, host) = card();
    card.follow(Some(NETWORK));
    chip.hear(&host, &association(1));
    chip.hear(&host, &beacon());
    assert!(card.can_transmit());
    assert!(!chip.codes().contains(&QUOTA));
}

#[test]
fn sends_whole_frames() {
    let (mut card, chip, host) = joined();
    let frame = data();
    for _ in 0..600 {
        assert!(card.can_transmit());
        assert!(card.transmit(&frame));
    }
    let sent = chip.sent.borrow();
    assert_eq!(sent.len(), 600);
    for sent in sent.iter() {
        assert_eq!(usize::from(u16::from_le_bytes([sent[4], sent[5]])), frame.len());
        assert_eq!(sent[60..86], frame[..26]);
        assert_eq!(sent[86..88], [0, 0]);
        assert_eq!(sent[88..], frame[26..]);
    }
    assert_eq!(host.violations.get(), 0);
}

#[test]
fn a_full_queue_waits() {
    let (mut card, chip, host) = joined();
    chip.keeps_frames.set(true);
    let accepted = (0..100).take_while(|_| card.transmit(&data())).count();
    assert_eq!(accepted, 32);
    assert!(!card.can_transmit());
    chip.complete(&host);
    assert!(card.can_transmit());
}

#[test]
fn slows_down_when_frames_are_lost() {
    let (mut card, chip, _) = joined();
    let first_rate = |chip: &Model| chip.last(RATES)[20];
    assert_eq!(first_rate(&chip), 9);
    chip.loses_frames.set(true);
    for _ in 0..200 {
        assert!(card.can_transmit());
        assert!(card.transmit(&data()));
    }
    assert_eq!(first_rate(&chip), 10);
    chip.loses_frames.set(false);
    for _ in 0..24 * 60 {
        assert!(card.can_transmit());
        assert!(card.transmit(&data()));
    }
    assert_eq!(first_rate(&chip), 3);
}

#[test]
fn starts_again_after_the_firmware_fails() {
    let (mut card, chip, host) = joined();
    host.set(CAUSES, 4, SOFTWARE_ERROR);
    assert!(!card.can_transmit());
    assert!(!card.transmit(&data()));
    card.tune(6);
    assert_eq!(chip.images_started.get(), 3);
    card.tune(1);
    assert_eq!(chip.images_started.get(), 4);
    assert!(card.can_transmit());
}

#[test]
fn a_refused_order_stops_the_card() {
    let (mut card, chip, _) = card();
    chip.refuses.set(Some(BINDING));
    card.follow(Some(NETWORK));
    assert!(!card.can_transmit());
    chip.refuses.set(None);
    card.tune(1);
    card.follow(Some(NETWORK));
    assert!(card.can_transmit());
}

#[test]
fn a_silent_scan_is_called_off() {
    let (mut card, chip, _) = card();
    chip.is_silenced.set(true);
    card.tune(1);
    card.tune(2);
    assert!(chip.codes().contains(&0x10e));
    assert!(card.can_transmit());
}

#[test]
fn strange_packets_do_no_harm() {
    let (mut card, chip, host) = joined();
    let mut noise = Noise(0x1234_5678_9abc_def1);
    let codes = [ALIVE, SCANNED, TRANSMIT, 0x2a, CALIBRATION_RESULT, SIGNAL, FRAME, 0x10f];
    for _ in 0..20_000 {
        let code = codes[noise.next() as usize % codes.len()];
        let body: Vec<u8> = (0..noise.next() % 90).map(|_| noise.next() as u8).collect();
        chip.deliver(&host, code, (UNASKED | 5, noise.next() as u8), &body);
        while card.receive().is_some() {}
    }
    assert_eq!(host.violations.get(), 0);
}

#[test]
fn reads_the_firmware() {
    let firmware = Firmware::parse(image()).unwrap();
    assert_eq!((firmware.transmitters(), firmware.receivers()), (3, 3));
    assert_eq!(firmware.scan_channels, SCAN_CHANNELS);
    assert!(firmware.has_short_lengths);
    let [first, second] = firmware.processors(Kind::Runtime);
    assert_eq!((first.len(), second.len()), (1, 1));
    assert_eq!(firmware.paging().unwrap().code.len(), 9 * 4096);
}

#[test]
fn refuses_damaged_firmware() {
    let whole = image();
    assert_eq!(Firmware::parse(Vec::new()).err(), Some(Malformed::Header));
    for length in (0..whole.len()).step_by(97) {
        assert!(Firmware::parse(whole[..length].to_vec()).is_err());
    }
    let mut noise = Noise(99);
    for _ in 0..200 {
        let mut damaged = whole.clone();
        for _ in 0..4 {
            let at = 88 + noise.next() as usize % 200;
            damaged[at] = noise.next() as u8;
        }
        if let Ok(firmware) = Firmware::parse(damaged) {
            firmware.processors(Kind::Start);
            firmware.processors(Kind::Runtime);
            firmware.paging();
        }
    }
}
