#![no_std]

extern crate alloc;

use alloc::sync::Arc;

use hxfs_volume::partition::Range;
use hxfs_volume::{BLOCK, Disk, DiskError};
use hxproto::blk::{Client, Error, Geometry};
use hxproto::transport::{BULK_BYTES, BULK_PAGES, Bulk};
use hxrt::sync::Mutex;

pub struct Port {
    pub client: Client,
    pub window: Bulk,
}

#[derive(Clone)]
pub struct Device {
    port: Arc<Mutex<Port>>,
    disk: u32,
    range: Range,
}

fn failure(e: Error) -> DiskError {
    match e {
        Error::Invalid => DiskError::OutOfRange,
        _ => DiskError::Io,
    }
}

impl Device {
    pub fn whole(port: Arc<Mutex<Port>>, disk: u32, geometry: Geometry) -> Self {
        Self {
            port,
            disk,
            range: Range {
                first: 0,
                blocks: geometry.blocks,
            },
        }
    }

    pub fn part(&self, range: Range) -> Self {
        Self { range, ..self.clone() }
    }

    fn place(&self, first: u64, bytes: usize) -> Result<u64, DiskError> {
        first
            .checked_add((bytes / BLOCK) as u64)
            .filter(|&end| end <= self.range.blocks)
            .map(|_| self.range.first + first)
            .ok_or(DiskError::OutOfRange)
    }
}

impl Disk for Device {
    fn blocks(&self) -> u64 {
        self.range.blocks
    }

    fn read(&mut self, first: u64, out: &mut [u8]) -> Result<(), DiskError> {
        let start = self.place(first, out.len())?;
        let port = self.port.lock();
        for (i, part) in out.chunks_mut(BULK_BYTES).enumerate() {
            let at = start + (i * BULK_PAGES) as u64;
            port.client
                .read(self.disk, at, part.len().div_ceil(BLOCK) as u32)
                .map_err(failure)?;
            part.copy_from_slice(&port.window.bytes()[..part.len()]);
        }
        Ok(())
    }

    fn write(&mut self, first: u64, data: &[u8]) -> Result<(), DiskError> {
        let start = self.place(first, data.len())?;
        let mut port = self.port.lock();
        for (i, part) in data.chunks(BULK_BYTES).enumerate() {
            let at = start + (i * BULK_PAGES) as u64;
            port.window.bytes_mut()[..part.len()].copy_from_slice(part);
            port.client
                .write(self.disk, at, (part.len() / BLOCK) as u32)
                .map_err(failure)?;
        }
        Ok(())
    }

    fn flush(&mut self) -> Result<(), DiskError> {
        self.port.lock().client.flush(self.disk).map_err(failure)
    }
}
