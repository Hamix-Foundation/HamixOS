use alloc::vec::Vec;

use hxdriver::dma::Page;
use hxdriver::pci::Function;
use hxdriver::virtio::{DESC_WRITE, Queue, Transport};
use hxdriver::{DeviceError, Mmio};
use hxnic::{Card, ETHERNET_MTU, Station};
use hxproto::device::Client;

pub use hxdriver::virtio::NO_VECTOR;

pub const NETWORK: [u16; 2] = [0x1041, 0x1000];

const FEATURE_MAC: u32 = 1 << 5;
const FEATURE_STATUS: u32 = 1 << 16;
const CONFIG_BYTES: usize = 8;
const CONFIG_MAC: usize = 0;
const CONFIG_STATUS: usize = 6;
const STATUS_LINK_UP: u16 = 1;
const RECEIVE_QUEUE: u16 = 0;
const TRANSMIT_QUEUE: u16 = 1;
const HEADER_BYTES: usize = 12;
const BUFFER_BYTES: usize = 2048;
const BUFFERS_PER_PAGE: usize = 2;

struct Buffers {
    pages: Vec<Page>,
}

impl Buffers {
    fn new(count: u16) -> Result<Self, DeviceError> {
        let pages = usize::from(count).div_ceil(BUFFERS_PER_PAGE);
        let mut buffers = Self { pages: Vec::new() };
        for _ in 0..pages {
            buffers.pages.push(Page::new()?);
        }
        Ok(buffers)
    }

    fn locate(id: u16) -> (usize, usize) {
        let id = usize::from(id);
        (id / BUFFERS_PER_PAGE, (id % BUFFERS_PER_PAGE) * BUFFER_BYTES)
    }

    fn phys(&self, id: u16) -> u64 {
        let (page, offset) = Self::locate(id);
        self.pages.get(page).map_or(0, |p| p.phys() + offset as u64)
    }

    fn bytes(&self, id: u16, length: usize) -> &[u8] {
        let (page, offset) = Self::locate(id);
        self.pages
            .get(page)
            .map_or(&[], |p| p.bytes(offset, length.min(BUFFER_BYTES)))
    }

    fn bytes_mut(&mut self, id: u16, length: usize) -> &mut [u8] {
        let (page, offset) = Self::locate(id);
        match self.pages.get_mut(page) {
            Some(p) => p.bytes_mut(offset, length.min(BUFFER_BYTES)),
            None => &mut [],
        }
    }
}

pub struct VirtioNet {
    transport: Transport,
    receive: Queue,
    transmit: Queue,
    incoming: Buffers,
    outgoing: Buffers,
    free: Vec<u16>,
    mac: Station,
}

fn read_mac(device: &Mmio) -> Station {
    let mut mac = Station::default();
    for (i, byte) in mac.iter_mut().enumerate() {
        *byte = device.read(CONFIG_MAC + i);
    }
    mac
}

impl VirtioNet {
    pub fn open(devices: &Client, function: &Function, vector: u16, fallback: Station) -> Result<Self, DeviceError> {
        let transport = Transport::open_with(devices, function, CONFIG_BYTES, FEATURE_MAC | FEATURE_STATUS)?;
        let mac = match transport.features & FEATURE_MAC {
            0 => fallback,
            _ => read_mac(&transport.device),
        };
        let mut receive = transport.queue(RECEIVE_QUEUE, vector)?;
        let transmit = transport.queue(TRANSMIT_QUEUE, vector)?;
        let incoming = Buffers::new(receive.entries())?;
        let outgoing = Buffers::new(transmit.entries())?;
        for id in 0..receive.entries() {
            receive.describe(id, incoming.phys(id), BUFFER_BYTES as u32, DESC_WRITE, 0);
            receive.offer(id);
        }
        receive.publish();
        let free = (0..transmit.entries()).rev().collect();
        transport.enable(&receive);
        transport.enable(&transmit);
        transport.start();
        transport.kick(&receive);
        let net = Self {
            transport,
            receive,
            transmit,
            incoming,
            outgoing,
            free,
            mac,
        };
        match net.vectors_match(vector) {
            true => Ok(net),
            false => Err(DeviceError::Malformed),
        }
    }

    fn vectors_match(&self, vector: u16) -> bool {
        self.transport.vector(&self.receive) == vector && self.transport.vector(&self.transmit) == vector
    }

    fn reclaim(&mut self) {
        while let Some((id, _)) = self.transmit.used() {
            self.free.push(id);
        }
    }
}

impl Card for VirtioNet {
    fn name(&self) -> &'static str {
        "virtio-net"
    }

    fn station(&self) -> Station {
        self.mac
    }

    fn carrier(&self) -> bool {
        match self.transport.features & FEATURE_STATUS {
            0 => true,
            _ => self.transport.device.read::<u16>(CONFIG_STATUS) & STATUS_LINK_UP != 0,
        }
    }

    fn acknowledge(&mut self) {}

    fn take_frame(&mut self) -> Option<Vec<u8>> {
        let (id, length) = self.receive.used()?;
        let length = (length as usize).min(BUFFER_BYTES);
        let frame = self
            .incoming
            .bytes(id, length)
            .get(HEADER_BYTES..)
            .map(<[u8]>::to_vec)
            .unwrap_or_default();
        self.receive.offer(id);
        self.receive.publish();
        self.transport.kick(&self.receive);
        Some(frame)
    }

    fn outgoing(&mut self) -> Option<&mut [u8]> {
        self.reclaim();
        let &id = self.free.last()?;
        self.outgoing
            .bytes_mut(id, HEADER_BYTES + ETHERNET_MTU)
            .get_mut(HEADER_BYTES..)
    }

    fn submit(&mut self, length: usize) {
        let Some(id) = self.free.pop() else {
            return;
        };
        self.outgoing.bytes_mut(id, HEADER_BYTES).fill(0);
        let phys = self.outgoing.phys(id);
        let length = HEADER_BYTES + length.min(ETHERNET_MTU);
        self.transmit.describe(id, phys, length as u32, 0, 0);
        self.transmit.offer(id);
        self.transmit.publish();
        self.transport.kick(&self.transmit);
    }
}
