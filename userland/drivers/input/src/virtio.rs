use hxdriver::pci::Function;
use hxdriver::virtio::{DESC_WRITE, Queue, Transport};
use hxdriver::{DeviceError, Mmio};
use hxproto::device::Client;

pub use hxdriver::virtio::{NO_VECTOR, VENDOR};

pub const INPUT: u16 = 0x1052;

const INPUT_SELECT: usize = 0;
const INPUT_SUBSELECT: usize = 1;
const INPUT_SIZE: usize = 2;
const INPUT_CONFIG_BYTES: usize = 136;
const INPUT_DATA: usize = 8;
const EV_BITS: u8 = 0x11;
const ABS_INFO: u8 = 0x12;
const EV_REL: u8 = 0x02;
const EV_ABS: u8 = 0x03;
const ABS_X: u8 = 0;
const ABS_Y: u8 = 1;

const EVENT_QUEUE: u16 = 0;
const EVENT_BYTES: usize = 8;

#[derive(Clone, Copy, Debug, Default)]
pub struct Event {
    pub kind: u16,
    pub code: u16,
    pub value: u32,
}

#[derive(Clone, Copy, Debug)]
pub struct Axis {
    pub min: i32,
    pub max: i32,
}

#[derive(Clone, Copy, Debug)]
pub enum Kind {
    Keyboard,
    Mouse,
    Tablet { x: Axis, y: Axis },
}

pub struct Device {
    transport: Transport,
    queue: Queue,
}

fn has_events(device: &Mmio, kind: u8) -> bool {
    device.write(INPUT_SELECT, EV_BITS);
    device.write(INPUT_SUBSELECT, kind);
    device.read::<u8>(INPUT_SIZE) != 0
}

fn axis(device: &Mmio, code: u8) -> Result<Axis, DeviceError> {
    device.write(INPUT_SELECT, ABS_INFO);
    device.write(INPUT_SUBSELECT, code);
    let min = device.read::<u32>(INPUT_DATA) as i32;
    let max = device.read::<u32>(INPUT_DATA + 4) as i32;
    match device.read::<u8>(INPUT_SIZE) != 0 && min < max {
        true => Ok(Axis { min, max }),
        false => Err(DeviceError::Malformed),
    }
}

fn classify(device: &Mmio) -> Result<Kind, DeviceError> {
    if has_events(device, EV_ABS) {
        return Ok(Kind::Tablet {
            x: axis(device, ABS_X)?,
            y: axis(device, ABS_Y)?,
        });
    }
    match has_events(device, EV_REL) {
        true => Ok(Kind::Mouse),
        false => Ok(Kind::Keyboard),
    }
}

impl Device {
    pub fn open(devices: &Client, function: &Function, vector: u16) -> Result<(Self, Kind), DeviceError> {
        let transport = Transport::open(devices, function, INPUT_CONFIG_BYTES)?;
        let kind = classify(&transport.device)?;
        let mut queue = transport.queue(EVENT_QUEUE, vector)?;
        for id in 0..queue.entries() {
            let address = queue.data_phys(usize::from(id) * EVENT_BYTES);
            queue.describe(id, address, EVENT_BYTES as u32, DESC_WRITE, 0);
            queue.offer(id);
        }
        queue.publish();
        transport.enable(&queue);
        transport.start();
        transport.kick(&queue);
        Ok((Self { transport, queue }, kind))
    }

    pub fn vector(&self) -> u16 {
        self.transport.vector(&self.queue)
    }

    pub fn drain(&mut self, mut deliver: impl FnMut(Event)) {
        let mut returned = false;
        while let Some((id, _)) = self.queue.used() {
            let at = hxdriver::virtio::DATA_AT + usize::from(id) * EVENT_BYTES;
            let data = self.queue.data();
            deliver(Event {
                kind: data.read(at),
                code: data.read(at + 2),
                value: data.read(at + 4),
            });
            self.queue.offer(id);
            returned = true;
        }
        if returned {
            self.queue.publish();
            self.transport.kick(&self.queue);
        }
    }
}
