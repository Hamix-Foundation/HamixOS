use alloc::boxed::Box;
use alloc::rc::Rc;
use alloc::vec::Vec;
use core::sync::atomic::{Ordering, fence};

use hxdriver::dma::Page;
use hxdriver::pci::Function;
use hxdriver::{DeviceError, Mmio};
use hxproto::blk::{BLOCK_BYTES, Geometry};
use hxproto::device;

use crate::disk::{Completion, Disk, Operation, Span, settles};

pub const CLASS: u32 = 0x01_06_01;

const REGISTERS_BAR: u8 = 5;
const CAPABILITIES: usize = 0x00;
const CONTROL: usize = 0x04;
const PENDING: usize = 0x08;
const IMPLEMENTED: usize = 0x0c;
const CAPABILITIES_2: usize = 0x24;
const HANDOFF: usize = 0x28;
const PORTS: usize = 0x100;
const PORT_BYTES: usize = 0x80;
const MOST_PORTS: usize = 32;

const WIDE_ADDRESSES: u32 = 1 << 31;
const AHCI_MODE: u32 = 1 << 31;
const INTERRUPTS: u32 = 1 << 1;
const HAS_HANDOFF: u32 = 1 << 0;
const OWNED_BY_FIRMWARE: u32 = 1 << 0;
const OWNED_BY_SYSTEM: u32 = 1 << 1;

const COMMAND_LIST: usize = 0x00;
const RECEIVED: usize = 0x08;
const PORT_PENDING: usize = 0x10;
const PORT_INTERRUPTS: usize = 0x14;
const COMMAND: usize = 0x18;
const TASK_FILE: usize = 0x20;
const SIGNATURE: usize = 0x24;
const LINK_STATUS: usize = 0x28;
const LINK_CONTROL: usize = 0x2c;
const LINK_ERRORS: usize = 0x30;
const ISSUED: usize = 0x38;

const START: u32 = 1 << 0;
const SPIN_UP: u32 = 1 << 1;
const POWER_ON: u32 = 1 << 2;
const RECEIVE: u32 = 1 << 4;
const RECEIVING: u32 = 1 << 14;
const RUNNING: u32 = 1 << 15;
const LINK_MASK: u32 = 0xf;
const LINK_ESTABLISHED: u32 = 3;
const LINK_RESET: u32 = 1;
const RESET_HOLD_NS: u64 = 1_000_000;
const BUSY: u32 = 1 << 7;
const WANTS_DATA: u32 = 1 << 3;
const FAILED: u32 = 1 << 0;
const DISK_SIGNATURE: u32 = 0x0000_0101;

const REGISTER_FRAME: u32 = 1 << 0;
const SETUP_FRAME: u32 = 1 << 1;
const FATAL_ERRORS: u32 = 1 << 27 | 1 << 28 | 1 << 29 | 1 << 30;

const FIRMWARE_NS: u64 = 2_000_000_000;
const ENGINE_NS: u64 = 500_000_000;
const PRESENCE_NS: u64 = 25_000_000;
const LINK_NS: u64 = 1_000_000_000;
const SPIN_UP_NS: u64 = 20_000_000_000;

const RECEIVED_AT: usize = 1024;
const TABLE_AT: usize = 2048;
const REGIONS_AT: usize = TABLE_AT + 0x80;
const REGION_BYTES: usize = 16;
const MOST_REGIONS: usize = (BLOCK_BYTES - REGIONS_AT) / REGION_BYTES;
const FRAME_WORDS: u32 = 5;
const HEADER_WRITE: u32 = 1 << 6;
const SLOT: u32 = 1 << 0;

const HOST_TO_DEVICE: u8 = 0x27;
const IS_COMMAND: u8 = 1 << 7;
const ADDRESS_BLOCKS: u8 = 1 << 6;
const IDENTIFY: u8 = 0xec;
const READ: u8 = 0x25;
const WRITE: u8 = 0x35;
const FLUSH: u8 = 0xea;

const IDENTITY_BYTES: usize = 512;
const COMMAND_SETS: usize = 83 * 2;
const WIDE_COMMANDS: u16 = 1 << 10;
const SECTORS: usize = 100 * 2;
const SECTOR_FORMAT: usize = 106 * 2;
const FORMAT_VALID_MASK: u16 = 0b11 << 14;
const FORMAT_VALID: u16 = 0b01 << 14;
const LARGE_SECTORS: u16 = 1 << 12;
const SECTOR_WORDS: usize = 117 * 2;
const COMMON_SECTOR_BYTES: u64 = 512;

struct Region {
    address: u64,
    bytes: usize,
}

struct Controller {
    registers: Mmio,
    completion: Completion,
    has_wide_addresses: bool,
    implemented: u32,
}

impl Controller {
    fn open(devices: &device::Client, function: &Function) -> Result<Self, DeviceError> {
        function.enable(devices)?;
        let implemented = Mmio::bar(devices, function, REGISTERS_BAR, 0, PORTS)?.read::<u32>(IMPLEMENTED);
        let ports = MOST_PORTS - implemented.leading_zeros() as usize;
        let registers = Mmio::bar(devices, function, REGISTERS_BAR, 0, PORTS + ports * PORT_BYTES)?;
        let set = |at: usize, bits: u32| registers.write(at, registers.read::<u32>(at) | bits);
        set(CONTROL, AHCI_MODE);
        if registers.read::<u32>(CAPABILITIES_2) & HAS_HANDOFF != 0 {
            set(HANDOFF, OWNED_BY_SYSTEM);
            settles(FIRMWARE_NS, || registers.read::<u32>(HANDOFF) & OWNED_BY_FIRMWARE == 0);
        }
        let completion = Completion::new(devices, function)?;
        registers.write(PENDING, u32::MAX);
        set(CONTROL, INTERRUPTS);
        Ok(Self {
            has_wide_addresses: registers.read::<u32>(CAPABILITIES) & WIDE_ADDRESSES != 0,
            registers,
            completion,
            implemented,
        })
    }

    fn reaches(&self, address: u64) -> bool {
        self.has_wide_addresses || address >> 32 == 0
    }
}

struct Port {
    controller: Rc<Controller>,
    number: usize,
    memory: Page,
    is_stuck: bool,
}

impl Port {
    fn read(&self, register: usize) -> u32 {
        self.controller
            .registers
            .read(PORTS + self.number * PORT_BYTES + register)
    }

    fn write(&self, register: usize, value: u32) {
        self.controller
            .registers
            .write(PORTS + self.number * PORT_BYTES + register, value);
    }

    fn set(&self, register: usize, bits: u32) {
        self.write(register, self.read(register) | bits);
    }

    fn clear(&self, register: usize, bits: u32) {
        self.write(register, self.read(register) & !bits);
    }

    fn stop(&self) -> bool {
        self.clear(COMMAND, START);
        let stopped = settles(ENGINE_NS, || self.read(COMMAND) & RUNNING == 0);
        self.clear(COMMAND, RECEIVE);
        stopped && settles(ENGINE_NS, || self.read(COMMAND) & RECEIVING == 0)
    }

    fn is_linked(&self) -> bool {
        self.read(LINK_STATUS) & LINK_MASK == LINK_ESTABLISHED
    }

    fn reset_link(&self) -> bool {
        self.clear(LINK_CONTROL, LINK_MASK);
        self.set(LINK_CONTROL, LINK_RESET);
        let _ = hxrt::time::sleep_ns(RESET_HOLD_NS);
        self.clear(LINK_CONTROL, LINK_MASK);
        let notices = || self.read(LINK_STATUS) & LINK_MASK != 0;
        settles(PRESENCE_NS, notices) && settles(LINK_NS, || self.is_linked())
    }

    fn is_idle(&self) -> bool {
        self.read(TASK_FILE) & (BUSY | WANTS_DATA) == 0
    }

    fn start(&self) -> Result<bool, DeviceError> {
        if !self.stop() {
            return Err(DeviceError::Unresponsive);
        }
        let base = self.memory.phys();
        if !self.controller.reaches(base) {
            return Err(DeviceError::Unsupported);
        }
        for (register, address) in [(COMMAND_LIST, base), (RECEIVED, base + RECEIVED_AT as u64)] {
            self.write(register, address as u32);
            self.write(register + 4, (address >> 32) as u32);
        }
        self.set(COMMAND, SPIN_UP | POWER_ON);
        self.set(COMMAND, RECEIVE);
        if !self.is_linked() && !self.reset_link() {
            return Ok(false);
        }
        self.write(LINK_ERRORS, u32::MAX);
        if !settles(SPIN_UP_NS, || self.is_idle()) {
            return Err(DeviceError::Unresponsive);
        }
        if self.read(SIGNATURE) != DISK_SIGNATURE {
            return Ok(false);
        }
        self.write(PORT_PENDING, u32::MAX);
        self.write(PORT_INTERRUPTS, REGISTER_FRAME | SETUP_FRAME | FATAL_ERRORS);
        self.set(COMMAND, START);
        Ok(true)
    }

    fn recover(&mut self) {
        let _ = self.stop();
        self.write(LINK_ERRORS, u32::MAX);
        self.write(PORT_PENDING, u32::MAX);
        self.set(COMMAND, RECEIVE);
        let ready = self.is_idle() || self.reset_link() && settles(LINK_NS, || self.is_idle());
        self.is_stuck |= !ready;
        self.set(COMMAND, START);
    }

    fn describe(&self, command: u8, first: u64, sectors: u16, regions: impl Iterator<Item = Region>) {
        let page = &self.memory;
        page.zero(TABLE_AT, REGIONS_AT - TABLE_AT);
        let lba = first.to_le_bytes();
        let count = sectors.to_le_bytes();
        let device = if command == IDENTIFY { 0 } else { ADDRESS_BLOCKS };
        let frame = [
            [HOST_TO_DEVICE, IS_COMMAND, command, 0],
            [lba[0], lba[1], lba[2], device],
            [lba[3], lba[4], lba[5], 0],
            [count[0], count[1], 0, 0],
        ];
        for (i, word) in frame.into_iter().enumerate() {
            page.write(TABLE_AT + i * size_of::<u32>(), u32::from_le_bytes(word));
        }
        let mut described = 0u32;
        for region in regions.take(MOST_REGIONS) {
            let at = REGIONS_AT + described as usize * REGION_BYTES;
            page.write(at, region.address);
            page.write(at + 8, 0u32);
            page.write(at + 12, region.bytes as u32 - 1);
            described += 1;
        }
        let direction = if command == WRITE { HEADER_WRITE } else { 0 };
        page.write(0, described << 16 | direction | FRAME_WORDS);
        page.write(4, 0u32);
        page.write(8, page.phys() + TABLE_AT as u64);
    }

    fn is_finished(&self) -> bool {
        let events = self.read(PORT_PENDING);
        self.write(PORT_PENDING, events);
        self.controller.registers.write(PENDING, 1u32 << self.number);
        events & FATAL_ERRORS != 0 || self.read(ISSUED) & SLOT == 0
    }

    fn execute(&mut self, command: u8, first: u64, sectors: u16, regions: impl Iterator<Item = Region>) -> bool {
        if self.is_stuck {
            return false;
        }
        self.describe(command, first, sectors, regions);
        fence(Ordering::SeqCst);
        self.write(ISSUED, SLOT);
        let finished = self.controller.completion.wait_for(|| self.is_finished());
        fence(Ordering::SeqCst);
        let succeeded = finished && self.read(ISSUED) & SLOT == 0 && self.read(TASK_FILE) & FAILED == 0;
        if !succeeded {
            self.recover();
        }
        succeeded
    }

    fn identify(&mut self) -> Result<Option<Shape>, DeviceError> {
        let answer = Page::new()?;
        if !self.controller.reaches(answer.phys()) {
            return Err(DeviceError::Unsupported);
        }
        let region = Region {
            address: answer.phys(),
            bytes: IDENTITY_BYTES,
        };
        match self.execute(IDENTIFY, 0, 0, core::iter::once(region)) {
            true => Ok(Shape::of(&answer)),
            false => Err(DeviceError::Unresponsive),
        }
    }
}

impl Drop for Port {
    fn drop(&mut self) {
        self.stop();
    }
}

#[derive(Clone, Copy)]
struct Shape {
    blocks: u64,
    sectors_per_block: u64,
}

impl Shape {
    fn of(identity: &Page) -> Option<Self> {
        if identity.read::<u16>(COMMAND_SETS) & WIDE_COMMANDS == 0 {
            return None;
        }
        let format: u16 = identity.read(SECTOR_FORMAT);
        let is_large = format & FORMAT_VALID_MASK == FORMAT_VALID && format & LARGE_SECTORS != 0;
        let words =
            u64::from(identity.read::<u16>(SECTOR_WORDS)) | u64::from(identity.read::<u16>(SECTOR_WORDS + 2)) << 16;
        let sector_bytes = if is_large { words * 2 } else { COMMON_SECTOR_BYTES };
        let block_bytes = BLOCK_BYTES as u64;
        if !(COMMON_SECTOR_BYTES..=block_bytes).contains(&sector_bytes) || !sector_bytes.is_power_of_two() {
            return None;
        }
        let sectors_per_block = block_bytes / sector_bytes;
        Some(Self {
            blocks: identity.read::<u64>(SECTORS) / sectors_per_block,
            sectors_per_block,
        })
    }
}

struct SataDisk {
    port: Port,
    shape: Shape,
}

fn attach(controller: &Rc<Controller>, number: usize) -> Result<Option<Box<dyn Disk>>, DeviceError> {
    let mut port = Port {
        controller: controller.clone(),
        number,
        memory: Page::new()?,
        is_stuck: false,
    };
    if !port.start()? {
        return Ok(None);
    }
    let shape = port.identify()?;
    Ok(shape.map(|shape| Box::new(SataDisk { port, shape }) as Box<dyn Disk>))
}

pub fn open(devices: &device::Client, function: &Function) -> Result<Vec<Box<dyn Disk>>, DeviceError> {
    let controller = Rc::new(Controller::open(devices, function)?);
    let mut disks = Vec::new();
    for number in (0..MOST_PORTS).filter(|port| controller.implemented & 1 << port != 0) {
        match attach(&controller, number) {
            Ok(disk) => disks.extend(disk),
            Err(e) => hxrt::println!("hxblk: sata port {number}: {e:?}"),
        }
    }
    Ok(disks)
}

impl Disk for SataDisk {
    fn kind(&self) -> &'static str {
        "sata"
    }

    fn geometry(&self) -> Geometry {
        Geometry {
            blocks: self.shape.blocks,
            read_only: false,
        }
    }

    fn has_interrupt(&self) -> bool {
        self.port.controller.completion.has_interrupt()
    }

    fn transfer(&mut self, operation: Operation, first: u64, span: Span) -> bool {
        let command = match operation {
            Operation::Read => READ,
            Operation::Write => WRITE,
            Operation::Flush => FLUSH,
        };
        if !span.pages.iter().all(|&page| self.port.controller.reaches(page)) {
            return false;
        }
        let mut at = first;
        for part in span.pages.chunks(MOST_REGIONS) {
            let regions = part.iter().map(|&address| Region {
                address,
                bytes: BLOCK_BYTES,
            });
            let sectors = part.len() as u64 * self.shape.sectors_per_block;
            if !self
                .port
                .execute(command, at * self.shape.sectors_per_block, sectors as u16, regions)
            {
                return false;
            }
            at += part.len() as u64;
        }
        true
    }

    fn flush(&mut self) -> bool {
        self.port.execute(FLUSH, 0, 0, core::iter::empty())
    }
}
