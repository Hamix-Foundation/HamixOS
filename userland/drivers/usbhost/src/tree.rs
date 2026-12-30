use alloc::collections::BTreeMap;
use alloc::string::String;
use alloc::vec::Vec;
use core::fmt;

use crate::hid::{self, Feed, Host, Reader};
use crate::request::{
    DESCRIPTOR_CONFIGURATION, DESCRIPTOR_DEVICE, ErrorWindow, GET_DESCRIPTOR, PortInfo, Request, SET_CONFIGURATION,
    UsbError,
};

pub const SHARED_BYTES: usize = 0x10000;
pub const REPORT_BYTES: usize = 512;
pub const MAX_CONTROL_BYTES: usize = 4096;
pub const MILLISECOND: u64 = 1_000_000;
pub const RECOVERY_NS: u64 = 20 * MILLISECOND;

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

const ROOT: u8 = 0;
const LAST_ADDRESS: u8 = 127;
const MAX_DEPTH: u8 = 5;
const MAX_HUB_PORTS: u8 = 15;
const DEVICE_DESCRIPTOR_BYTES: u16 = 18;
const CONFIGURATION_HEADER_BYTES: u16 = 9;
const ERROR_WINDOW_NS: u64 = 1000 * MILLISECOND;
const SETTLE_NS: u64 = 100 * MILLISECOND;
const HUB_RESET_NS: u64 = 500 * MILLISECOND;
const RETRY_NS: u64 = 300 * MILLISECOND;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Speed {
    Full,
    Low,
    High,
}

#[derive(Clone, Copy)]
pub struct Route {
    pub speed: Speed,
    pub translator: u8,
    pub translator_port: u8,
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

#[derive(Clone, Copy)]
pub struct Target {
    pub address: u8,
    pub route: Route,
    pub packet: u16,
}

pub struct Connection {
    pub is_present: bool,
    pub is_new: bool,
}

pub enum Report {
    Pending,
    Ready(usize),
    Failed,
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

pub trait Engine {
    type Board: Board;

    fn board(&self) -> &Self::Board;
    fn ports(&self) -> u8;
    fn is_alive(&self) -> bool;
    fn control(&mut self, target: Target, request: &Request) -> Result<Vec<u8>, UsbError>;
    fn has_changed(&self, port: u8) -> bool;
    fn is_connected(&self, port: u8) -> bool;
    fn take_changes(&mut self, port: u8) -> Connection;
    fn reset_port(&mut self, port: u8) -> Result<Speed, UsbError>;
    fn open(&mut self, target: Target, endpoint: u8) -> Result<usize, UsbError>;
    fn close(&mut self, queues: u32) -> Result<(), UsbError>;
    fn report(&mut self, queue: usize, out: &mut [u8; REPORT_BYTES]) -> Report;
    fn arm(&mut self, queue: usize);
    fn restart(&mut self, queue: usize);
}

pub fn deadline(board: &impl Board, ns: u64) -> u64 {
    board.now_ns().saturating_add(ns)
}

pub struct Controller<E: Engine> {
    engine: E,
    devices: BTreeMap<u8, Device>,
    attempts: BTreeMap<Place, PortInfo>,
    changed: Vec<Place>,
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

impl<E: Engine> Host for Controller<E> {
    type Feed = E::Board;

    fn request(&mut self, address: u8, request: Request) -> Result<Vec<u8>, UsbError> {
        let device = self.devices.get(&address).ok_or(UsbError::Gone)?;
        let target = Target {
            address,
            route: device.route,
            packet: device.packet,
        };
        self.control(target, &request)
    }

    fn feed(&self) -> &E::Board {
        self.engine.board()
    }

    fn say(&self, text: fmt::Arguments) {
        self.engine.board().say(text);
    }
}

impl<E: Engine> Controller<E> {
    pub fn new(engine: E) -> Self {
        let changed = (1..=engine.ports())
            .filter(|&port| engine.is_connected(port))
            .map(|port| Place { hub: ROOT, port })
            .collect();
        Self {
            engine,
            devices: BTreeMap::new(),
            attempts: BTreeMap::new(),
            changed,
        }
    }

    pub fn ports(&self) -> u8 {
        self.engine.ports()
    }

    pub fn is_alive(&self) -> bool {
        self.engine.is_alive()
    }

    fn pause(&self, ns: u64) {
        self.engine.board().pause(ns);
    }

    fn deadline(&self, ns: u64) -> u64 {
        deadline(self.engine.board(), ns)
    }

    fn control(&mut self, target: Target, request: &Request) -> Result<Vec<u8>, UsbError> {
        let answer = self.engine.control(target, request);
        if answer.is_err() && target.route.speed != Speed::High && target.route.translator != 0 {
            self.free_translator(target);
        }
        answer
    }

    fn free_translator(&mut self, target: Target) {
        let clear = Request {
            kind: HOST_TO_PORT,
            request: CLEAR_TRANSLATOR_BUFFER,
            value: u16::from(target.address) << 4,
            index: ONLY_TRANSLATOR,
            length: 0,
            payload: 0,
        };
        let _ = self.request(target.route.translator, clear);
    }

    fn hub_request(&mut self, place: Place, request: u8, feature: u16) -> Result<(), UsbError> {
        let request = Request {
            kind: HOST_TO_PORT,
            request,
            value: feature,
            index: place.port.into(),
            length: 0,
            payload: 0,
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
            payload: 0,
        };
        match self.request(place.hub, request)?[..] {
            [a, b, c, d] => Ok((u16::from_le_bytes([a, b]), u16::from_le_bytes([c, d]))),
            _ => Err(UsbError::Malformed),
        }
    }

    fn take_changes(&mut self, place: Place) -> Result<(bool, bool), UsbError> {
        if place.hub == ROOT {
            let Connection { is_present, is_new } = self.engine.take_changes(place.port);
            return Ok((is_present, is_new));
        }
        let (status, changes) = self.hub_port(place)?;
        for kind in (0..HUB_CHANGE_KINDS).filter(|kind| changes & 1 << kind != 0) {
            self.hub_request(place, CLEAR_FEATURE, FEATURE_FIRST_CHANGE + kind)?;
        }
        Ok((status & 1 != 0, changes & HUB_CONNECT_CHANGE != 0))
    }

    fn reset_port(&mut self, place: Place) -> Result<Route, UsbError> {
        let route = match place.hub {
            ROOT => Route {
                speed: self.engine.reset_port(place.port)?,
                translator: 0,
                translator_port: 0,
            },
            _ => self.reset_hub_port(place)?,
        };
        self.pause(RECOVERY_NS);
        Ok(route)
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
            if self.engine.board().now_ns() >= deadline {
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
        let target = |packet| Target {
            address: 0,
            route,
            packet,
        };
        let first_packet = if route.speed == Speed::High { 64 } else { 8 };
        let start = Request::descriptor(DESCRIPTOR_DEVICE, 8);
        let start = self.control(target(first_packet), &start)?;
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
            payload: 0,
        };
        self.control(target(packet), &assign)?;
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
            payload: 0,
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
            payload: 0,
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
        let device = self.devices.get_mut(&address).ok_or(UsbError::Gone)?;
        let target = Target {
            address,
            route: device.route,
            packet: packet.min(REPORT_BYTES as u16),
        };
        let opened = match packet {
            0 => Err(UsbError::Malformed),
            _ => self.engine.open(target, endpoint),
        };
        match opened {
            Ok(queue) => {
                device.pipes.push(Pipe { queue, endpoint, role });
                Ok(())
            }
            Err(e) => {
                if let Role::Input(reader) = &role {
                    reader.detach(self.engine.board());
                }
                Err(e)
            }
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
                    reader.detach(self.engine.board());
                }
            }
        }
        if freed != 0 && self.engine.close(freed).is_err() {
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
        let (queue, endpoint) = (pipe.queue, pipe.endpoint);
        let mut data = [0; REPORT_BYTES];
        let length = match self.engine.report(queue, &mut data) {
            Report::Pending => return,
            Report::Ready(length) => length,
            Report::Failed => {
                let is_hopeless = device.errors.note(self.engine.board().now_ns(), ERROR_WINDOW_NS);
                return self.recover(address, place, (queue, endpoint), is_hopeless);
            }
        };
        let data = &data[..length];
        match &mut pipe.role {
            Role::Input(reader) => reader.report(data, self.engine.board()),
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
        self.engine.arm(queue);
    }

    fn recover(&mut self, address: u8, place: Place, (queue, endpoint): (usize, u8), is_hopeless: bool) {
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
            payload: 0,
        };
        let _ = self.request(address, clear);
        self.engine.restart(queue);
    }

    pub fn service_ports(&mut self) {
        for port in 1..=self.engine.ports() {
            if self.engine.has_changed(port) {
                self.note_change(Place { hub: ROOT, port });
            }
        }
        let now = self.engine.board().now_ns();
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
