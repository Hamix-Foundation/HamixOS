use hxdriver::DeviceError;
use hxdriver::pci::Function;
use hxdriver::virtio::{DATA_AT, DESC_NEXT, DESC_WRITE, NO_VECTOR, Queue, Transport};
use hxproto::blk::{BLOCK_BYTES, Geometry};
use hxproto::device;

use crate::disk::{Completion, Disk, Operation, Span};

pub const TRANSITIONAL: u16 = 0x1001;
pub const MODERN: u16 = 0x1042;

const FEATURE_SEGMENTS: u32 = 1 << 2;
const FEATURE_READ_ONLY: u32 = 1 << 5;
const FEATURE_FLUSH: u32 = 1 << 9;
const CONFIG_CAPACITY: usize = 0;
const CONFIG_SEGMENTS: usize = 12;
const CONFIG_BYTES: usize = 16;

const SECTORS_PER_BLOCK: u64 = BLOCK_BYTES as u64 / 512;
const REQUEST_QUEUE: u16 = 0;
const MSIX_VECTOR: u16 = 0;
const HEADER_BYTES: u32 = 16;
const STATUS_AT: usize = 16;
const STATUS_BYTES: u32 = 1;
const STATUS_OK: u8 = 0;
const STATUS_PENDING: u8 = 0xff;
const FIXED_DESCRIPTORS: usize = 2;

const fn code(operation: Operation) -> u32 {
    match operation {
        Operation::Read => 0,
        Operation::Write => 1,
        Operation::Flush => 4,
    }
}

pub struct VirtioBlk {
    transport: Transport,
    queue: Queue,
    completion: Completion,
    segments: usize,
    stuck: bool,
    geometry: Geometry,
}

impl VirtioBlk {
    pub fn open(devices: &device::Client, function: &Function) -> Result<Self, DeviceError> {
        let completion = Completion::new(devices, function)?;
        let vector = if completion.has_interrupt() {
            MSIX_VECTOR
        } else {
            NO_VECTOR
        };
        let wanted = FEATURE_SEGMENTS | FEATURE_READ_ONLY | FEATURE_FLUSH;
        let transport = Transport::open_with(devices, function, CONFIG_BYTES, wanted)?;
        let queue = transport.queue(REQUEST_QUEUE, vector)?;
        if transport.vector(&queue) != vector {
            return Err(DeviceError::Malformed);
        }
        let offered = match transport.features & FEATURE_SEGMENTS {
            0 => 1,
            _ => transport.device.read::<u32>(CONFIG_SEGMENTS) as usize,
        };
        let room = usize::from(queue.entries()).saturating_sub(FIXED_DESCRIPTORS);
        let segments = offered.min(room);
        if segments == 0 {
            return Err(DeviceError::Malformed);
        }
        let geometry = Geometry {
            blocks: transport.device.read::<u64>(CONFIG_CAPACITY) / SECTORS_PER_BLOCK,
            read_only: transport.features & FEATURE_READ_ONLY != 0,
        };
        transport.enable(&queue);
        transport.start();
        Ok(Self {
            transport,
            queue,
            completion,
            segments,
            stuck: false,
            geometry,
        })
    }

    fn request(&mut self, operation: Operation, first: u64, pages: &[u64]) -> bool {
        if self.stuck {
            return false;
        }
        let queue = &mut self.queue;
        let page = queue.data();
        page.write(DATA_AT, code(operation));
        page.write(DATA_AT + 4, 0u32);
        page.write(DATA_AT + 8, first * SECTORS_PER_BLOCK);
        page.write(DATA_AT + STATUS_AT, STATUS_PENDING);
        let direction = if operation == Operation::Read { DESC_WRITE } else { 0 };
        let status = pages.len() as u16 + 1;
        queue.describe(0, queue.data_phys(0), HEADER_BYTES, DESC_NEXT, 1);
        for (id, &address) in (1u16..).zip(pages) {
            queue.describe(id, address, BLOCK_BYTES as u32, DESC_NEXT | direction, id + 1);
        }
        queue.describe(status, queue.data_phys(STATUS_AT), STATUS_BYTES, DESC_WRITE, 0);
        queue.offer(0);
        queue.publish();
        self.transport.kick(&self.queue);
        self.finish() && self.queue.data().read::<u8>(DATA_AT + STATUS_AT) == STATUS_OK
    }

    fn finish(&mut self) -> bool {
        let Self { completion, queue, .. } = self;
        let finished = completion.wait_for(|| queue.used().is_some());
        self.stuck |= !finished;
        finished
    }
}

impl Disk for VirtioBlk {
    fn kind(&self) -> &'static str {
        "virtio-blk"
    }

    fn geometry(&self) -> Geometry {
        self.geometry
    }

    fn has_interrupt(&self) -> bool {
        self.completion.has_interrupt()
    }

    fn transfer(&mut self, operation: Operation, first: u64, span: Span) -> bool {
        let mut at = first;
        for part in span.pages.chunks(self.segments) {
            if !self.request(operation, at, part) {
                return false;
            }
            at += part.len() as u64;
        }
        true
    }

    fn flush(&mut self) -> bool {
        self.transport.features & FEATURE_FLUSH == 0 || self.request(Operation::Flush, 0, &[])
    }
}
