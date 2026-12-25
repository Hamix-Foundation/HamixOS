use core::sync::atomic::{Ordering, fence};

use hxproto::device::Client;

use crate::dma::Page;
use crate::pci::Function;
use crate::{DeviceError, Mmio};

pub const VENDOR: u16 = 0x1af4;
pub const NO_VECTOR: u16 = 0xffff;

const VENDOR_CAPABILITY: u8 = 0x09;
const CAP_TYPE: usize = 3;
const CAP_BAR: usize = 4;
const CAP_OFFSET: usize = 8;
const CAP_LENGTH: usize = 12;
const CAP_NOTIFY_MULTIPLIER: usize = 16;
const COMMON: u8 = 1;
const NOTIFY: u8 = 2;
const DEVICE_CONFIG: u8 = 4;

const DEVICE_FEATURE_SELECT: usize = 0;
const DEVICE_FEATURE: usize = 4;
const DRIVER_FEATURE_SELECT: usize = 8;
const DRIVER_FEATURE: usize = 12;
const CONFIG_VECTOR: usize = 16;
const DEVICE_STATUS: usize = 20;
const QUEUE_SELECT: usize = 22;
const QUEUE_SIZE: usize = 24;
const QUEUE_VECTOR: usize = 26;
const QUEUE_ENABLE: usize = 28;
const QUEUE_NOTIFY_OFF: usize = 30;
const QUEUE_DESC: usize = 32;
const QUEUE_DRIVER: usize = 40;
const QUEUE_DEVICE: usize = 48;
const COMMON_BYTES: usize = 56;

const ACKNOWLEDGE: u8 = 1;
const DRIVER: u8 = 2;
const DRIVER_OK: u8 = 4;
const FEATURES_OK: u8 = 8;
const VERSION_1_WORD: u32 = 1;
const VERSION_1_BIT: u32 = 1;
const ACCESS_PLATFORM_BIT: u32 = 1 << 1;
const RESET_POLLS: usize = 1 << 20;

pub const MAX_ENTRIES: u16 = 64;
const DESC_BYTES: usize = 16;
const AVAIL_AT: usize = 1024;
const USED_AT: usize = 2048;
pub const DATA_AT: usize = 3072;
pub const DATA_BYTES: usize = 1024;
const RING_HEADER: usize = 4;
const USED_ENTRY_BYTES: usize = 8;

pub const DESC_NEXT: u16 = 1;
pub const DESC_WRITE: u16 = 2;

struct Region {
    bar: u8,
    offset: u32,
    length: u32,
    at: usize,
}

fn region(function: &Function, kind: u8) -> Option<Region> {
    function
        .capabilities()
        .filter(|&(id, _)| id == VENDOR_CAPABILITY)
        .map(|(_, at)| Region {
            bar: function.read(at + CAP_BAR),
            offset: function.read(at + CAP_OFFSET),
            length: function.read(at + CAP_LENGTH),
            at,
        })
        .find(|r| function.read::<u8>(r.at + CAP_TYPE) == kind)
}

fn map(devices: &Client, function: &Function, region: &Region, minimum: usize) -> Result<Mmio, DeviceError> {
    let length = usize::try_from(region.length).map_err(|_| DeviceError::Malformed)?;
    if length < minimum {
        return Err(DeviceError::Malformed);
    }
    Mmio::bar(devices, function, region.bar, u64::from(region.offset), length)
}

pub struct Transport {
    common: Mmio,
    notify: Mmio,
    multiplier: u32,
    pub device: Mmio,
    pub features: u32,
}

impl Transport {
    pub fn open(devices: &Client, function: &Function, config_bytes: usize) -> Result<Self, DeviceError> {
        Self::open_with(devices, function, config_bytes, 0)
    }

    pub fn open_with(
        devices: &Client,
        function: &Function,
        config_bytes: usize,
        wanted: u32,
    ) -> Result<Self, DeviceError> {
        let common_region = region(function, COMMON).ok_or(DeviceError::NotFound)?;
        let notify_region = region(function, NOTIFY).ok_or(DeviceError::NotFound)?;
        let device_region = region(function, DEVICE_CONFIG).ok_or(DeviceError::NotFound)?;
        let multiplier: u32 = function.read(notify_region.at + CAP_NOTIFY_MULTIPLIER);
        function.enable(devices)?;
        let mut transport = Self {
            common: map(devices, function, &common_region, COMMON_BYTES)?,
            notify: map(devices, function, &notify_region, 2)?,
            multiplier,
            device: map(devices, function, &device_region, config_bytes)?,
            features: 0,
        };
        transport.features = transport.negotiate(wanted)?;
        Ok(transport)
    }

    fn negotiate(&self, wanted: u32) -> Result<u32, DeviceError> {
        let common = &self.common;
        common.write(DEVICE_STATUS, 0u8);
        (0..RESET_POLLS)
            .find(|_| common.read::<u8>(DEVICE_STATUS) == 0)
            .ok_or(DeviceError::Malformed)?;
        common.write(DEVICE_STATUS, ACKNOWLEDGE);
        common.write(DEVICE_STATUS, ACKNOWLEDGE | DRIVER);
        common.write(DEVICE_FEATURE_SELECT, VERSION_1_WORD);
        let offered = common.read::<u32>(DEVICE_FEATURE);
        if offered & VERSION_1_BIT == 0 {
            return Err(DeviceError::Malformed);
        }
        common.write(DEVICE_FEATURE_SELECT, 0u32);
        let accepted = common.read::<u32>(DEVICE_FEATURE) & wanted;
        common.write(DRIVER_FEATURE_SELECT, 0u32);
        common.write(DRIVER_FEATURE, accepted);
        common.write(DRIVER_FEATURE_SELECT, VERSION_1_WORD);
        common.write(DRIVER_FEATURE, offered & (VERSION_1_BIT | ACCESS_PLATFORM_BIT));
        common.write(DEVICE_STATUS, ACKNOWLEDGE | DRIVER | FEATURES_OK);
        if common.read::<u8>(DEVICE_STATUS) & FEATURES_OK == 0 {
            return Err(DeviceError::Malformed);
        }
        common.write(CONFIG_VECTOR, NO_VECTOR);
        Ok(accepted)
    }

    pub fn queue(&self, index: u16, vector: u16) -> Result<Queue, DeviceError> {
        let common = &self.common;
        common.write(QUEUE_SELECT, index);
        let entries = common.read::<u16>(QUEUE_SIZE).min(MAX_ENTRIES);
        if entries == 0 {
            return Err(DeviceError::Malformed);
        }
        common.write(QUEUE_SIZE, entries);
        let notify_at = usize::from(common.read::<u16>(QUEUE_NOTIFY_OFF))
            .checked_mul(self.multiplier as usize)
            .filter(|&at| at + 2 <= self.notify.len())
            .ok_or(DeviceError::Malformed)?;
        let page = Page::new()?;
        let phys = page.phys();
        common.write(QUEUE_DESC, phys);
        common.write(QUEUE_DRIVER, phys + AVAIL_AT as u64);
        common.write(QUEUE_DEVICE, phys + USED_AT as u64);
        common.write(QUEUE_VECTOR, vector);
        Ok(Queue {
            index,
            page,
            entries,
            notify_at,
            next_avail: 0,
            last_used: 0,
        })
    }

    pub fn enable(&self, queue: &Queue) {
        self.common.write(QUEUE_SELECT, queue.index);
        self.common.write(QUEUE_ENABLE, 1u16);
    }

    pub fn vector(&self, queue: &Queue) -> u16 {
        self.common.write(QUEUE_SELECT, queue.index);
        self.common.read(QUEUE_VECTOR)
    }

    pub fn start(&self) {
        self.common
            .write(DEVICE_STATUS, ACKNOWLEDGE | DRIVER | FEATURES_OK | DRIVER_OK);
    }

    pub fn kick(&self, queue: &Queue) {
        self.notify.write(queue.notify_at, queue.index);
    }
}

pub struct Queue {
    index: u16,
    page: Page,
    entries: u16,
    notify_at: usize,
    next_avail: u16,
    last_used: u16,
}

impl Queue {
    pub fn entries(&self) -> u16 {
        self.entries
    }

    pub fn data(&self) -> &Page {
        &self.page
    }

    pub fn data_phys(&self, offset: usize) -> u64 {
        self.page.phys() + (DATA_AT + offset.min(DATA_BYTES)) as u64
    }

    pub fn describe(&self, id: u16, address: u64, length: u32, flags: u16, next: u16) {
        if id >= self.entries {
            return;
        }
        let at = usize::from(id) * DESC_BYTES;
        self.page.write(at, address);
        self.page.write(at + 8, length);
        self.page.write(at + 12, flags);
        self.page.write(at + 14, next);
    }

    pub fn offer(&mut self, head: u16) {
        let slot = usize::from(self.next_avail % self.entries);
        self.page.write(AVAIL_AT + RING_HEADER + slot * 2, head);
        self.next_avail = self.next_avail.wrapping_add(1);
    }

    pub fn publish(&self) {
        fence(Ordering::SeqCst);
        self.page.write(AVAIL_AT + 2, self.next_avail);
        fence(Ordering::SeqCst);
    }

    pub fn used(&mut self) -> Option<(u16, u32)> {
        fence(Ordering::SeqCst);
        let produced: u16 = self.page.read(USED_AT + 2);
        while self.last_used != produced {
            let slot = usize::from(self.last_used % self.entries);
            let at = USED_AT + RING_HEADER + slot * USED_ENTRY_BYTES;
            let id: u32 = self.page.read(at);
            let length: u32 = self.page.read(at + 4);
            self.last_used = self.last_used.wrapping_add(1);
            if let Some(id) = u16::try_from(id).ok().filter(|&id| id < self.entries) {
                return Some((id, length));
            }
        }
        None
    }
}
