use alloc::vec::Vec;

use hxdriver::DeviceError;
use hxdriver::dma::Page;
use hxdriver::pci::Function;
use hxdriver::virtio::{DESC_NEXT, DESC_WRITE, NO_VECTOR, Queue, Transport};
use hxproto::device::Client;
use hxrt::space::PAGE_SIZE;
use hxrt::{sys, time};

pub const DEVICE: u16 = 0x1050;

const CONFIG_BYTES: usize = 16;
const CONTROL_QUEUE: u16 = 0;
const COMMAND_TIMEOUT_NS: u64 = 1_000_000_000;

const GET_DISPLAY_INFO: u32 = 0x0100;
const RESOURCE_CREATE_2D: u32 = 0x0101;
const RESOURCE_UNREF: u32 = 0x0102;
const SET_SCANOUT: u32 = 0x0103;
const RESOURCE_FLUSH: u32 = 0x0104;
const TRANSFER_TO_HOST_2D: u32 = 0x0105;
const RESOURCE_ATTACH_BACKING: u32 = 0x0106;
const RESPONSE_OK_NODATA: u32 = 0x1100;
const RESPONSE_OK_DISPLAY_INFO: u32 = 0x1101;

const FORMAT_B8G8R8X8: u32 = 2;
const HEADER_BYTES: usize = 24;
const RESPONSE_AT: usize = PAGE_SIZE / 2;
const DISPLAY_INFO_BYTES: usize = HEADER_BYTES + 16 * 24;
const ENTRY_BYTES: usize = 16;
const ENTRIES_PER_PAGE: usize = PAGE_SIZE / ENTRY_BYTES;
const SCANOUT: u32 = 0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GpuError {
    Device(DeviceError),
    Timeout,
    Refused(u32),
    NoDisplay,
    TooLarge,
}

impl From<DeviceError> for GpuError {
    fn from(e: DeviceError) -> Self {
        Self::Device(e)
    }
}

impl From<hxrt::sys::abi::Error> for GpuError {
    fn from(e: hxrt::sys::abi::Error) -> Self {
        Self::Device(DeviceError::Kernel(e))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rect {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

pub struct VirtioGpu {
    transport: Transport,
    control: Queue,
    command: Page,
    entries: Vec<Page>,
    pub width: u32,
    pub height: u32,
    next_resource: u32,
}

impl VirtioGpu {
    pub fn open(devices: &Client, function: &Function) -> Result<Self, GpuError> {
        let transport = Transport::open(devices, function, CONFIG_BYTES)?;
        let control = transport.queue(CONTROL_QUEUE, NO_VECTOR)?;
        transport.enable(&control);
        transport.start();
        let mut gpu = Self {
            transport,
            control,
            command: Page::new()?,
            entries: Vec::new(),
            width: 0,
            height: 0,
            next_resource: 1,
        };
        let (width, height) = gpu.display()?;
        gpu.width = width;
        gpu.height = height;
        Ok(gpu)
    }

    fn header(&self, kind: u32) {
        self.command.zero(0, RESPONSE_AT);
        self.command.write(0, kind);
    }

    fn rect(&self, at: usize, rect: Rect) {
        self.command.write(at, rect.x);
        self.command.write(at + 4, rect.y);
        self.command.write(at + 8, rect.width);
        self.command.write(at + 12, rect.height);
    }

    fn submit(&mut self, length: usize, extra: &[(u64, u32)], response: usize, expected: u32) -> Result<(), GpuError> {
        let mut id = 0u16;
        let base = self.command.phys();
        self.control.describe(id, base, length as u32, DESC_NEXT, 1);
        for &(address, bytes) in extra {
            id += 1;
            self.control.describe(id, address, bytes, DESC_NEXT, id + 1);
        }
        id += 1;
        self.command.zero(RESPONSE_AT, response);
        self.control
            .describe(id, base + RESPONSE_AT as u64, response as u32, DESC_WRITE, 0);
        self.control.offer(0);
        self.control.publish();
        self.transport.kick(&self.control);
        let deadline = time::ticks().saturating_add(time::ns_to_ticks(COMMAND_TIMEOUT_NS));
        loop {
            if self.control.used().is_some() {
                break;
            }
            if time::ticks() >= deadline {
                return Err(GpuError::Timeout);
            }
            sys::yield_now();
        }
        match self.command.read::<u32>(RESPONSE_AT) {
            kind if kind == expected => Ok(()),
            kind => Err(GpuError::Refused(kind)),
        }
    }

    fn simple(&mut self, length: usize) -> Result<(), GpuError> {
        self.submit(length, &[], HEADER_BYTES, RESPONSE_OK_NODATA)
    }

    fn display(&mut self) -> Result<(u32, u32), GpuError> {
        self.header(GET_DISPLAY_INFO);
        self.submit(HEADER_BYTES, &[], DISPLAY_INFO_BYTES, RESPONSE_OK_DISPLAY_INFO)?;
        let mode = RESPONSE_AT + HEADER_BYTES;
        let (width, height) = (self.command.read::<u32>(mode + 8), self.command.read::<u32>(mode + 12));
        let enabled = self.command.read::<u32>(mode + 16) != 0;
        match enabled && width > 0 && height > 0 {
            true => Ok((width, height)),
            false => Err(GpuError::NoDisplay),
        }
    }

    pub fn create(&mut self, pages: &[u64], (width, height): (u32, u32)) -> Result<u32, GpuError> {
        let needed = pages.len().div_ceil(ENTRIES_PER_PAGE);
        if needed + 2 > usize::from(self.control.entries()) {
            return Err(GpuError::TooLarge);
        }
        while self.entries.len() < needed {
            self.entries.push(Page::new()?);
        }
        let resource = self.next_resource;
        self.next_resource = self.next_resource.wrapping_add(1).max(1);
        self.header(RESOURCE_CREATE_2D);
        self.command.write(HEADER_BYTES, resource);
        self.command.write(HEADER_BYTES + 4, FORMAT_B8G8R8X8);
        self.command.write(HEADER_BYTES + 8, width);
        self.command.write(HEADER_BYTES + 12, height);
        self.simple(HEADER_BYTES + 16)?;
        for (i, &phys) in pages.iter().enumerate() {
            let page = &self.entries[i / ENTRIES_PER_PAGE];
            let at = (i % ENTRIES_PER_PAGE) * ENTRY_BYTES;
            page.write(at, phys);
            page.write(at + 8, PAGE_SIZE as u32);
            page.write(at + 12, 0u32);
        }
        let extra: Vec<(u64, u32)> = (0..needed)
            .map(|p| {
                let count = (pages.len() - p * ENTRIES_PER_PAGE).min(ENTRIES_PER_PAGE);
                (self.entries[p].phys(), (count * ENTRY_BYTES) as u32)
            })
            .collect();
        self.header(RESOURCE_ATTACH_BACKING);
        self.command.write(HEADER_BYTES, resource);
        self.command.write(HEADER_BYTES + 4, pages.len() as u32);
        let attached = self.submit(HEADER_BYTES + 8, &extra, HEADER_BYTES, RESPONSE_OK_NODATA);
        if let Err(e) = attached {
            let _ = self.destroy(resource);
            return Err(e);
        }
        Ok(resource)
    }

    pub fn destroy(&mut self, resource: u32) -> Result<(), GpuError> {
        self.header(RESOURCE_UNREF);
        self.command.write(HEADER_BYTES, resource);
        self.simple(HEADER_BYTES + 8)
    }

    pub fn blank(&mut self) -> Result<(), GpuError> {
        self.scan_out(0, (0, 0))
    }

    pub fn scan_out(&mut self, resource: u32, (width, height): (u32, u32)) -> Result<(), GpuError> {
        self.header(SET_SCANOUT);
        let full = Rect {
            x: 0,
            y: 0,
            width,
            height,
        };
        self.rect(HEADER_BYTES, full);
        self.command.write(HEADER_BYTES + 16, SCANOUT);
        self.command.write(HEADER_BYTES + 20, resource);
        self.simple(HEADER_BYTES + 24)
    }

    pub fn show(&mut self, resource: u32, stride: u32, rect: Rect) -> Result<(), GpuError> {
        self.header(TRANSFER_TO_HOST_2D);
        self.rect(HEADER_BYTES, rect);
        let offset = (u64::from(rect.y) * u64::from(stride) + u64::from(rect.x)) * 4;
        self.command.write(HEADER_BYTES + 16, offset);
        self.command.write(HEADER_BYTES + 24, resource);
        self.simple(HEADER_BYTES + 32)?;
        self.header(RESOURCE_FLUSH);
        self.rect(HEADER_BYTES, rect);
        self.command.write(HEADER_BYTES + 16, resource);
        self.simple(HEADER_BYTES + 24)
    }
}
