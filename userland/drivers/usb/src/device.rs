use alloc::vec::Vec;

use hxrt::time;

use hxusbhost::hid::{Host, interfaces};
use hxusbhost::request::{
    DESCRIPTOR_CONFIGURATION, DESCRIPTOR_DEVICE, DEVICE_TO_HOST, ErrorWindow, Request, SET_CONFIGURATION, UsbError,
};

use crate::hid::HidInterface;
use crate::inputs::Inputs;
use crate::ring::{Ring, Trb};
use crate::xhci::{
    Controller, EVENT_TRANSFER, PORT_CONNECT_CHANGE, PORT_CONNECTED, PORT_ENABLED, PORT_RESET, PORT_RESET_CHANGE,
    SUCCESS, TRB_ADDRESS_DEVICE, TRB_CONFIGURE_ENDPOINT, TRB_DISABLE_SLOT, TRB_ENABLE_SLOT, TRB_EVALUATE_CONTEXT,
    TRB_RESET_ENDPOINT, TRB_SET_DEQUEUE, TRB_STOP_ENDPOINT, deadline_after, no_memory,
};
use hxdriver::dma::Page;

const CONTROL_TIMEOUT_NS: u64 = 1_000_000_000;
const DEBOUNCE_NS: u64 = 100_000_000;
const RESET_TIMEOUT_NS: u64 = 500_000_000;
const RESET_RECOVERY_NS: u64 = 20_000_000;
const ERROR_WINDOW_NS: u64 = 1_000_000_000;
const RETRY_DELAY_NS: u64 = 300_000_000;

const TRB_SETUP: u32 = 2;
const TRB_DATA: u32 = 3;
const TRB_STATUS: u32 = 4;
const IMMEDIATE: u32 = 1 << 6;
const INTERRUPT_ON_COMPLETION: u32 = 1 << 5;
const DIRECTION_IN: u32 = 1 << 16;
const TRANSFER_IN: u32 = 3 << 16;
const TRANSFER_OUT: u32 = 2 << 16;

const CONTROL_DCI: u8 = 1;
const ENDPOINT_CONTROL: u32 = 4;
const ERROR_RETRIES: u32 = 3;

pub const SPEED_FULL: u32 = 1;
pub const SPEED_LOW: u32 = 2;
pub const SPEED_HIGH: u32 = 3;

const DEVICE_DESCRIPTOR_BYTES: u16 = 18;
const CONFIGURATION_HEADER_BYTES: u16 = 9;
pub const CONTROL_BUFFER_BYTES: usize = 4096;
const CLASS_HUB: u8 = 9;

pub struct Device {
    pub port: u8,
    pub slot: u8,
    pub speed: u32,
    pub output: Page,
    pub input: Page,
    pub control_ring: Ring,
    pub buffer: Page,
    pub interfaces: Vec<HidInterface>,
    pub errors: ErrorWindow,
}

fn packet_size_for(speed: u32) -> u32 {
    match speed {
        SPEED_LOW | SPEED_FULL => 8,
        SPEED_HIGH => 64,
        _ => 512,
    }
}

impl Host for Controller {
    type Feed = Inputs;

    fn request(&mut self, slot: u8, request: Request) -> Result<Vec<u8>, UsbError> {
        let length = usize::from(request.length);
        if !request.is_sendable() {
            return Err(UsbError::Malformed);
        }
        if !request.is_incoming() {
            let device = self.devices.get_mut(&slot).ok_or(UsbError::Gone)?;
            let payload = request.payload.to_le_bytes();
            device.buffer.bytes_mut(0, length).copy_from_slice(&payload[..length]);
        }
        self.control(slot, request)?;
        let device = self.devices.get(&slot).ok_or(UsbError::Gone)?;
        Ok(device.buffer.bytes(0, length).to_vec())
    }

    fn feed(&self) -> &Inputs {
        &self.feed
    }

    fn say(&self, text: core::fmt::Arguments) {
        hxrt::println!("hxusb: {}: {text}", self.name);
    }
}

impl Controller {
    pub fn control(&mut self, slot: u8, request: Request) -> Result<(), UsbError> {
        let Some(device) = self.devices.get_mut(&slot) else {
            return Err(UsbError::Gone);
        };
        let length = request.length.min(CONTROL_BUFFER_BYTES as u16);
        let incoming = request.kind & DEVICE_TO_HOST != 0;
        let setup = request.packet(length);
        let transfer = match (length, incoming) {
            (0, _) => 0,
            (_, true) => TRANSFER_IN,
            (_, false) => TRANSFER_OUT,
        };
        let ring = &mut device.control_ring;
        ring.push(Trb {
            param: setup,
            status: 8,
            control: Controller::trb(TRB_SETUP, 0, 0) | IMMEDIATE | transfer,
        });
        if length > 0 {
            ring.push(Trb {
                param: device.buffer.phys(),
                status: u32::from(length),
                control: Controller::trb(TRB_DATA, 0, 0) | if incoming { DIRECTION_IN } else { 0 },
            });
        }
        let status_in = length == 0 || !incoming;
        ring.push(Trb {
            param: 0,
            status: 0,
            control: Controller::trb(TRB_STATUS, 0, 0)
                | INTERRUPT_ON_COMPLETION
                | if status_in { DIRECTION_IN } else { 0 },
        });
        self.ring(slot, CONTROL_DCI);
        let event = self.await_event(CONTROL_TIMEOUT_NS, |e| {
            e.kind() == EVENT_TRANSFER && e.slot() == slot && e.endpoint() == CONTROL_DCI
        });
        match event {
            Ok(e) if e.completion() == SUCCESS => Ok(()),
            Ok(e) => {
                self.recover_endpoint(slot, CONTROL_DCI, false);
                Err(UsbError::Completion(e.completion()))
            }
            Err(e) => {
                self.recover_endpoint(slot, CONTROL_DCI, true);
                Err(e)
            }
        }
    }

    pub fn recover_endpoint(&mut self, slot: u8, dci: u8, running: bool) {
        let command = match running {
            true => TRB_STOP_ENDPOINT,
            false => TRB_RESET_ENDPOINT,
        };
        let _ = self.command(Trb {
            control: Controller::trb(command, slot, dci),
            ..Trb::default()
        });
        let Some(dequeue) = self.devices.get(&slot).and_then(|d| d.dequeue_of(dci)) else {
            return;
        };
        let _ = self.command(Trb {
            param: dequeue,
            control: Controller::trb(TRB_SET_DEQUEUE, slot, dci),
            ..Trb::default()
        });
    }

    fn reset_port(&mut self, port: u8) -> Result<u32, UsbError> {
        let status = self.port_status(port);
        if status & PORT_CONNECTED == 0 {
            return Err(UsbError::Gone);
        }
        self.write_port(port, PORT_RESET);
        let deadline = deadline_after(RESET_TIMEOUT_NS);
        while self.port_status(port) & PORT_RESET_CHANGE == 0 {
            if time::ticks() >= deadline {
                return Err(UsbError::Timeout);
            }
            self.sleep_until(deadline_after(1_000_000).min(deadline));
        }
        self.clear_port_changes(port);
        self.pause(RESET_RECOVERY_NS);
        let status = self.port_status(port);
        match status & (PORT_CONNECTED | PORT_ENABLED) == PORT_CONNECTED | PORT_ENABLED {
            true => Ok((status >> 10) & 0xf),
            false => Err(UsbError::Gone),
        }
    }

    pub fn pause(&mut self, ns: u64) {
        let deadline = deadline_after(ns);
        while time::ticks() < deadline {
            self.drain_events();
            self.sleep_until(deadline);
        }
    }

    fn create(&mut self, port: u8, speed: u32) -> Result<u8, UsbError> {
        let event = self.command(Trb {
            control: Controller::trb(TRB_ENABLE_SLOT, 0, 0),
            ..Trb::default()
        })?;
        let slot = event.slot();
        if slot == 0 {
            return Err(UsbError::Malformed);
        }
        let device = Device {
            port,
            slot,
            speed,
            output: Page::new().map_err(no_memory)?,
            input: Page::new().map_err(no_memory)?,
            control_ring: Ring::new().map_err(no_memory)?,
            buffer: Page::new().map_err(no_memory)?,
            interfaces: Vec::new(),
            errors: ErrorWindow::default(),
        };
        self.set_device_context(slot, device.output.phys());
        let c = self.context_bytes;
        device.input.write(4, 0b11u32);
        device.input.write(c, speed << 20 | 1 << 27);
        device.input.write(c + 4, u32::from(port) << 16);
        let ep0 = 2 * c;
        device.input.write(
            ep0 + 4,
            ERROR_RETRIES << 1 | ENDPOINT_CONTROL << 3 | packet_size_for(speed) << 16,
        );
        device.input.write(ep0 + 8, device.control_ring.base());
        device.input.write(ep0 + 16, 8u32);
        let input = device.input.phys();
        self.devices.insert(slot, device);
        self.command(Trb {
            param: input,
            control: Controller::trb(TRB_ADDRESS_DEVICE, slot, 0),
            ..Trb::default()
        })?;
        Ok(slot)
    }

    fn fix_packet_size(&mut self, slot: u8) -> Result<(), UsbError> {
        self.control(slot, Request::descriptor(DESCRIPTOR_DEVICE, 8))?;
        let c = self.context_bytes;
        let device = self.devices.get(&slot).ok_or(UsbError::Gone)?;
        let reported = u32::from(device.buffer.read::<u8>(7));
        if !matches!(reported, 8 | 16 | 32 | 64)
            || reported == packet_size_for(device.speed)
            || device.speed > SPEED_HIGH
        {
            return Ok(());
        }
        device.input.zero(0, 3 * c);
        device.input.write(4, 0b10u32);
        device
            .input
            .write(2 * c + 4, ERROR_RETRIES << 1 | ENDPOINT_CONTROL << 3 | reported << 16);
        device.input.write(2 * c + 8, device.control_ring.dequeue_pointer());
        let input = device.input.phys();
        self.command(Trb {
            param: input,
            control: Controller::trb(TRB_EVALUATE_CONTEXT, slot, 0),
            ..Trb::default()
        })
        .map(|_| ())
    }

    fn descriptor(&mut self, slot: u8, kind: u16, length: u16) -> Result<Vec<u8>, UsbError> {
        self.request(slot, Request::descriptor(kind, length))
    }

    fn enumerate(&mut self, port: u8) -> Result<u8, UsbError> {
        let speed = self.reset_port(port)?;
        let slot = self.create(port, speed)?;
        let result = self.configure(slot);
        if result.is_err() {
            self.remove(slot);
        }
        result.map(|()| slot)
    }

    fn configure(&mut self, slot: u8) -> Result<(), UsbError> {
        self.fix_packet_size(slot)?;
        let device = self.descriptor(slot, DESCRIPTOR_DEVICE, DEVICE_DESCRIPTOR_BYTES)?;
        let vendor = u16::from_le_bytes([device[8], device[9]]);
        let product = u16::from_le_bytes([device[10], device[11]]);
        let port = self.devices.get(&slot).map_or(0, |d| d.port);
        if device[4] == CLASS_HUB {
            hxrt::println!(
                "hxusb: {}: port {port}: {vendor:04x}:{product:04x} is a hub, not supported yet",
                self.name
            );
            return Err(UsbError::Malformed);
        }
        let header = self.descriptor(slot, DESCRIPTOR_CONFIGURATION, CONFIGURATION_HEADER_BYTES)?;
        let total =
            u16::from_le_bytes([header[2], header[3]]).clamp(CONFIGURATION_HEADER_BYTES, CONTROL_BUFFER_BYTES as u16);
        let configuration = self.descriptor(slot, DESCRIPTOR_CONFIGURATION, total)?;
        let interfaces = interfaces(&configuration);
        if interfaces.is_empty() {
            hxrt::println!(
                "hxusb: {}: port {port}: {vendor:04x}:{product:04x} has no input interface, ignored",
                self.name
            );
            return Err(UsbError::Malformed);
        }
        self.control(
            slot,
            Request {
                kind: 0,
                request: SET_CONFIGURATION,
                value: u16::from(header[5]),
                index: 0,
                length: 0,
                payload: 0,
            },
        )?;
        let mut ready = Vec::new();
        for interface in interfaces {
            match self.prepare(slot, &interface) {
                Ok(hid) => ready.push(hid),
                Err(e) => hxrt::println!(
                    "hxusb: {}: port {port}: interface {} skipped: {e:?}",
                    self.name,
                    interface.number
                ),
            }
        }
        if ready.is_empty() {
            return Err(UsbError::Malformed);
        }
        let what = crate::hid::describe(&ready);
        let device = self.devices.get_mut(&slot).ok_or(UsbError::Gone)?;
        device.interfaces = ready;
        self.add_endpoints(slot)?;
        self.start_interfaces(slot);
        hxrt::println!("hxusb: {}: port {port}: {vendor:04x}:{product:04x} {what}", self.name);
        Ok(())
    }

    fn add_endpoints(&mut self, slot: u8) -> Result<(), UsbError> {
        let c = self.context_bytes;
        let device = self.devices.get(&slot).ok_or(UsbError::Gone)?;
        let interfaces = &device.interfaces;
        let last = interfaces.iter().map(|i| i.dci).max().unwrap_or(CONTROL_DCI);
        device.input.zero(0, PAGE_BYTES);
        let added = interfaces.iter().fold(1u32, |flags, i| flags | 1 << i.dci);
        device.input.write(4, added);
        let slot_context: u32 = device.output.read(0);
        device
            .input
            .write(c, (slot_context & !(0x1f << 27)) | u32::from(last) << 27);
        device.input.write(c + 4, device.output.read::<u32>(4));
        for interface in interfaces {
            let at = c * (usize::from(interface.dci) + 1);
            interface.write_context(&device.input, at, device.speed);
        }
        let input = device.input.phys();
        self.command(Trb {
            param: input,
            control: Controller::trb(TRB_CONFIGURE_ENDPOINT, slot, 0),
            ..Trb::default()
        })
        .map(|_| ())
    }

    pub fn remove(&mut self, slot: u8) {
        let Some(device) = self.devices.remove(&slot) else {
            return;
        };
        for interface in &device.interfaces {
            interface.reader.detach(&self.feed);
        }
        let _ = self.command(Trb {
            control: Controller::trb(TRB_DISABLE_SLOT, slot, 0),
            ..Trb::default()
        });
        self.set_device_context(slot, 0);
    }

    pub fn service_ports(&mut self) {
        let now = time::ticks();
        for port in 1..=self.ports {
            if self.port_info[usize::from(port)].retry_at.is_some_and(|at| now >= at) {
                self.port_info[usize::from(port)].retry_at = None;
                if !self.changed.contains(&port) {
                    self.changed.push(port);
                }
            }
        }
        while let Some(port) = self.changed.pop() {
            self.port_changed(port);
        }
    }

    pub fn next_retry(&self) -> Option<u64> {
        self.port_info.iter().filter_map(|p| p.retry_at).min()
    }

    fn port_changed(&mut self, port: u8) {
        let status = self.port_status(port);
        self.clear_port_changes(port);
        let connected = status & PORT_CONNECTED != 0;
        let replugged = status & PORT_CONNECT_CHANGE != 0;
        let attached: Vec<u8> = self
            .devices
            .values()
            .filter(|d| d.port == port)
            .map(|d| d.slot)
            .collect();
        if !connected || replugged {
            for slot in &attached {
                self.remove(*slot);
                hxrt::println!("hxusb: {}: port {port}: disconnected", self.name);
            }
            self.port_info[usize::from(port)] = Default::default();
        } else if !attached.is_empty() {
            return;
        }
        if !connected || self.port_info[usize::from(port)].ignored {
            return;
        }
        self.pause(DEBOUNCE_NS);
        if self.port_status(port) & PORT_CONNECTED == 0 {
            return;
        }
        if let Err(e) = self.enumerate(port) {
            self.failed(port, e);
        }
    }

    pub fn failed(&mut self, port: u8, error: UsbError) {
        match self.port_info[usize::from(port)].fail(error, deadline_after(RETRY_DELAY_NS)) {
            true => hxrt::println!("hxusb: {}: port {port}: {error:?}, trying again", self.name),
            false => hxrt::println!(
                "hxusb: {}: port {port}: device keeps failing ({error:?}), ignored until it is plugged in again",
                self.name
            ),
        }
    }

    pub fn transfer_done(&mut self, event: Trb) {
        let (slot, dci) = (event.slot(), event.endpoint());
        let Some(device) = self.devices.get_mut(&slot) else {
            return;
        };
        let Some(index) = device.interfaces.iter().position(|i| i.dci == dci) else {
            return;
        };
        let completion = event.completion();
        if completion == SUCCESS || completion == crate::xhci::SHORT_PACKET {
            device.interfaces[index].completed(&event, &self.feed);
            let device = self.devices.get_mut(&slot);
            if let Some(device) = device {
                device.interfaces[index].requeue(&event);
            }
            self.ring(slot, dci);
            return;
        }
        let port = device.port;
        if device.errors.note(time::ticks(), time::ns_to_ticks(ERROR_WINDOW_NS)) {
            hxrt::println!(
                "hxusb: {}: port {port}: too many errors, resetting the device",
                self.name
            );
            self.remove(slot);
            self.failed(port, UsbError::Timeout);
            return;
        }
        if let Some(device) = self.devices.get_mut(&slot) {
            device.interfaces[index].forget_inflight();
        }
        self.recover_endpoint(slot, dci, false);
        self.start_interfaces(slot);
    }

    pub fn start_interfaces(&mut self, slot: u8) {
        let Some(device) = self.devices.get_mut(&slot) else {
            return;
        };
        let mut doorbells = Vec::new();
        for interface in &mut device.interfaces {
            if interface.fill() {
                doorbells.push(interface.dci);
            }
        }
        for dci in doorbells {
            self.ring(slot, dci);
        }
    }
}

const PAGE_BYTES: usize = hxrt::space::PAGE_SIZE;

impl Device {
    fn dequeue_of(&self, dci: u8) -> Option<u64> {
        match dci {
            CONTROL_DCI => Some(self.control_ring.dequeue_pointer()),
            _ => self
                .interfaces
                .iter()
                .find(|i| i.dci == dci)
                .map(|i| i.ring.dequeue_pointer()),
        }
    }
}
