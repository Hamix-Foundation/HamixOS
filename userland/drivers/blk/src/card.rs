use alloc::boxed::Box;
use alloc::vec::Vec;

use hxdriver::pci::Function;
use hxdriver::{DeviceError, Mmio};
use hxproto::blk::{BLOCK_BYTES, Geometry};
use hxproto::device::Client;
use hxrt::space::PAGE_SIZE;
use hxsunxi::Soc;
use hxsunxi::card::{Card, CardError, SECTOR};

use crate::disk::{Disk, Operation, Span};

const REGISTER_BAR: u8 = 0;
const NANOSECONDS_PER_MICROSECOND: u64 = 1000;
const SECTORS_PER_BLOCK: u64 = (BLOCK_BYTES / SECTOR) as u64;

struct Registers(Mmio);

impl Soc for Registers {
    fn read(&self, address: u32) -> u32 {
        self.0.read(address as usize)
    }

    fn write(&self, address: u32, value: u32) {
        self.0.write(address as usize, value);
    }

    fn pause(&self, microseconds: u32) {
        let _ = hxrt::time::sleep_ns(u64::from(microseconds) * NANOSECONDS_PER_MICROSECOND);
    }
}

struct CardDisk(Card<Registers>);

pub fn open(devices: &Client, function: &Function) -> Result<Vec<Box<dyn Disk>>, DeviceError> {
    function.enable(devices)?;
    let registers = Mmio::bar(devices, function, REGISTER_BAR, 0, PAGE_SIZE)?;
    match Card::open(Registers(registers), 0) {
        Ok(card) => Ok(Vec::from([Box::new(CardDisk(card)) as Box<dyn Disk>])),
        Err(CardError::Absent) => Ok(Vec::new()),
        Err(CardError::Unsupported) => Err(DeviceError::Unsupported),
        Err(_) => Err(DeviceError::Unresponsive),
    }
}

impl Disk for CardDisk {
    fn kind(&self) -> &'static str {
        "SD card"
    }

    fn geometry(&self) -> Geometry {
        Geometry {
            blocks: self.0.sectors() / SECTORS_PER_BLOCK,
            read_only: self.0.is_read_only(),
        }
    }

    fn has_interrupt(&self) -> bool {
        false
    }

    fn transfer(&mut self, operation: Operation, first: u64, span: Span) -> bool {
        let first = first * SECTORS_PER_BLOCK;
        match operation {
            Operation::Read => self.0.read(first, span.bytes),
            Operation::Write => self.0.write(first, span.bytes),
            Operation::Flush => self.0.flush(),
        }
        .is_ok()
    }

    fn flush(&mut self) -> bool {
        self.0.flush().is_ok()
    }
}
