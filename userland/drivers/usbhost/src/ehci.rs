use alloc::collections::BTreeMap;
use alloc::string::String;
use alloc::vec::Vec;
use core::fmt;

use crate::hid::{self, Feed, Host, Reader};
use crate::request::{
    DESCRIPTOR_CONFIGURATION, DESCRIPTOR_DEVICE, DEVICE_TO_HOST, ErrorWindow, GET_DESCRIPTOR, PortInfo, Request,
    SET_CONFIGURATION, UsbError,
};

const HCSPARAMS: usize = 0x04;
const HCCPARAMS: usize = 0x08;
const PORT_COUNT_MASK: u32 = 0xf;
const PORT_POWER_CONTROL: u32 = 1 << 4;
const WIDE_ADDRESSES: u32 = 1;

const COMMAND: usize = 0x00;
const STATUS: usize = 0x04;
const INTERRUPTS: usize = 0x08;
const SEGMENT: usize = 0x10;
const PERIODIC_BASE: usize = 0x14;
const ASYNC_BASE: usize = 0x18;
const CONFIGURED: usize = 0x40;
const PORTS: usize = 0x44;

const RUN: u32 = 1 << 0;
const HOST_RESET: u32 = 1 << 1;
const PERIODIC_ENABLE: u32 = 1 << 4;
const ASYNC_ENABLE: u32 = 1 << 5;
const THRESHOLD_1MS: u32 = 8 << 16;
const SYSTEM_ERROR: u32 = 1 << 4;
const HALTED: u32 = 1 << 12;
const PERIODIC_RUNS: u32 = 1 << 14;
const ASYNC_RUNS: u32 = 1 << 15;

const PORT_CONNECTED: u32 = 1 << 0;
const PORT_CONNECT_CHANGE: u32 = 1 << 1;
const PORT_ENABLED: u32 = 1 << 2;
const PORT_CHANGES: u32 = 1 << 1 | 1 << 3 | 1 << 5;
const PORT_RESET: u32 = 1 << 8;
const PORT_POWER: u32 = 1 << 12;

const HUB_PORT_ENABLED: u16 = 1 << 1;
const HUB_PORT_LOW_SPEED: u16 = 1 << 9;
const HUB_PORT_HIGH_SPEED: u16 = 1 << 10;
const HUB_CONNECT_CHANGE: u16 = 1 << 0;
const HUB_RESET_CHANGE: u16 = 1 << 4;
const HUB_CHANGE_KINDS: u16 = 5;
const FEATURE_PORT_RESET: u16 = 4;
const FEATURE_PORT_POWER: u16 = 8;
const FEATURE_FIRST_CHANGE: u16 = 16;
const DESCRIPTOR_HUB: u16 = 0x29;
const HUB_DESCRIPTOR_BYTES: u16 = 8;
const CLASS_HUB: u8 = 9;
const HUB_TO_HOST: u8 = 0xa0;
const PORT_TO_HOST: u8 = 0xa3;
const HOST_TO_PORT: u8 = 0x23;
const GET_STATUS: u8 = 0;
const CLEAR_FEATURE: u8 = 1;
const SET_FEATURE: u8 = 3;
const SET_ADDRESS: u8 = 5;
const CLEAR_TRANSLATOR_BUFFER: u8 = 8;
const ONLY_TRANSLATOR: u16 = 1;
const TO_ENDPOINT: u8 = 0x02;

const TERMINATE: u32 = 1;
const LINK_QUEUE: u32 = 1 << 1;
const FRAMES: usize = 1024;

const QUEUE_BYTES: usize = 128;
const QUEUES: usize = 32;
const CONTROL_QUEUE: usize = 0;
const QUEUE_ENDPOINT: usize = 0x04;
const QUEUE_SCHEDULE: usize = 0x08;
const QUEUE_CURRENT: usize = 0x0c;
const QUEUE_NEXT: usize = 0x10;
const QUEUE_ALTERNATE: usize = 0x14;
const QUEUE_TOKEN: usize = 0x18;
const TOGGLE_FROM_TRANSFER: u32 = 1 << 14;
const LIST_HEAD: u32 = 1 << 15;
const SLOW_CONTROL: u32 = 1 << 27;
const ONE_PER_FRAME: u32 = 1 << 30;
const SPLIT_START_SLOTS: usize = 4;
const COMPLETE_SPLITS: u32 = 0b111 << 2;

const TRANSFER_BYTES: usize = 64;
const TRANSFER_ALTERNATE: usize = 0x04;
const TRANSFER_TOKEN: usize = 0x08;
const TRANSFER_BUFFERS: usize = 0x0c;
const TRANSFER_BUFFERS_HIGH: usize = 0x20;
const ACTIVE: u32 = 1 << 7;
const HALTED_TRANSFER: u32 = 1 << 6;
const TO_DEVICE: u32 = 0;
const TO_HOST: u32 = 1 << 8;
const SETUP: u32 = 2 << 8;
const THREE_TRIES: u32 = 3 << 10;
const TOGGLE: u32 = 1 << 31;
const LENGTH_SHIFT: u32 = 16;
const LENGTH_MASK: u32 = 0x7fff;

const FRAME_LIST: usize = 0x0000;
const QUEUE_AREA: usize = 0x1000;
const TRANSFER_AREA: usize = 0x2000;
const SETUP_BUFFER: usize = 0x3000;
const CONTROL_BUFFER: usize = 0x4000;
const REPORT_AREA: usize = 0x5000;
const REPORT_BYTES: usize = 512;
pub const SHARED_BYTES: usize = 0x10000;
const SETUP_TRANSFER: usize = 0;
const DATA_TRANSFER: usize = QUEUES;
const STATUS_TRANSFER: usize = QUEUES + 1;

const ROOT: u8 = 0;
const LAST_ADDRESS: u8 = 127;
const MAX_DEPTH: u8 = 5;
const MAX_HUB_PORTS: u8 = 15;
const MAX_CONTROL_BYTES: usize = 4096;
const SETUP_BYTES: usize = 8;
const DEVICE_DESCRIPTOR_BYTES: u16 = 18;
const CONFIGURATION_HEADER_BYTES: u16 = 9;

const MILLISECOND: u64 = 1_000_000;
const HANDSHAKE_NS: u64 = 100 * MILLISECOND;
const HANDSHAKE_STEP_NS: u64 = 100_000;
const ERROR_WINDOW_NS: u64 = 1000 * MILLISECOND;
const CONTROL_NS: u64 = 1000 * MILLISECOND;
const SETTLE_NS: u64 = 100 * MILLISECOND;
const ROOT_RESET_NS: u64 = 50 * MILLISECOND;
const HUB_RESET_NS: u64 = 500 * MILLISECOND;
const RECOVERY_NS: u64 = 20 * MILLISECOND;
const RETRY_NS: u64 = 300 * MILLISECOND;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Speed {
    Full,
    Low,
    High,
}

impl Speed {
    const fn code(self) -> u32 {
        match self {
            Self::Full => 0,
            Self::Low => 1,
            Self::High => 2,
        }
    }
}

#[derive(Clone, Copy)]
struct Route {
    speed: Speed,
    translator: u8,
    translator_port: u8,
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Place {
    hub: u8,
    port: u8,
}

enum Role {
    Input(Reader),
    HubChanges,
}

struct Pipe {
    queue: usize,
    endpoint: u8,
    packet: u16,
    role: Role,
}

struct Device {
    place: Place,
    route: Route,
    depth: u8,
    packet: u16,
    pipes: Vec<Pipe>,
    errors: ErrorWindow,
}

pub trait Board: Feed {
    fn read(&self, register: usize) -> u32;
    fn write(&self, register: usize, value: u32);
    fn load(&self, offset: usize) -> u32;
    fn store(&self, offset: usize, value: u32);
    fn copy_out(&self, offset: usize, out: &mut [u8]);
    fn settle(&self);
    fn bus_address(&self) -> u64;
    fn now_ns(&self) -> u64;
    fn pause(&self, ns: u64);
    fn say(&self, text: fmt::Arguments);
}

pub struct Controller<B: Board> {
    board: B,
    op: usize,
    pub ports: u8,
    devices: BTreeMap<u8, Device>,
    attempts: BTreeMap<Place, PortInfo>,
    changed: Vec<Place>,
    queues_in_use: u32,
}

const fn queue_at(queue: usize) -> usize {
    QUEUE_AREA + queue * QUEUE_BYTES
}

const fn transfer_at(transfer: usize) -> usize {
    TRANSFER_AREA + transfer * TRANSFER_BYTES
}

const fn report_at(queue: usize) -> usize {
    REPORT_AREA + queue * REPORT_BYTES
}

fn endpoint_word(address: u8, endpoint: u8, speed: Speed, packet: u16) -> u32 {
    u32::from(address) | u32::from(endpoint & 0xf) << 8 | speed.code() << 12 | u32::from(packet) << 16
}

fn translator_bits(route: Route) -> u32 {
    match route.speed {
        Speed::High => 0,
        _ => u32::from(route.translator) << 16 | u32::from(route.translator_port) << 23,
    }
}

fn schedule_word(route: Route, queue: usize) -> u32 {
    let start = queue % SPLIT_START_SLOTS;
    let splits = match route.speed {
        Speed::High => 0,
        _ => COMPLETE_SPLITS << start << 8,
    };
    ONE_PER_FRAME | 1 << start | splits | translator_bits(route)
}

fn hub_endpoint(configuration: &[u8]) -> Option<(u8, u16)> {
    let mut at = 0;
    while let Some(d) = configuration.get(at..) {
        let length = usize::from(*d.first()?);
        if length < 2 {
            return None;
        }
        if length >= 7 && d.len() >= 7 && d[1] == hid::DESCRIPTOR_ENDPOINT && d[2] & 0x80 != 0 && d[3] & 3 == 3 {
            return Some((d[2], u16::from_le_bytes([d[4], d[5]]) & 0x7ff));
        }
        at += length;
    }
    None
}

impl<B: Board> Host for Controller<B> {
    type Feed = B;

    fn request(&mut self, address: u8, request: Request) -> Result<Vec<u8>, UsbError> {
        let device = self.devices.get(&address).ok_or(UsbError::Gone)?;
        let (route, packet) = (device.route, device.packet);
        self.control(address, route, packet, &request)
    }

    fn feed(&self) -> &B {
        &self.board
    }

    fn say(&self, text: fmt::Arguments) {
        self.board.say(text);
    }
}

impl<B: Board> Controller<B> {
    pub fn start(board: B) -> Result<Self, UsbError> {
        let op = (board.read(0) & 0xff) as usize;
        let (structure, capability) = (board.read(HCSPARAMS), board.read(HCCPARAMS));
        let ports = (structure & PORT_COUNT_MASK) as u8;
        if structure == u32::MAX || ports == 0 || op < HCCPARAMS + 4 || !op.is_multiple_of(4) {
            return Err(UsbError::Malformed);
        }
        let segment = (board.bus_address() >> 32) as u32;
        if segment != 0 && capability & WIDE_ADDRESSES == 0 {
            return Err(UsbError::NoMemory);
        }
        let mut controller = Self {
            board,
            op,
            ports,
            devices: BTreeMap::new(),
            attempts: BTreeMap::new(),
            changed: Vec::new(),
            queues_in_use: 1 << CONTROL_QUEUE,
        };
        controller.reset()?;
        controller.prepare_lists();
        if capability & WIDE_ADDRESSES != 0 {
            controller.write(SEGMENT, segment);
        }
        controller.write(INTERRUPTS, 0);
        controller.write(PERIODIC_BASE, controller.address(FRAME_LIST));
        controller.write(ASYNC_BASE, controller.address(queue_at(CONTROL_QUEUE)));
        controller.write(COMMAND, THRESHOLD_1MS | RUN);
        controller.write(CONFIGURED, 1);
        controller.settles(STATUS, HALTED, 0)?;
        if structure & PORT_POWER_CONTROL != 0 {
            (1..=ports).for_each(|port| controller.write_port(port, PORT_POWER));
        }
        controller.pause(RECOVERY_NS);
        controller.changed = (1..=ports)
            .filter(|&port| controller.port(port) & PORT_CONNECTED != 0)
            .map(|port| Place { hub: ROOT, port })
            .collect();
        Ok(controller)
    }

    fn read(&self, register: usize) -> u32 {
        self.board.read(self.op + register)
    }

    fn write(&self, register: usize, value: u32) {
        self.board.write(self.op + register, value);
    }

    fn address(&self, offset: usize) -> u32 {
        self.board.bus_address() as u32 + offset as u32
    }

    fn pause(&self, ns: u64) {
        self.board.pause(ns);
    }

    fn deadline(&self, ns: u64) -> u64 {
        self.board.now_ns().saturating_add(ns)
    }

    fn settles(&self, register: usize, mask: u32, wanted: u32) -> Result<(), UsbError> {
        let deadline = self.deadline(HANDSHAKE_NS);
        while self.read(register) & mask != wanted {
            if self.board.now_ns() >= deadline {
                return Err(UsbError::Timeout);
            }
            self.pause(HANDSHAKE_STEP_NS);
        }
        Ok(())
    }

    fn reset(&self) -> Result<(), UsbError> {
        self.write(COMMAND, self.read(COMMAND) & !(RUN | PERIODIC_ENABLE | ASYNC_ENABLE));
        self.settles(STATUS, HALTED, HALTED)?;
        self.write(COMMAND, HOST_RESET);
        self.settles(COMMAND, HOST_RESET, 0)
    }

    fn switch(&self, enable: u32, runs: u32, on: bool) -> Result<(), UsbError> {
        let command = self.read(COMMAND) & !enable;
        self.write(COMMAND, if on { command | enable } else { command });
        self.settles(STATUS, runs, if on { runs } else { 0 })
    }

    pub fn is_alive(&self) -> bool {
        let status = self.read(STATUS);
        status != u32::MAX && status & (SYSTEM_ERROR | HALTED) == 0
    }

    fn prepare_lists(&self) {
        (0..FRAMES).for_each(|frame| self.board.store(FRAME_LIST + frame * 4, TERMINATE));
        let head = queue_at(CONTROL_QUEUE);
        self.board.store(head, self.address(head) | LINK_QUEUE);
        self.board.store(head + QUEUE_ENDPOINT, LIST_HEAD);
        self.board.store(head + QUEUE_NEXT, TERMINATE);
        self.board.store(head + QUEUE_ALTERNATE, TERMINATE);
    }

    fn describe_transfer(&self, transfer: usize, next: u32, token: u32, buffer: usize, length: usize) {
        let at = transfer_at(transfer);
        self.board.store(at, next);
        self.board.store(at + TRANSFER_ALTERNATE, TERMINATE);
        self.board.store(at + TRANSFER_BUFFERS, self.address(buffer));
        let high = (self.board.bus_address() >> 32) as u32;
        self.board.store(at + TRANSFER_BUFFERS_HIGH, high);
        self.board.settle();
        let token = token | ACTIVE | THREE_TRIES | (length as u32) << LENGTH_SHIFT;
        self.board.store(at + TRANSFER_TOKEN, token);
    }

    fn token(&self, transfer: usize) -> u32 {
        self.board.load(transfer_at(transfer) + TRANSFER_TOKEN)
    }

    fn control(&mut self, address: u8, route: Route, packet: u16, request: &Request) -> Result<Vec<u8>, UsbError> {
        let length = usize::from(request.length).min(MAX_CONTROL_BYTES);
        let incoming = request.kind & DEVICE_TO_HOST != 0;
        if length > 0 && !incoming {
            return Err(UsbError::Malformed);
        }
        let setup = request.packet(length as u16);
        self.board.store(SETUP_BUFFER, setup as u32);
        self.board.store(SETUP_BUFFER + 4, (setup >> 32) as u32);
        let link = |transfer| self.address(transfer_at(transfer));
        let after_setup = if length > 0 { DATA_TRANSFER } else { STATUS_TRANSFER };
        self.describe_transfer(SETUP_TRANSFER, link(after_setup), SETUP, SETUP_BUFFER, SETUP_BYTES);
        if length > 0 {
            let next = link(STATUS_TRANSFER);
            self.describe_transfer(DATA_TRANSFER, next, TO_HOST | TOGGLE, CONTROL_BUFFER, length);
        }
        let status = if length > 0 { TO_DEVICE } else { TO_HOST };
        self.describe_transfer(STATUS_TRANSFER, TERMINATE, status | TOGGLE, SETUP_BUFFER, 0);
        let head = queue_at(CONTROL_QUEUE);
        let slow = if route.speed == Speed::High { 0 } else { SLOW_CONTROL };
        let endpoint = endpoint_word(address, 0, route.speed, packet) | LIST_HEAD | TOGGLE_FROM_TRANSFER | slow;
        self.board.store(head + QUEUE_ENDPOINT, endpoint);
        self.board
            .store(head + QUEUE_SCHEDULE, ONE_PER_FRAME | translator_bits(route));
        self.board.store(head + QUEUE_CURRENT, 0u32);
        self.board.store(head + QUEUE_ALTERNATE, TERMINATE);
        self.board.store(head + QUEUE_TOKEN, 0u32);
        self.board.store(head + QUEUE_NEXT, link(SETUP_TRANSFER));
        self.board.settle();
        let started = self.switch(ASYNC_ENABLE, ASYNC_RUNS, true);
        let finished = started.and_then(|()| self.await_control(length > 0));
        self.switch(ASYNC_ENABLE, ASYNC_RUNS, false)?;
        self.board.store(head + QUEUE_NEXT, TERMINATE);
        if finished.is_err() {
            self.free_translator(address, route);
        }
        finished?;
        let left = match length {
            0 => 0,
            _ => (self.token(DATA_TRANSFER) >> LENGTH_SHIFT & LENGTH_MASK) as usize,
        };
        let mut data = alloc::vec![0; length.saturating_sub(left)];
        self.board.copy_out(CONTROL_BUFFER, &mut data);
        Ok(data)
    }

    fn free_translator(&mut self, address: u8, route: Route) {
        if route.speed == Speed::High {
            return;
        }
        let clear = Request {
            kind: HOST_TO_PORT,
            request: CLEAR_TRANSLATOR_BUFFER,
            value: u16::from(address) << 4,
            index: ONLY_TRANSLATOR,
            length: 0,
        };
        let _ = self.request(route.translator, clear);
    }

    fn await_control(&self, has_data: bool) -> Result<(), UsbError> {
        let deadline = self.deadline(CONTROL_NS);
        loop {
            let status = self.token(STATUS_TRANSFER);
            let data = if has_data { self.token(DATA_TRANSFER) } else { 0 };
            let faults = [self.token(SETUP_TRANSFER), data, status]
                .iter()
                .filter(|&&token| token & ACTIVE == 0)
                .fold(0, |all, token| all | token & HALTED_TRANSFER);
            match (faults, status & ACTIVE) {
                (0, 0) => return Ok(()),
                (0, _) if self.board.now_ns() >= deadline => return Err(UsbError::Timeout),
                (0, _) => self.pause(MILLISECOND),
                _ => return Err(UsbError::Completion(faults)),
            }
        }
    }

    fn port(&self, port: u8) -> u32 {
        self.read(PORTS + usize::from(port - 1) * 4)
    }

    fn write_port(&self, port: u8, bits: u32) {
        let kept = self.port(port) & !(PORT_CHANGES | PORT_RESET);
        self.write(PORTS + usize::from(port - 1) * 4, kept | bits);
    }

    fn hub_request(&mut self, place: Place, request: u8, feature: u16) -> Result<(), UsbError> {
        let request = Request {
            kind: HOST_TO_PORT,
            request,
            value: feature,
            index: place.port.into(),
            length: 0,
        };
        self.request(place.hub, request).map(drop)
    }

    fn hub_port(&mut self, place: Place) -> Result<(u16, u16), UsbError> {
        let request = Request {
            kind: PORT_TO_HOST,
            request: GET_STATUS,
            value: 0,
            index: place.port.into(),
            length: 4,
        };
        match self.request(place.hub, request)?[..] {
            [a, b, c, d] => Ok((u16::from_le_bytes([a, b]), u16::from_le_bytes([c, d]))),
            _ => Err(UsbError::Malformed),
        }
    }

    fn take_changes(&mut self, place: Place) -> Result<(bool, bool), UsbError> {
        if place.hub == ROOT {
            let status = self.port(place.port);
            self.write_port(place.port, status & PORT_CHANGES);
            return Ok((status & PORT_CONNECTED != 0, status & PORT_CONNECT_CHANGE != 0));
        }
        let (status, changes) = self.hub_port(place)?;
        for kind in (0..HUB_CHANGE_KINDS).filter(|kind| changes & 1 << kind != 0) {
            self.hub_request(place, CLEAR_FEATURE, FEATURE_FIRST_CHANGE + kind)?;
        }
        Ok((status & 1 != 0, changes & HUB_CONNECT_CHANGE != 0))
    }

    fn reset_port(&mut self, place: Place) -> Result<Route, UsbError> {
        let route = match place.hub {
            ROOT => self.reset_root_port(place.port)?,
            _ => self.reset_hub_port(place)?,
        };
        self.pause(RECOVERY_NS);
        Ok(route)
    }

    fn reset_root_port(&self, port: u8) -> Result<Route, UsbError> {
        let register = PORTS + usize::from(port - 1) * 4;
        let kept = self.port(port) & !(PORT_CHANGES | PORT_ENABLED);
        self.write(register, kept | PORT_RESET);
        self.pause(ROOT_RESET_NS);
        self.write_port(port, 0);
        self.settles(register, PORT_RESET, 0)?;
        let status = self.port(port);
        if status & PORT_CONNECTED == 0 {
            return Err(UsbError::Gone);
        }
        match status & PORT_ENABLED {
            0 => Err(UsbError::NeedsCompanion),
            _ => Ok(Route {
                speed: Speed::High,
                translator: 0,
                translator_port: 0,
            }),
        }
    }

    fn reset_hub_port(&mut self, place: Place) -> Result<Route, UsbError> {
        self.hub_request(place, SET_FEATURE, FEATURE_PORT_RESET)?;
        let deadline = self.deadline(HUB_RESET_NS);
        let status = loop {
            self.pause(10 * MILLISECOND);
            let (status, changes) = self.hub_port(place)?;
            if changes & HUB_RESET_CHANGE != 0 {
                break status;
            }
            if self.board.now_ns() >= deadline {
                return Err(UsbError::Timeout);
            }
        };
        self.hub_request(place, CLEAR_FEATURE, FEATURE_FIRST_CHANGE + 4)?;
        if status & HUB_PORT_ENABLED == 0 {
            return Err(UsbError::Gone);
        }
        let speed = match status & (HUB_PORT_LOW_SPEED | HUB_PORT_HIGH_SPEED) {
            0 => Speed::Full,
            HUB_PORT_LOW_SPEED => Speed::Low,
            _ => Speed::High,
        };
        let hub = self.devices.get(&place.hub).ok_or(UsbError::Gone)?.route;
        Ok(match hub.speed {
            Speed::High => Route {
                speed,
                translator: place.hub,
                translator_port: place.port,
            },
            _ => Route { speed, ..hub },
        })
    }

    fn enumerate(&mut self, place: Place) -> Result<(), UsbError> {
        let depth = match place.hub {
            ROOT => 0,
            hub => self.devices.get(&hub).ok_or(UsbError::Gone)?.depth + 1,
        };
        if depth > MAX_DEPTH {
            return Err(UsbError::Malformed);
        }
        let address = (1..=LAST_ADDRESS)
            .find(|address| !self.devices.contains_key(address))
            .ok_or(UsbError::NoMemory)?;
        let route = self.reset_port(place)?;
        let first_packet = if route.speed == Speed::High { 64 } else { 8 };
        let start = Request::descriptor(DESCRIPTOR_DEVICE, 8);
        let start = self.control(0, route, first_packet, &start)?;
        let packet = match (route.speed, start.get(7)) {
            (Speed::Low, Some(8)) => 8,
            (Speed::Full, Some(&size @ (8 | 16 | 32 | 64))) => u16::from(size),
            (Speed::High, Some(64)) => 64,
            _ => return Err(UsbError::Malformed),
        };
        let assign = Request {
            kind: 0,
            request: SET_ADDRESS,
            value: address.into(),
            index: 0,
            length: 0,
        };
        self.control(0, route, packet, &assign)?;
        self.pause(RECOVERY_NS);
        let device = Device {
            place,
            route,
            depth,
            packet,
            pipes: Vec::new(),
            errors: ErrorWindow::default(),
        };
        self.devices.insert(address, device);
        let configured = self.configure(address, place);
        if configured.is_err() {
            self.remove(address);
        }
        configured
    }

    fn descriptor(&mut self, address: u8, kind: u16, length: u16) -> Result<Vec<u8>, UsbError> {
        let data = self.request(address, Request::descriptor(kind, length))?;
        match data.len() < usize::from(length.min(CONFIGURATION_HEADER_BYTES)) {
            true => Err(UsbError::Malformed),
            false => Ok(data),
        }
    }

    fn configure(&mut self, address: u8, place: Place) -> Result<(), UsbError> {
        let device = self.descriptor(address, DESCRIPTOR_DEVICE, DEVICE_DESCRIPTOR_BYTES)?;
        let &[_, _, _, _, class, _, _, _, v0, v1, p0, p1, ..] = &device[..] else {
            return Err(UsbError::Malformed);
        };
        let (vendor, product) = (u16::from_le_bytes([v0, v1]), u16::from_le_bytes([p0, p1]));
        let header = self.descriptor(address, DESCRIPTOR_CONFIGURATION, CONFIGURATION_HEADER_BYTES)?;
        let total = u16::from_le_bytes([header[2], header[3]]);
        let total = total.clamp(CONFIGURATION_HEADER_BYTES, MAX_CONTROL_BYTES as u16);
        let configuration = self.descriptor(address, DESCRIPTOR_CONFIGURATION, total)?;
        let choose = Request {
            kind: 0,
            request: SET_CONFIGURATION,
            value: header[5].into(),
            index: 0,
            length: 0,
        };
        self.request(address, choose)?;
        let what = match class {
            CLASS_HUB => self.open_hub(address, &configuration)?,
            _ => self.open_inputs(address, &configuration)?,
        };
        self.say(format_args!(
            "{}: {vendor:04x}:{product:04x} {what}",
            self.describe(place)
        ));
        Ok(())
    }

    fn describe(&self, place: Place) -> String {
        match place.hub {
            ROOT => alloc::format!("port {}", place.port),
            hub => alloc::format!("hub {hub} port {}", place.port),
        }
    }

    fn open_inputs(&mut self, address: u8, configuration: &[u8]) -> Result<String, UsbError> {
        let mut kinds = Vec::new();
        for interface in hid::interfaces(configuration) {
            match hid::open(self, address, &interface) {
                Ok(reader) => {
                    kinds.push(reader.kind());
                    self.add_pipe(address, interface.endpoint, interface.packet, Role::Input(reader))?;
                }
                Err(e) => self.say(format_args!("interface {} skipped: {e:?}", interface.number)),
            }
        }
        match kinds.is_empty() {
            true => Err(UsbError::NoInput),
            false => Ok(kinds.join(", ")),
        }
    }

    fn open_hub(&mut self, address: u8, configuration: &[u8]) -> Result<String, UsbError> {
        let (endpoint, packet) = hub_endpoint(configuration).ok_or(UsbError::Malformed)?;
        let request = Request {
            kind: HUB_TO_HOST,
            request: GET_DESCRIPTOR,
            value: DESCRIPTOR_HUB << 8,
            index: 0,
            length: HUB_DESCRIPTOR_BYTES,
        };
        let hub = self.request(address, request)?;
        let &[_, _, ports, _, _, power_good, ..] = &hub[..] else {
            return Err(UsbError::Malformed);
        };
        let ports = ports.min(MAX_HUB_PORTS);
        for port in 1..=ports {
            self.hub_request(Place { hub: address, port }, SET_FEATURE, FEATURE_PORT_POWER)?;
        }
        self.pause(u64::from(power_good) * 2 * MILLISECOND + SETTLE_NS);
        self.add_pipe(address, endpoint, packet, Role::HubChanges)?;
        (1..=ports).for_each(|port| self.note_change(Place { hub: address, port }));
        Ok(alloc::format!("hub with {ports} ports"))
    }

    fn note_change(&mut self, place: Place) {
        if !self.changed.contains(&place) {
            self.changed.push(place);
        }
    }

    fn add_pipe(&mut self, address: u8, endpoint: u8, packet: u16, role: Role) -> Result<(), UsbError> {
        let queue = self.queues_in_use.trailing_ones() as usize;
        if queue >= QUEUES || packet == 0 {
            if let Role::Input(reader) = &role {
                reader.detach(&self.board);
            }
            return Err(UsbError::NoMemory);
        }
        let device = self.devices.get_mut(&address).ok_or(UsbError::Gone)?;
        let packet = packet.min(REPORT_BYTES as u16);
        let route = device.route;
        device.pipes.push(Pipe {
            queue,
            endpoint,
            packet,
            role,
        });
        self.queues_in_use |= 1 << queue;
        let at = queue_at(queue);
        self.board.store(
            at + QUEUE_ENDPOINT,
            endpoint_word(address, endpoint, route.speed, packet),
        );
        self.board.store(at + QUEUE_SCHEDULE, schedule_word(route, queue));
        self.board.store(at + QUEUE_CURRENT, 0u32);
        self.board.store(at + QUEUE_ALTERNATE, TERMINATE);
        self.board.store(at + QUEUE_TOKEN, 0u32);
        self.arm(queue, packet);
        self.relink()
    }

    fn arm(&self, queue: usize, packet: u16) {
        self.describe_transfer(queue, TERMINATE, TO_HOST, report_at(queue), packet.into());
        self.board.settle();
        self.board
            .store(queue_at(queue) + QUEUE_NEXT, self.address(transfer_at(queue)));
    }

    fn relink(&self) -> Result<(), UsbError> {
        self.switch(PERIODIC_ENABLE, PERIODIC_RUNS, false)?;
        let mut first = TERMINATE;
        for queue in (CONTROL_QUEUE + 1..QUEUES).filter(|queue| self.queues_in_use & 1 << queue != 0) {
            self.board.store(queue_at(queue), first);
            first = self.address(queue_at(queue)) | LINK_QUEUE;
        }
        (0..FRAMES).for_each(|frame| self.board.store(FRAME_LIST + frame * 4, first));
        self.board.settle();
        match first {
            TERMINATE => Ok(()),
            _ => self.switch(PERIODIC_ENABLE, PERIODIC_RUNS, true),
        }
    }

    fn remove(&mut self, address: u8) {
        let mut doomed = alloc::vec![address];
        let mut freed = 0;
        while let Some(address) = doomed.pop() {
            let Some(device) = self.devices.remove(&address) else {
                continue;
            };
            doomed.extend(
                self.devices
                    .iter()
                    .filter(|(_, child)| child.place.hub == address)
                    .map(|(&child, _)| child),
            );
            self.changed.retain(|place| place.hub != address);
            self.attempts.retain(|place, _| place.hub != address);
            for pipe in &device.pipes {
                freed |= 1 << pipe.queue;
                if let Role::Input(reader) = &pipe.role {
                    reader.detach(&self.board);
                }
            }
        }
        self.queues_in_use &= !freed;
        if freed != 0 && self.relink().is_err() {
            self.queues_in_use |= freed;
            self.say(format_args!("the periodic schedule does not stop"));
        }
    }

    pub fn collect(&mut self) {
        let pipes: Vec<(u8, usize)> = self
            .devices
            .iter()
            .flat_map(|(&address, device)| (0..device.pipes.len()).map(move |pipe| (address, pipe)))
            .collect();
        for (address, pipe) in pipes {
            self.collect_pipe(address, pipe);
        }
    }

    fn collect_pipe(&mut self, address: u8, index: usize) {
        let Some(device) = self.devices.get_mut(&address) else {
            return;
        };
        let place = device.place;
        let Some(pipe) = device.pipes.get_mut(index) else {
            return;
        };
        let (queue, packet, endpoint) = (pipe.queue, pipe.packet, pipe.endpoint);
        let token: u32 = self.board.load(transfer_at(queue) + TRANSFER_TOKEN);
        if token & ACTIVE != 0 {
            return;
        }
        if token & HALTED_TRANSFER != 0 {
            let is_hopeless = device.errors.note(self.board.now_ns(), ERROR_WINDOW_NS);
            return self.recover(address, place, (queue, packet, endpoint), is_hopeless);
        }
        self.board.settle();
        let left = (token >> LENGTH_SHIFT & LENGTH_MASK) as usize;
        let mut data = [0u8; REPORT_BYTES];
        let data = &mut data[..usize::from(packet).saturating_sub(left)];
        self.board.copy_out(report_at(queue), data);
        match &mut pipe.role {
            Role::Input(reader) => reader.report(data, &self.board),
            Role::HubChanges => {
                let changed = |port: &u8| {
                    data.get(usize::from(port / 8))
                        .is_some_and(|byte| byte & 1 << (port % 8) != 0)
                };
                for port in (1..=MAX_HUB_PORTS).filter(changed) {
                    let place = Place { hub: address, port };
                    if !self.changed.contains(&place) {
                        self.changed.push(place);
                    }
                }
            }
        }
        self.arm(queue, packet);
    }

    fn recover(&mut self, address: u8, place: Place, (queue, packet, endpoint): (usize, u16, u8), is_hopeless: bool) {
        if is_hopeless {
            self.say(format_args!(
                "{}: too many errors, resetting the device",
                self.describe(place)
            ));
            self.remove(address);
            return self.failed(place, UsbError::Timeout);
        }
        let clear = Request {
            kind: TO_ENDPOINT,
            request: CLEAR_FEATURE,
            value: 0,
            index: endpoint.into(),
            length: 0,
        };
        let _ = self.request(address, clear);
        self.board.store(queue_at(queue) + QUEUE_TOKEN, 0u32);
        self.arm(queue, packet);
    }

    pub fn service_ports(&mut self) {
        for port in 1..=self.ports {
            if self.port(port) & PORT_CONNECT_CHANGE != 0 {
                self.note_change(Place { hub: ROOT, port });
            }
        }
        let now = self.board.now_ns();
        let due: Vec<Place> = self
            .attempts
            .iter_mut()
            .filter_map(|(&place, info)| info.retry_at.take_if(|at| now >= *at).map(|_| place))
            .collect();
        due.into_iter().for_each(|place| self.note_change(place));
        while let Some(place) = self.changed.pop() {
            if let Err(e) = self.port_changed(place) {
                self.failed(place, e);
            }
            self.collect();
        }
    }

    fn port_changed(&mut self, place: Place) -> Result<(), UsbError> {
        let (is_connected, is_replugged) = self.take_changes(place)?;
        let attached = self
            .devices
            .iter()
            .find(|(_, device)| device.place == place)
            .map(|(&address, _)| address);
        if !is_connected || is_replugged {
            self.attempts.remove(&place);
            if let Some(address) = attached {
                self.remove(address);
                self.say(format_args!("{}: disconnected", self.describe(place)));
            }
        } else if attached.is_some() {
            return Ok(());
        }
        if !is_connected || self.attempts.get(&place).is_some_and(|info| info.ignored) {
            return Ok(());
        }
        self.pause(SETTLE_NS);
        self.enumerate(place)
    }

    fn failed(&mut self, place: Place, error: UsbError) {
        let what = self.describe(place);
        if place.hub != ROOT && !self.devices.contains_key(&place.hub) {
            return;
        }
        let retry_at = self.deadline(RETRY_NS);
        let info = self.attempts.entry(place).or_default();
        match info.fail(error, retry_at) {
            true => self.say(format_args!("{what}: {error:?}, trying again")),
            false => self.say(format_args!("{what}: ignored until it is plugged in again ({error:?})")),
        }
    }
}

impl<B: Board> Drop for Controller<B> {
    fn drop(&mut self) {
        if self.reset().is_err() {
            self.say(format_args!("the controller does not stop"));
        }
    }
}
