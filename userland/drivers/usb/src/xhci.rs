use alloc::collections::BTreeMap;
use alloc::vec::Vec;
use core::sync::atomic::{Ordering, fence};

use hxdriver::pci::Function;
use hxdriver::wake::Interrupt;
use hxdriver::{DeviceError, Mmio};
use hxproto::device::Client;
use hxrt::ipc::Notification;
use hxrt::space::PAGE_SIZE;
use hxrt::sys::abi::CPtr;
use hxrt::sys::invoke::timer_arm;
use hxrt::time;
use hxusbhost::request::{PortInfo, UsbError};

use crate::device::Device;
use crate::inputs::Inputs;
use crate::ring::{EventRing, Ring, TYPE_SHIFT, Trb};
use hxdriver::dma::Page;

const REGISTER_BAR: u8 = 0;
const CAP_LENGTH: usize = 0x00;
const HCSPARAMS1: usize = 0x04;
const HCSPARAMS2: usize = 0x08;
const HCCPARAMS1: usize = 0x10;
const DBOFF: usize = 0x14;
const RTSOFF: usize = 0x18;

const USBCMD: usize = 0x00;
const USBSTS: usize = 0x04;
const PAGESIZE: usize = 0x08;
const CRCR: usize = 0x18;
const DCBAAP: usize = 0x30;
const CONFIG: usize = 0x38;
const PORTS: usize = 0x400;
const PORT_STRIDE: usize = 0x10;

const IMAN: usize = 0x20;
const IMOD: usize = 0x24;
const ERSTSZ: usize = 0x28;
const ERSTBA: usize = 0x30;
const ERDP: usize = 0x38;
const RUNTIME_BYTES: usize = 0x40;

const RUN: u32 = 1;
const HOST_RESET: u32 = 1 << 1;
const INTERRUPTS: u32 = 1 << 2;
const HALTED: u32 = 1;
const EVENT_INTERRUPT: u32 = 1 << 3;
const NOT_READY: u32 = 1 << 11;
const INTERRUPT_PENDING: u32 = 1;
const INTERRUPT_ENABLE: u32 = 1 << 1;
const HANDLER_BUSY: u64 = 1 << 3;
const COMMAND_ABORT: u64 = 1 << 2;
const COMMAND_RUNNING: u64 = 1 << 3;
const PAGE_4K: u32 = 1;
const CONTEXT_64: u32 = 1 << 2;
const MODERATION_250NS: u32 = 4000;

const LEGACY_SUPPORT: u8 = 1;
const BIOS_OWNED: u32 = 1 << 16;
const OS_OWNED: u32 = 1 << 24;
const LEGACY_SMI_STATUS: u32 = 0xe000_0000;

pub const PORT_CONNECTED: u32 = 1;
pub const PORT_ENABLED: u32 = 1 << 1;
pub const PORT_RESET: u32 = 1 << 4;
pub const PORT_POWER: u32 = 1 << 9;
pub const PORT_CONNECT_CHANGE: u32 = 1 << 17;
pub const PORT_RESET_CHANGE: u32 = 1 << 21;
const PORT_CHANGES: u32 = 0x7f << 17;
const PORT_PRESERVED: u32 = 0x4f00_ffe9;

pub const TRB_ENABLE_SLOT: u32 = 9;
pub const TRB_DISABLE_SLOT: u32 = 10;
pub const TRB_ADDRESS_DEVICE: u32 = 11;
pub const TRB_CONFIGURE_ENDPOINT: u32 = 12;
pub const TRB_EVALUATE_CONTEXT: u32 = 13;
pub const TRB_RESET_ENDPOINT: u32 = 14;
pub const TRB_STOP_ENDPOINT: u32 = 15;
pub const TRB_SET_DEQUEUE: u32 = 16;
pub const EVENT_TRANSFER: u32 = 32;
const EVENT_COMMAND: u32 = 33;
const EVENT_PORT: u32 = 34;

pub const SUCCESS: u32 = 1;
pub const SHORT_PACKET: u32 = 13;

const COMMAND_TIMEOUT_NS: u64 = 1_000_000_000;
const HANDSHAKE_TIMEOUT_NS: u64 = 1_000_000_000;
const MAX_SCRATCHPADS: usize = PAGE_SIZE / 8;
const MAX_REGISTER_BYTES: usize = 64 * 1024;

pub struct Wake {
    pub signal: Notification,
    pub timer: CPtr,
    pub interrupt: Option<Interrupt>,
}

pub struct Controller {
    regs: Mmio,
    op: usize,
    runtime: usize,
    doorbells: usize,
    pub ports: u8,
    pub context_bytes: usize,
    dcbaa: Page,
    _scratchpads: Vec<Page>,
    commands: Ring,
    events: EventRing,
    pub wake: Wake,
    pub devices: BTreeMap<u8, Device>,
    pub port_info: Vec<PortInfo>,
    pub changed: Vec<u8>,
    pub feed: Inputs,
    pub name: alloc::string::String,
}

pub fn no_memory(_: hxrt::sys::abi::Error) -> UsbError {
    UsbError::NoMemory
}

pub fn deadline_after(ns: u64) -> u64 {
    time::ticks().saturating_add(time::ns_to_ticks(ns))
}

fn register_span(regs: &Mmio) -> Result<(usize, usize, usize, usize), DeviceError> {
    let op = usize::from(regs.read::<u8>(CAP_LENGTH));
    let params: u32 = regs.read(HCSPARAMS1);
    let (slots, ports) = ((params & 0xff) as usize, (params >> 24) as usize);
    let doorbells = (regs.read::<u32>(DBOFF) & !3) as usize;
    let runtime = (regs.read::<u32>(RTSOFF) & !0x1f) as usize;
    let end = (op + PORTS + ports * PORT_STRIDE)
        .max(runtime + RUNTIME_BYTES)
        .max(doorbells + 4 * (slots + 1));
    if op == 0 || ports == 0 || slots == 0 || end > MAX_REGISTER_BYTES {
        return Err(DeviceError::Malformed);
    }
    Ok((op, runtime, doorbells, end.next_multiple_of(PAGE_SIZE)))
}

impl Controller {
    pub fn map(devices: &Client, function: &Function) -> Result<(Mmio, usize, usize, usize), DeviceError> {
        let probe = Mmio::bar(devices, function, REGISTER_BAR, 0, PAGE_SIZE)?;
        let (op, runtime, doorbells, span) = register_span(&probe)?;
        drop(probe);
        Ok((
            Mmio::bar(devices, function, REGISTER_BAR, 0, span)?,
            op,
            runtime,
            doorbells,
        ))
    }

    pub fn start(
        regs: Mmio,
        (op, runtime, doorbells): (usize, usize, usize),
        wake: Wake,
        feed: Inputs,
        name: alloc::string::String,
    ) -> Result<Self, UsbError> {
        let params1: u32 = regs.read(HCSPARAMS1);
        let params2: u32 = regs.read(HCSPARAMS2);
        let cparams: u32 = regs.read(HCCPARAMS1);
        let slots = (params1 & 0xff) as u8;
        let ports = (params1 >> 24) as u8;
        let scratchpads = ((params2 >> 21 & 0x1f) << 5 | params2 >> 27) as usize;
        if regs.read::<u32>(op + PAGESIZE) & PAGE_4K == 0 || scratchpads > MAX_SCRATCHPADS {
            return Err(UsbError::Malformed);
        }
        let mut controller = Self {
            regs,
            op,
            runtime,
            doorbells,
            ports,
            context_bytes: if cparams & CONTEXT_64 != 0 { 64 } else { 32 },
            dcbaa: Page::new().map_err(no_memory)?,
            _scratchpads: Vec::new(),
            commands: Ring::new().map_err(no_memory)?,
            events: EventRing::new().map_err(no_memory)?,
            wake,
            devices: BTreeMap::new(),
            port_info: alloc::vec![PortInfo::default(); usize::from(ports) + 1],
            changed: Vec::new(),
            feed,
            name,
        };
        controller.take_from_firmware(cparams);
        controller.reset()?;
        controller.write32(op + CONFIG, u32::from(slots));
        controller.scratchpads(scratchpads)?;
        controller.write64(op + DCBAAP, controller.dcbaa.phys());
        controller.write64(op + CRCR, controller.commands.base());
        controller.write32(runtime + ERSTSZ, controller.events.segments());
        controller.write64(runtime + ERDP, controller.events.dequeue_pointer());
        controller.write64(runtime + ERSTBA, controller.events.table());
        controller.write32(runtime + IMOD, MODERATION_250NS);
        controller.write32(runtime + IMAN, INTERRUPT_PENDING | INTERRUPT_ENABLE);
        controller.write32(op + USBCMD, RUN | INTERRUPTS);
        controller.handshake(op + USBSTS, HALTED, 0)?;
        for port in 1..=ports {
            let status = controller.port_status(port);
            if status & PORT_POWER == 0 {
                controller.write_port(port, PORT_POWER);
            }
            if status & PORT_CONNECTED != 0 {
                controller.changed.push(port);
            }
        }
        Ok(controller)
    }

    fn scratchpads(&mut self, count: usize) -> Result<(), UsbError> {
        if count == 0 {
            return Ok(());
        }
        let table = Page::new().map_err(no_memory)?;
        for i in 0..count {
            let page = Page::new().map_err(no_memory)?;
            table.write(i * 8, page.phys());
            self._scratchpads.push(page);
        }
        self.dcbaa.write(0, table.phys());
        self._scratchpads.push(table);
        Ok(())
    }

    fn take_from_firmware(&self, cparams: u32) {
        let mut offset = ((cparams >> 16) as usize) << 2;
        let mut visited = 0;
        while offset != 0 && offset < self.regs.len() && visited < 64 {
            let header: u32 = self.regs.read(offset);
            if header as u8 == LEGACY_SUPPORT {
                if header & BIOS_OWNED != 0 {
                    self.write32(offset, header | OS_OWNED);
                    if self.handshake(offset, BIOS_OWNED, 0).is_err() {
                        hxrt::println!("hxusb: {}: firmware kept the controller, taking it", self.name);
                    }
                }
                self.write32(offset + 4, LEGACY_SMI_STATUS);
                return;
            }
            let next = ((header >> 8) & 0xff) as usize;
            offset = if next == 0 { 0 } else { offset + (next << 2) };
            visited += 1;
        }
    }

    fn reset(&self) -> Result<(), UsbError> {
        self.handshake(self.op + USBSTS, NOT_READY, 0)?;
        let command: u32 = self.regs.read(self.op + USBCMD);
        self.write32(self.op + USBCMD, command & !RUN);
        self.handshake(self.op + USBSTS, HALTED, HALTED)?;
        self.write32(self.op + USBCMD, HOST_RESET);
        self.handshake(self.op + USBCMD, HOST_RESET, 0)?;
        self.handshake(self.op + USBSTS, NOT_READY, 0)
    }

    pub fn handshake(&self, offset: usize, mask: u32, wanted: u32) -> Result<(), UsbError> {
        let deadline = deadline_after(HANDSHAKE_TIMEOUT_NS);
        loop {
            if self.regs.read::<u32>(offset) & mask == wanted {
                return Ok(());
            }
            if time::ticks() >= deadline {
                return Err(UsbError::Timeout);
            }
            hxrt::sys::yield_now();
        }
    }

    fn write32(&self, offset: usize, value: u32) {
        self.regs.write(offset, value);
    }

    fn write64(&self, offset: usize, value: u64) {
        self.regs.write(offset, value as u32);
        self.regs.write(offset + 4, (value >> 32) as u32);
    }

    fn port_offset(&self, port: u8) -> usize {
        self.op + PORTS + usize::from(port - 1) * PORT_STRIDE
    }

    pub fn port_status(&self, port: u8) -> u32 {
        self.regs.read(self.port_offset(port))
    }

    pub fn write_port(&self, port: u8, bits: u32) {
        let status = self.port_status(port);
        self.write32(self.port_offset(port), (status & PORT_PRESERVED) | bits);
    }

    pub fn clear_port_changes(&self, port: u8) {
        let status = self.port_status(port);
        self.write_port(port, status & PORT_CHANGES);
    }

    pub fn ring(&self, slot: u8, target: u8) {
        fence(Ordering::SeqCst);
        self.write32(self.doorbells + 4 * usize::from(slot), u32::from(target));
    }

    pub fn set_device_context(&self, slot: u8, phys: u64) {
        self.dcbaa.write(usize::from(slot) * 8, phys);
    }

    pub fn sleep_until(&mut self, deadline: u64) {
        let _ = timer_arm(self.wake.timer, deadline, 0);
        self.wake.signal.wait();
        self.acknowledge();
    }

    pub fn idle(&mut self) {
        match self.next_retry() {
            Some(deadline) => self.sleep_until(deadline),
            None => {
                self.wake.signal.wait();
                self.acknowledge();
            }
        }
    }

    fn acknowledge(&self) {
        self.write32(self.op + USBSTS, EVENT_INTERRUPT);
        let iman: u32 = self.regs.read(self.runtime + IMAN);
        self.write32(self.runtime + IMAN, iman | INTERRUPT_PENDING);
        if let Some(interrupt) = &self.wake.interrupt {
            interrupt.ack();
        }
    }

    fn finish_events(&self) {
        self.write64(self.runtime + ERDP, self.events.dequeue_pointer() | HANDLER_BUSY);
    }

    pub fn command(&mut self, trb: Trb) -> Result<Trb, UsbError> {
        let address = self.commands.push(trb);
        self.ring(0, 0);
        let found = self.await_event(COMMAND_TIMEOUT_NS, |e| e.kind() == EVENT_COMMAND && e.param == address);
        match found {
            Ok(event) if event.completion() == SUCCESS => Ok(event),
            Ok(event) => Err(UsbError::Completion(event.completion())),
            Err(e) => {
                self.abort_command();
                Err(e)
            }
        }
    }

    fn abort_command(&mut self) {
        let crcr = self.op + CRCR;
        self.regs.write(crcr, COMMAND_ABORT as u32);
        self.regs.write(crcr + 4, 0u32);
        let deadline = deadline_after(HANDSHAKE_TIMEOUT_NS);
        while self.regs.read::<u32>(crcr) as u64 & COMMAND_RUNNING != 0 && time::ticks() < deadline {
            hxrt::sys::yield_now();
        }
        hxrt::println!("hxusb: {}: a command did not finish, aborted", self.name);
    }

    pub fn await_event(&mut self, timeout_ns: u64, wanted: impl Fn(&Trb) -> bool) -> Result<Trb, UsbError> {
        let deadline = deadline_after(timeout_ns);
        loop {
            while let Some(event) = self.events.next() {
                if wanted(&event) {
                    self.finish_events();
                    return Ok(event);
                }
                self.dispatch(event);
            }
            self.finish_events();
            if time::ticks() >= deadline {
                return Err(UsbError::Timeout);
            }
            self.sleep_until(deadline);
        }
    }

    pub fn drain_events(&mut self) {
        while let Some(event) = self.events.next() {
            self.dispatch(event);
        }
        self.finish_events();
    }

    fn dispatch(&mut self, event: Trb) {
        match event.kind() {
            EVENT_TRANSFER => self.transfer_done(event),
            EVENT_PORT => {
                let port = (event.param >> 24) as u8;
                if port != 0 && port <= self.ports && !self.changed.contains(&port) {
                    self.changed.push(port);
                }
            }
            _ => {}
        }
    }

    pub fn trb(kind: u32, slot: u8, endpoint: u8) -> u32 {
        kind << TYPE_SHIFT | u32::from(slot) << 24 | u32::from(endpoint) << 16
    }
}
