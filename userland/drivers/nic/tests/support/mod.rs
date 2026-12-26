#![allow(dead_code)]

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use hxnic::{Board, Fault, Memory};

const FIRST_ADDRESS: u64 = 0x1_0000_0000;
const FIRST_LOW_ADDRESS: u64 = 0x4000_0000;
const GUARD: u64 = 0x1_0000;

pub struct Host {
    pub registers: RefCell<Vec<u8>>,
    blocks: RefCell<Vec<Block>>,
    next: Cell<u64>,
    pub writes: RefCell<Vec<(usize, u32)>>,
    pub violations: Cell<usize>,
}

struct Block {
    address: u64,
    bytes: Rc<RefCell<Box<[u8]>>>,
}

impl Host {
    pub fn new(registers: usize) -> Rc<Self> {
        Self::starting_at(registers, FIRST_ADDRESS)
    }

    pub fn low(registers: usize) -> Rc<Self> {
        Self::starting_at(registers, FIRST_LOW_ADDRESS)
    }

    fn starting_at(registers: usize, first: u64) -> Rc<Self> {
        Rc::new(Self {
            registers: RefCell::new(vec![0; registers]),
            blocks: RefCell::default(),
            next: Cell::new(first),
            writes: RefCell::default(),
            violations: Cell::new(0),
        })
    }

    pub fn get(&self, at: usize, bytes: usize) -> u32 {
        let registers = self.registers.borrow();
        let mut value = [0; 4];
        value[..bytes].copy_from_slice(&registers[at..at + bytes]);
        u32::from_le_bytes(value)
    }

    pub fn set(&self, at: usize, bytes: usize, value: u32) {
        self.registers.borrow_mut()[at..at + bytes].copy_from_slice(&value.to_le_bytes()[..bytes]);
    }

    fn with_block<T>(&self, address: u64, length: usize, f: impl FnOnce(&mut [u8]) -> T) -> Option<T> {
        let blocks = self.blocks.borrow();
        let found = blocks.iter().find_map(|block| {
            let at = usize::try_from(address.checked_sub(block.address)?).ok()?;
            let mut bytes = block.bytes.borrow_mut();
            let range = bytes.get_mut(at..at.checked_add(length)?)?;
            Some(range as *mut [u8])
        });
        match found {
            Some(range) => Some(f(unsafe { &mut *range })),
            None => {
                self.violations.set(self.violations.get() + 1);
                None
            }
        }
    }

    pub fn dma_read(&self, address: u64, length: usize) -> Vec<u8> {
        self.with_block(address, length, |bytes| bytes.to_vec())
            .unwrap_or_default()
    }

    pub fn dma_write(&self, address: u64, data: &[u8]) {
        self.with_block(address, data.len(), |bytes| bytes.copy_from_slice(data));
    }

    pub fn dma_word(&self, address: u64) -> u32 {
        let bytes = self.dma_read(address, 4);
        bytes.try_into().map_or(0, u32::from_le_bytes)
    }

    pub fn dma_put(&self, address: u64, value: u32) {
        self.dma_write(address, &value.to_le_bytes());
    }
}

pub struct FakeMemory {
    address: u64,
    bytes: Rc<RefCell<Box<[u8]>>>,
}

impl Memory for FakeMemory {
    fn address(&self) -> u64 {
        self.address
    }

    fn read(&self, at: usize) -> u32 {
        u32::from_le_bytes(self.bytes.borrow()[at..at + 4].try_into().unwrap())
    }

    fn write(&self, at: usize, value: u32) {
        self.bytes.borrow_mut()[at..at + 4].copy_from_slice(&value.to_le_bytes());
    }

    fn copy_out(&self, at: usize, out: &mut [u8]) {
        out.copy_from_slice(&self.bytes.borrow()[at..at + out.len()]);
    }

    fn bytes_mut(&mut self, at: usize, length: usize) -> &mut [u8] {
        let bytes: *mut Box<[u8]> = self.bytes.as_ptr();
        unsafe { &mut (&mut *bytes)[at..at + length] }
    }
}

pub trait Chip {
    fn read(&self, host: &Host, at: usize, bytes: usize) -> u32 {
        host.get(at, bytes)
    }

    fn write(&self, host: &Host, at: usize, bytes: usize, value: u32) {
        host.set(at, bytes, value);
    }
}

pub struct FakeBoard<C> {
    pub host: Rc<Host>,
    pub chip: Rc<C>,
}

impl<C: Chip> FakeBoard<C> {
    fn put(&self, at: usize, bytes: usize, value: u32) {
        self.host.writes.borrow_mut().push((at, value));
        self.chip.write(&self.host, at, bytes, value);
    }
}

impl<C: Chip> Board for FakeBoard<C> {
    type Memory = FakeMemory;

    fn read8(&self, at: usize) -> u8 {
        self.chip.read(&self.host, at, 1) as u8
    }

    fn read16(&self, at: usize) -> u16 {
        self.chip.read(&self.host, at, 2) as u16
    }

    fn read32(&self, at: usize) -> u32 {
        self.chip.read(&self.host, at, 4)
    }

    fn write8(&self, at: usize, value: u8) {
        self.put(at, 1, value.into());
    }

    fn write16(&self, at: usize, value: u16) {
        self.put(at, 2, value.into());
    }

    fn write32(&self, at: usize, value: u32) {
        self.put(at, 4, value);
    }

    fn contiguous(&self, bytes: usize) -> Result<FakeMemory, Fault> {
        let address = self.host.next.get();
        self.host
            .next
            .set((address + bytes as u64 + GUARD).next_multiple_of(GUARD));
        let bytes = Rc::new(RefCell::new(vec![0; bytes].into_boxed_slice()));
        self.host.blocks.borrow_mut().push(Block {
            address,
            bytes: bytes.clone(),
        });
        Ok(FakeMemory { address, bytes })
    }

    fn pause(&self, _: u32) {}
}

pub struct Noise(pub u64);

impl Noise {
    pub fn next(&mut self) -> u32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 16) as u32
    }
}

pub fn frame(length: usize, seed: u8) -> Vec<u8> {
    (0..length)
        .map(|i| (i as u8).wrapping_mul(31).wrapping_add(seed))
        .collect()
}

pub fn send(card: &mut dyn hxnic::Card, frame: &[u8]) -> bool {
    let Some(out) = card.outgoing() else { return false };
    out[..frame.len()].copy_from_slice(frame);
    card.submit(frame.len());
    true
}
