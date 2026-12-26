use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::rc::Rc;

use hxsunxi::Soc;
use hxsunxi::card::{Card, CardError, SECTOR};

const BASE: u32 = 0x0402_0000;
const SECTORS: usize = 4096;
const START: u32 = 1 << 31;
const COMMAND_DONE: u32 = 1 << 2;
const DATA_DONE: u32 = 1 << 3;
const STOP_DONE: u32 = 1 << 14;
const TIMEOUT: u32 = 1 << 8;
const CRC_ERROR: u32 = 1 << 7;
const ADDRESS: u32 = 0x1234_0000;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Absent,
    Standard,
    HighCapacity,
}

struct State {
    kind: Kind,
    registers: RefCell<[u32; 0x100]>,
    storage: RefCell<Vec<u8>>,
    to_host: RefCell<VecDeque<u8>>,
    to_card: Cell<Option<(usize, usize)>>,
    is_application: Cell<bool>,
    power_polls: Cell<u32>,
    failures: Cell<u32>,
    commands: RefCell<Vec<u32>>,
}

#[derive(Clone)]
struct Chip(Rc<State>);

impl State {
    fn event(&self, bits: u32) {
        self.registers.borrow_mut()[0x38 / 4] |= bits;
    }

    fn respond(&self, value: u32) {
        self.registers.borrow_mut()[0x20 / 4] = value;
        self.event(COMMAND_DONE);
    }

    fn card_data(&self) -> u128 {
        match self.kind {
            Kind::HighCapacity => 1 << 126 | (SECTORS as u128 / 1024 - 1) << 48,
            _ => 9 << 80 | (SECTORS as u128 / 4 - 1) << 62,
        }
    }

    fn place(&self, argument: u32) -> usize {
        match self.kind {
            Kind::HighCapacity => argument as usize * SECTOR,
            _ => argument as usize,
        }
    }

    fn command(&self, value: u32, argument: u32, bytes: usize) {
        let index = value & 0x3f;
        self.commands.borrow_mut().push(index);
        let stopped = if value & 1 << 12 != 0 { STOP_DONE } else { 0 };
        let is_application = self.is_application.replace(index == 55);
        match (index, is_application) {
            _ if self.kind == Kind::Absent && index != 0 => self.event(TIMEOUT),
            (0, _) => self.event(COMMAND_DONE),
            (8, _) if self.kind == Kind::Standard => self.event(TIMEOUT),
            (8, _) => self.respond(argument),
            (41, true) => {
                let polls = self.power_polls.get();
                self.power_polls.set(polls + 1);
                let ready = if polls > 2 { 1 << 31 } else { 0 };
                self.respond(ready | argument);
            }
            (2, _) => self.respond(0),
            (3, _) => self.respond(ADDRESS | 0x500),
            (9, _) => {
                let data = self.card_data();
                (0..4).for_each(|word| self.registers.borrow_mut()[0x20 / 4 + word] = (data >> (word * 32)) as u32);
                self.event(COMMAND_DONE);
            }
            (6, false) => {
                let mut status = [0; 64];
                status[16] = 1;
                self.to_host.borrow_mut().extend(status);
                self.respond(0x900);
                self.event(DATA_DONE);
            }
            (17 | 18 | 24 | 25, _) if self.failures.get() > 0 => {
                self.failures.set(self.failures.get() - 1);
                self.respond(0x900);
                self.event(CRC_ERROR);
            }
            (17 | 18, _) => {
                let at = self.place(argument);
                self.to_host.borrow_mut().extend(&self.storage.borrow()[at..at + bytes]);
                self.respond(0x900);
                self.event(DATA_DONE | stopped);
            }
            (24 | 25, _) => {
                self.to_card.set(Some((self.place(argument), bytes)));
                self.respond(0x900);
            }
            _ => self.respond(0x900),
        }
    }

    fn accept(&self, value: u32) {
        let Some((at, left)) = self.to_card.get() else { return };
        self.storage.borrow_mut()[at..at + 4].copy_from_slice(&value.to_le_bytes());
        self.to_card.set((left > 4).then_some((at + 4, left - 4)));
        if left == 4 {
            self.event(DATA_DONE | STOP_DONE);
        }
    }
}

impl Soc for Chip {
    fn read(&self, address: u32) -> u32 {
        match address - BASE {
            0x200 => {
                let mut queue = self.0.to_host.borrow_mut();
                u32::from_le_bytes(std::array::from_fn(|_| queue.pop_front().unwrap()))
            }
            0x3c => u32::from(self.0.to_host.borrow().is_empty()) << 2,
            at => self.0.registers.borrow()[at as usize / 4],
        }
    }

    fn write(&self, address: u32, value: u32) {
        let set = |at: u32, value| self.0.registers.borrow_mut()[at as usize / 4] = value;
        match address - BASE {
            0x00 => {
                self.0.to_host.borrow_mut().clear();
                self.0.to_card.set(None);
                set(0, value & !7);
            }
            0x18 => {
                set(0x18, value & !START);
                if value & 1 << 21 == 0 {
                    let (argument, bytes) = (self.read(BASE + 0x1c), self.read(BASE + 0x14));
                    self.0.command(value, argument, bytes as usize);
                }
            }
            0x38 => set(0x38, self.read(address) & !value),
            0x200 => self.0.accept(value),
            at => set(at, value),
        }
    }

    fn pause(&self, _: u32) {}
}

fn chip(kind: Kind) -> Chip {
    Chip(Rc::new(State {
        kind,
        registers: RefCell::new([0; 0x100]),
        storage: RefCell::new((0..SECTORS * SECTOR).map(|i| (i / 7 + i / 512) as u8).collect()),
        to_host: RefCell::default(),
        to_card: Cell::new(None),
        is_application: Cell::new(false),
        power_polls: Cell::new(0),
        failures: Cell::new(0),
        commands: RefCell::default(),
    }))
}

#[test]
fn identifies_both_generations() {
    for kind in [Kind::Standard, Kind::HighCapacity] {
        let chip = chip(kind);
        let card = Card::open(chip.clone(), BASE).unwrap();
        assert_eq!(card.sectors(), SECTORS as u64);
        assert!(!card.is_read_only());
        assert_eq!(chip.read(BASE + 0x0c), 1);
        assert_eq!(chip.read(BASE + 0x04) & 0xff, 0);
    }
}

#[test]
fn moves_long_and_short_transfers() {
    for kind in [Kind::Standard, Kind::HighCapacity] {
        let chip = chip(kind);
        let card = Card::open(chip.clone(), BASE).unwrap();
        for (first, sectors) in [(0, 1), (3, 8), (100, 300), (SECTORS as u64 - 1, 1)] {
            let mut out = vec![0; sectors * SECTOR];
            card.read(first, &mut out).unwrap();
            let at = first as usize * SECTOR;
            assert!(out == chip.0.storage.borrow()[at..at + out.len()]);
            out.iter_mut().for_each(|byte| *byte ^= 0x5a);
            card.write(first, &out).unwrap();
            assert!(out == chip.0.storage.borrow()[at..at + out.len()]);
        }
        card.flush().unwrap();
    }
}

#[test]
fn repeats_a_damaged_transfer() {
    let chip = chip(Kind::HighCapacity);
    let card = Card::open(chip.clone(), BASE).unwrap();
    let mut out = vec![0; 4 * SECTOR];
    chip.0.failures.set(2);
    card.read(5, &mut out).unwrap();
    assert!(out == chip.0.storage.borrow()[5 * SECTOR..9 * SECTOR]);
    chip.0.failures.set(2);
    card.write(9, &out).unwrap();
    assert!(out == chip.0.storage.borrow()[9 * SECTOR..13 * SECTOR]);
    chip.0.failures.set(3);
    assert_eq!(card.read(5, &mut out), Err(CardError::Transfer));
}

#[test]
fn refuses_transfers_outside_the_card() {
    let card = Card::open(chip(Kind::HighCapacity), BASE).unwrap();
    let mut out = vec![0; 2 * SECTOR];
    assert_eq!(card.read(SECTORS as u64 - 1, &mut out), Err(CardError::OutOfRange));
    assert_eq!(card.read(u64::MAX, &mut out), Err(CardError::OutOfRange));
    assert_eq!(card.write(0, &out[..100]), Err(CardError::OutOfRange));
}

#[test]
fn notices_an_empty_slot() {
    assert_eq!(Card::open(chip(Kind::Absent), BASE).err(), Some(CardError::Absent));
}
