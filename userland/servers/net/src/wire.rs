use alloc::boxed::Box;
use alloc::vec;
use alloc::vec::Vec;

use hxdriver::dma::{self, Block};
use hxdriver::pci::{self, Function};
use hxdriver::wake::Interrupt;
use hxdriver::{DeviceError, Mmio, virtio};
#[cfg(feature = "orangepi-zero2w")]
use hxnic::allwinner::{self, Allwinner, Identity};
use hxnic::atheros::{self, Atheros};
use hxnic::intel::{self, Intel};
use hxnic::intel_wireless::{self, IntelWireless};
use hxnic::realtek::{self, Realtek};
use hxnic::wireless::{Wireless, WirelessCard};
use hxnic::{Board, Card, ETHERNET_MTU, Fault, Memory, Signal, Station};
use hxproto::device::Client;
use hxproto::{Bytes, initrd};
use hxrt::ipc::{Endpoint, Notification};
use hxrt::println;

#[cfg(feature = "radio-model")]
use crate::radio_model::RadioModel;
use crate::virtio_net::{NETWORK, NO_VECTOR, VirtioNet};

const MSIX_VECTOR: u16 = 0;
const MSIX_CAPABILITY: u8 = 0x11;
const LOCAL_ADMINISTERED: u8 = 0x02;
const NANOSECONDS_PER_MICROSECOND: u64 = 1000;
const INITRD: &str = "/svc/initrd";
const FIRMWARE_BYTES_MAX: usize = 4 << 20;
const CARRIER_POLLS: usize = 40;
const CARRIER_INTERVAL_NS: u64 = 100_000_000;

pub fn fallback_station() -> Station {
    let mut station = Station::default();
    hxrt::random::fill(&mut station);
    station[0] = (station[0] & 0xfe) | LOCAL_ADMINISTERED;
    station
}

struct Slab(Block);

impl Memory for Slab {
    fn address(&self) -> u64 {
        self.0.phys()
    }

    fn read(&self, at: usize) -> u32 {
        self.0.read(at)
    }

    fn write(&self, at: usize, value: u32) {
        self.0.write(at, value);
    }

    fn copy_out(&self, at: usize, out: &mut [u8]) {
        self.0.copy_out(at, out);
    }

    fn bytes_mut(&mut self, at: usize, length: usize) -> &mut [u8] {
        self.0.bytes_mut(at, length)
    }

    fn settle() {
        dma::barrier();
    }
}

struct Registers(Mmio);

impl Board for Registers {
    type Memory = Slab;

    fn read8(&self, at: usize) -> u8 {
        self.0.read(at)
    }

    fn read16(&self, at: usize) -> u16 {
        self.0.read(at)
    }

    fn read32(&self, at: usize) -> u32 {
        self.0.read(at)
    }

    fn write8(&self, at: usize, value: u8) {
        self.0.write(at, value);
    }

    fn write16(&self, at: usize, value: u16) {
        self.0.write(at, value);
    }

    fn write32(&self, at: usize, value: u32) {
        self.0.write(at, value);
    }

    fn contiguous(&self, bytes: usize) -> Result<Slab, Fault> {
        Block::new(bytes).map(Slab).map_err(|_| Fault::OutOfMemory)
    }

    fn pause(&self, microseconds: u32) {
        let _ = hxrt::time::sleep_ns(u64::from(microseconds) * NANOSECONDS_PER_MICROSECOND);
    }
}

fn device_error(fault: Fault) -> DeviceError {
    match fault {
        Fault::Unsupported => DeviceError::Unsupported,
        Fault::Unresponsive => DeviceError::Unresponsive,
        Fault::OutOfMemory => DeviceError::Kernel(hxrt::sys::abi::Error::NotEnoughMemory),
    }
}

#[derive(Clone, Copy)]
enum Kind {
    Virtio,
    Intel,
    Realtek,
    Atheros,
    IntelWireless,
    #[cfg(feature = "orangepi-zero2w")]
    Allwinner,
}

fn kind_of(function: &Function) -> Option<Kind> {
    match function.ids() {
        (virtio::VENDOR, device) if NETWORK.contains(&device) => Some(Kind::Virtio),
        (intel::VENDOR, device) if intel::Family::of(device).is_some() => Some(Kind::Intel),
        (realtek::VENDOR, device) if realtek::is_supported(device) => Some(Kind::Realtek),
        (atheros::VENDOR, device) if atheros::is_supported(device) => Some(Kind::Atheros),
        (intel_wireless::VENDOR, device) if intel_wireless::firmware_path(device).is_some() => {
            Some(Kind::IntelWireless)
        }
        #[cfg(feature = "orangepi-zero2w")]
        (hxsunxi::onboard::VENDOR, hxsunxi::onboard::ETHERNET) => Some(Kind::Allwinner),
        _ => None,
    }
}

#[cfg(feature = "orangepi-zero2w")]
fn onboard_identity(function: &Function) -> Identity {
    Identity {
        station: core::array::from_fn(|i| function.read(hxsunxi::onboard::STATION + i)),
        calibration: function.read(hxsunxi::onboard::CALIBRATION),
    }
}

fn stored_file(path: &str) -> Option<Vec<u8>> {
    let files = initrd::Client::connect(Endpoint(hxrt::lookup(INITRD)?)).ok()?;
    let path = Bytes::<{ initrd::PATH_BYTES }>::from_slice(path.as_bytes())?;
    let size = usize::try_from(files.size(path).ok()?).ok()?;
    let mut data = Vec::new();
    data.try_reserve_exact(size)
        .ok()
        .filter(|()| size <= FIRMWARE_BYTES_MAX)?;
    while data.len() < size {
        let chunk = files.read(path, data.len() as u64).ok()?;
        if chunk.as_slice().is_empty() {
            return None;
        }
        data.extend_from_slice(chunk.as_slice());
    }
    Some(data)
}

fn wireless_firmware(device: u16) -> Result<Vec<u8>, DeviceError> {
    let path = intel_wireless::firmware_path(device).ok_or(DeviceError::Unsupported)?;
    stored_file(path).ok_or_else(|| {
        println!("hxnet: the wireless card needs /{path}, which is not in this image");
        DeviceError::Unsupported
    })
}

fn registers(devices: &Client, function: &Function, bytes: usize) -> Result<Registers, DeviceError> {
    function.enable(devices)?;
    let bar = (0..pci::BAR_COUNT)
        .find(|&bar| function.bar(bar).is_ok())
        .ok_or(DeviceError::Unassigned)?;
    Mmio::bar(devices, function, bar, 0, bytes).map(Registers)
}

pub struct Wire {
    card: Box<dyn Card + Send>,
    interrupt: Option<Interrupt>,
    signal: Signal,
    pub received: u64,
    pub sent: u64,
}

impl Wire {
    fn open(devices: &Client, function: &Function, kind: Kind, signal: Notification) -> Result<Self, DeviceError> {
        let interrupt = match kind {
            Kind::Atheros => None,
            _ => Interrupt::of(devices, function, signal)?,
        };
        let has_table = function.capabilities().any(|(id, _)| id == MSIX_CAPABILITY);
        let how = match (&interrupt, has_table) {
            (None, _) => Signal::Polled,
            (Some(_), true) => Signal::MessageTable,
            (Some(_), false) => Signal::Message,
        };
        let (_, device) = function.ids();
        let fallback = fallback_station();
        let card: Box<dyn Card + Send> = match kind {
            Kind::Virtio => {
                let vector = if interrupt.is_some() { MSIX_VECTOR } else { NO_VECTOR };
                let card = VirtioNet::open(devices, function, vector, fallback)?;
                #[cfg(feature = "radio-model")]
                let card = WirelessCard::new(RadioModel::new(card), hxrt::random::fill);
                Box::new(card)
            }
            Kind::Intel => {
                let board = registers(devices, function, intel::REGISTER_BYTES)?;
                Box::new(Intel::open(board, device, how, fallback).map_err(device_error)?)
            }
            Kind::Realtek => {
                let board = registers(devices, function, realtek::register_bytes(device))?;
                Box::new(Realtek::open(board, device, how, fallback).map_err(device_error)?)
            }
            Kind::Atheros => {
                let board = registers(devices, function, atheros::REGISTER_BYTES)?;
                let antenna = Atheros::open(board, fallback).map_err(device_error)?;
                Box::new(WirelessCard::new(antenna, hxrt::random::fill))
            }
            Kind::IntelWireless => {
                let firmware = wireless_firmware(device)?;
                let board = registers(devices, function, intel_wireless::REGISTER_BYTES)?;
                let antenna = IntelWireless::open(board, how, firmware, fallback).map_err(device_error)?;
                if !antenna.is_radio_allowed() {
                    println!("hxnet: the radio is switched off by a key or a switch");
                }
                Box::new(WirelessCard::new(antenna, hxrt::random::fill))
            }
            #[cfg(feature = "orangepi-zero2w")]
            Kind::Allwinner => {
                let board = registers(devices, function, allwinner::REGISTER_BYTES)?;
                Box::new(Allwinner::open(board, onboard_identity(function)).map_err(device_error)?)
            }
        };
        Ok(Self {
            card,
            interrupt,
            signal: how,
            received: 0,
            sent: 0,
        })
    }

    pub fn is_polled(&self) -> bool {
        self.interrupt.is_none()
    }

    pub fn station(&self) -> Station {
        self.card.station()
    }

    pub fn carrier(&self) -> bool {
        self.card.carrier()
    }

    pub fn wireless(&self) -> Option<&dyn Wireless> {
        self.card.wireless_ref()
    }

    pub fn wireless_mut(&mut self) -> Option<&mut dyn Wireless> {
        self.card.wireless()
    }

    pub fn acknowledge(&mut self) {
        if let Some(interrupt) = &self.interrupt {
            interrupt.ack();
        }
        self.card.acknowledge();
    }

    pub fn take_frame(&mut self) -> Option<Vec<u8>> {
        let frame = self.card.take_frame()?;
        self.received += frame.len() as u64;
        Some(frame)
    }

    pub fn can_send(&mut self) -> bool {
        self.card.outgoing().is_some()
    }

    pub fn send<R>(
        &mut self,
        length: usize,
        fill: impl FnOnce(&mut [u8]) -> R,
        route: impl FnOnce(&[u8]) -> bool,
    ) -> R {
        let length = length.min(ETHERNET_MTU);
        let Some(buffer) = self.card.outgoing().and_then(|buffer| buffer.get_mut(..length)) else {
            let mut frame = vec![0u8; length];
            let result = fill(&mut frame);
            route(&frame);
            return result;
        };
        let result = fill(buffer);
        if route(buffer) {
            self.card.submit(length);
            self.sent += length as u64;
        }
        result
    }

    pub fn send_frame(&mut self, frame: &[u8]) {
        self.send(frame.len(), |out| out.copy_from_slice(&frame[..out.len()]), |_| true);
    }
}

fn announce(function: &Function, wire: &Wire) {
    let (a, m) = (function.address, wire.station());
    println!(
        "hxnet: {} at {:02x}:{:02x}.{}, mac {:02x}:{:02x}:{:02x}:{:02x}:{:02x}:{:02x}, {}",
        wire.card.name(),
        a.bus,
        a.device,
        a.function,
        m[0],
        m[1],
        m[2],
        m[3],
        m[4],
        m[5],
        match wire.signal {
            Signal::Polled => "polled",
            Signal::Message => "msi",
            Signal::MessageTable => "msi-x",
        }
    );
}

pub fn with_carrier(wires: &[Wire]) -> Option<usize> {
    if wires.len() < 2 {
        return (!wires.is_empty()).then_some(0);
    }
    for _ in 0..CARRIER_POLLS {
        if let Some(live) = wires.iter().position(Wire::carrier) {
            return Some(live);
        }
        if hxrt::time::sleep_ns(CARRIER_INTERVAL_NS).is_err() {
            break;
        }
    }
    let radio = wires.iter().position(|wire| wire.wireless().is_some());
    radio.or(Some(0))
}

pub fn find(devices: &Client, signal: Notification) -> Vec<Wire> {
    let functions = pci::find_all(devices, |f| kind_of(f).is_some()).unwrap_or_default();
    let mut wires = Vec::new();
    for function in &functions {
        let Some(kind) = kind_of(function) else { continue };
        match Wire::open(devices, function, kind, signal) {
            Ok(wire) => {
                announce(function, &wire);
                wires.push(wire);
            }
            Err(e) => {
                let a = function.address;
                println!("hxnet: {:02x}:{:02x}.{}: {e:?}", a.bus, a.device, a.function);
            }
        }
    }
    wires
}
