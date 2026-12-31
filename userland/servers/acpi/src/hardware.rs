use alloc::collections::BTreeMap;
use alloc::vec::Vec;

use hxaml::{Error, Host, Space};
use hxproto::Cap;
use hxproto::platform::{Client, PciHost};
use hxrt::space::{self, PAGE_SIZE};
use hxrt::sys::abi::{CPtr, Rights};
use hxrt::sys::invoke::{io_port_in8, io_port_in16, io_port_in32, io_port_out8, io_port_out16, io_port_out32};
use hxrt::time;

const PAGE: u64 = PAGE_SIZE as u64;
const LEGACY_PORTS: u16 = 0x100;
const PORT_BLOCK: u16 = 16;
const CMOS_INDEX: u16 = 0x70;
const CMOS_DATA: u16 = 0x71;
const CMOS_BYTES: u64 = 128;
const CONFIG_BYTES: u64 = 4096;
const DEVICES_PER_BUS: u16 = 32;
const FUNCTIONS_PER_DEVICE: u16 = 8;

const OUTPUT_FULL: u8 = 1 << 0;
const INPUT_FULL: u8 = 1 << 1;
const EVENT_WAITS: u8 = 1 << 5;
const READ: u8 = 0x80;
const WRITE: u8 = 0x81;
const QUERY: u8 = 0x84;
const CONTROLLER_WAIT_NS: u64 = 500_000_000;
const CONTROLLER_NAP_NS: u64 = 50_000;
const SHORT_PAUSE_US: u64 = 50;
const NS_PER_US: u64 = 1000;

struct Ports {
    first: u16,
    last: u16,
    cap: CPtr,
}

#[derive(Clone, Copy)]
pub struct Controller {
    pub data: u16,
    pub command: u16,
}

pub struct Hardware {
    platform: Client,
    ports: Vec<Ports>,
    pages: BTreeMap<u64, usize>,
    pci: Option<PciHost>,
    pub controller: Option<Controller>,
}

impl Hardware {
    pub fn new(platform: Client) -> Self {
        Self {
            pci: platform.pci_host().ok(),
            platform,
            ports: Vec::new(),
            pages: BTreeMap::new(),
            controller: None,
        }
    }

    pub fn acpi_root(&self) -> Option<u64> {
        self.platform.acpi_root().ok()
    }

    fn issue(&mut self, first: u16, last: u16) -> Option<CPtr> {
        let Ok(Cap::Slot(cap)) = self.platform.io_ports(first, last) else {
            return None;
        };
        self.ports.push(Ports { first, last, cap });
        Some(cap)
    }

    fn ports(&mut self, first: u16, bytes: u8) -> Result<CPtr, Error> {
        let last = first.checked_add(u16::from(bytes) - 1).ok_or(Error::OutOfRange)?;
        let known = self.ports.iter().find(|p| p.first <= first && last <= p.last);
        if let Some(known) = known {
            return Ok(known.cap);
        }
        if (CMOS_INDEX..=CMOS_DATA).contains(&first) {
            return self.issue(CMOS_INDEX, CMOS_DATA).ok_or(Error::Refused);
        }
        let block = first / PORT_BLOCK * PORT_BLOCK;
        let end = block + (PORT_BLOCK - 1);
        let in_block = (first >= LEGACY_PORTS && last <= end)
            .then(|| self.issue(block, end))
            .flatten();
        in_block.or_else(|| self.issue(first, last)).ok_or(Error::Refused)
    }

    pub fn port_read(&mut self, port: u16, bytes: u8) -> Result<u32, Error> {
        let cap = self.ports(port, bytes)?;
        match bytes {
            1 => io_port_in8(cap, port).map(u32::from),
            2 => io_port_in16(cap, port).map(u32::from),
            4 => io_port_in32(cap, port),
            _ => return Err(Error::Refused),
        }
        .map_err(|_| Error::Refused)
    }

    pub fn port_write(&mut self, port: u16, bytes: u8, value: u32) -> Result<(), Error> {
        let cap = self.ports(port, bytes)?;
        match bytes {
            1 => io_port_out8(cap, port, value as u8),
            2 => io_port_out16(cap, port, value as u16),
            4 => io_port_out32(cap, port, value),
            _ => return Err(Error::Refused),
        }
        .map_err(|_| Error::Refused)
    }

    fn page(&mut self, page: u64) -> Result<usize, Error> {
        if let Some(&at) = self.pages.get(&page) {
            return Ok(at);
        }
        let Ok(Cap::Slot(frame)) = self.platform.device_page(page * PAGE) else {
            return Err(Error::Refused);
        };
        let at = space::reserve(PAGE_SIZE).map_err(|_| Error::Refused)?;
        space::map_frame(frame, at, Rights::RW).map_err(|_| Error::Refused)?;
        self.pages.insert(page, at);
        Ok(at)
    }

    fn memory_read(&mut self, address: u64, bytes: u8) -> Result<u64, Error> {
        let within = address % PAGE;
        if !address.is_multiple_of(bytes.into()) {
            return (0..u64::from(bytes)).try_fold(0, |all, index| {
                let byte = self.memory_read(address.checked_add(index).ok_or(Error::OutOfRange)?, 1)?;
                Ok(all | byte << (8 * index))
            });
        }
        let at = self.page(address / PAGE)? + within as usize;
        Ok(unsafe {
            match bytes {
                1 => (at as *const u8).read_volatile().into(),
                2 => (at as *const u16).read_volatile().into(),
                4 => (at as *const u32).read_volatile().into(),
                _ => (at as *const u64).read_volatile(),
            }
        })
    }

    fn memory_write(&mut self, address: u64, bytes: u8, value: u64) -> Result<(), Error> {
        let within = address % PAGE;
        if !address.is_multiple_of(bytes.into()) {
            return (0..u64::from(bytes)).try_for_each(|index| {
                let address = address.checked_add(index).ok_or(Error::OutOfRange)?;
                self.memory_write(address, 1, value >> (8 * index))
            });
        }
        let at = self.page(address / PAGE)? + within as usize;
        unsafe {
            match bytes {
                1 => (at as *mut u8).write_volatile(value as u8),
                2 => (at as *mut u16).write_volatile(value as u16),
                4 => (at as *mut u32).write_volatile(value as u32),
                _ => (at as *mut u64).write_volatile(value),
            }
        }
        Ok(())
    }

    pub fn bytes(&mut self, address: u64, count: usize) -> Result<Vec<u8>, Error> {
        (0..count as u64)
            .map(|index| {
                let address = address.checked_add(index).ok_or(Error::OutOfRange)?;
                self.memory_read(address, 1).map(|byte| byte as u8)
            })
            .collect()
    }

    fn config(&self, bus: u8, device: u16, function: u16, offset: u64) -> Result<u64, Error> {
        let host = self.pci.ok_or(Error::Refused)?;
        let is_there = (host.first_bus..=host.last_bus).contains(&bus)
            && device < DEVICES_PER_BUS
            && function < FUNCTIONS_PER_DEVICE
            && offset < CONFIG_BYTES;
        if !is_there {
            return Err(Error::OutOfRange);
        }
        let bus = u64::from(bus - host.first_bus);
        let place = bus << 20 | u64::from(device) << 15 | u64::from(function) << 12 | offset;
        host.ecam.checked_add(place).ok_or(Error::OutOfRange)
    }

    fn controller_ready(&mut self, controller: Controller, mask: u8, wanted: u8) -> Result<(), Error> {
        let deadline = time::monotonic_ns() + CONTROLLER_WAIT_NS;
        while self.port_read(controller.command, 1)? as u8 & mask != wanted {
            if time::monotonic_ns() > deadline {
                return Err(Error::TooLong);
            }
            let _ = time::sleep_ns(CONTROLLER_NAP_NS);
        }
        Ok(())
    }

    fn controller_ask(&mut self, command: u8, words: &[u8], answers: bool) -> Result<u8, Error> {
        let controller = self.controller.ok_or(Error::Refused)?;
        self.controller_ready(controller, INPUT_FULL, 0)?;
        self.port_write(controller.command, 1, command.into())?;
        for &word in words {
            self.controller_ready(controller, INPUT_FULL, 0)?;
            self.port_write(controller.data, 1, word.into())?;
        }
        if !answers {
            return self.controller_ready(controller, INPUT_FULL, 0).map(|()| 0);
        }
        self.controller_ready(controller, OUTPUT_FULL, OUTPUT_FULL)?;
        self.port_read(controller.data, 1).map(|byte| byte as u8)
    }

    pub fn controller_event(&mut self) -> Option<u8> {
        let controller = self.controller?;
        let status = self.port_read(controller.command, 1).ok()? as u8;
        if status == u8::MAX || status & EVENT_WAITS == 0 {
            return None;
        }
        self.controller_ask(QUERY, &[], true).ok().filter(|&event| event != 0)
    }
}

impl Host for Hardware {
    fn read(&mut self, space: Space, address: u64, bytes: u8) -> Result<u64, Error> {
        match space {
            Space::Memory => self.memory_read(address, bytes),
            Space::Port => {
                let port = u16::try_from(address).map_err(|_| Error::OutOfRange)?;
                self.port_read(port, bytes).map(u64::from)
            }
            Space::PciConfig { device, function, bus } => {
                let address = self.config(bus, device, function, address)?;
                self.memory_read(address, bytes)
            }
            Space::EmbeddedController => {
                let address = u8::try_from(address).map_err(|_| Error::OutOfRange)?;
                self.controller_ask(READ, &[address], true).map(u64::from)
            }
            Space::Cmos if address < CMOS_BYTES => {
                self.port_write(CMOS_INDEX, 1, address as u32)?;
                self.port_read(CMOS_DATA, 1).map(u64::from)
            }
            Space::Cmos => Err(Error::OutOfRange),
        }
    }

    fn write(&mut self, space: Space, address: u64, bytes: u8, value: u64) -> Result<(), Error> {
        match space {
            Space::Memory => self.memory_write(address, bytes, value),
            Space::Port => {
                let port = u16::try_from(address).map_err(|_| Error::OutOfRange)?;
                self.port_write(port, bytes, value as u32)
            }
            Space::PciConfig { device, function, bus } => {
                let address = self.config(bus, device, function, address)?;
                self.memory_write(address, bytes, value)
            }
            Space::EmbeddedController => {
                let address = u8::try_from(address).map_err(|_| Error::OutOfRange)?;
                self.controller_ask(WRITE, &[address, value as u8], false).map(drop)
            }
            Space::Cmos => Err(Error::Refused),
        }
    }

    fn pause(&mut self, microseconds: u64) {
        let until = time::monotonic_ns().saturating_add(microseconds.saturating_mul(NS_PER_US));
        if microseconds > SHORT_PAUSE_US {
            let _ = time::sleep_ns(microseconds * NS_PER_US);
        }
        while time::monotonic_ns() < until {
            core::hint::spin_loop();
        }
    }

    fn now(&mut self) -> u64 {
        time::monotonic_ns() / NS_PER_US
    }
}
