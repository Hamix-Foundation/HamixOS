use alloc::sync::Arc;
use alloc::vec::Vec;

use hxblk_disk::{Device, Port};
use hxfs_volume::partition::Range;
use hxfs_volume::{BLOCK, Disk as _};
use hxparts::{Kind, SECTORS_PER_BLOCK, Table};
use hxproto::blk;
use hxproto::transport::Bulk;
use hxrt::ipc::Endpoint;
use hxrt::sync::Mutex;
use hxswap_store::partition::{self, Area, CreateError};
use hxswap_store::store::{Disk, DiskError};

#[derive(Clone)]
pub struct Drive(Device);

fn failure(e: hxfs_volume::DiskError) -> DiskError {
    match e {
        hxfs_volume::DiskError::OutOfRange => DiskError::OutOfRange,
        _ => DiskError::Io,
    }
}

impl Disk for Drive {
    fn blocks(&self) -> u64 {
        self.0.blocks()
    }

    fn read(&mut self, first: u64, out: &mut [u8]) -> Result<(), DiskError> {
        self.0.read(first, out).map_err(failure)
    }

    fn write(&mut self, first: u64, data: &[u8]) -> Result<(), DiskError> {
        self.0.write(first, data).map_err(failure)
    }

    fn flush(&mut self) -> Result<(), DiskError> {
        self.0.flush().map_err(failure)
    }
}

impl Drive {
    fn part(&self, area: Area) -> Self {
        Self(self.0.part(Range {
            first: area.first,
            blocks: area.blocks,
        }))
    }
}

pub fn drives() -> Option<Vec<Drive>> {
    let client = blk::Client::connect(Endpoint(hxrt::lookup(blk::SERVICE)?)).ok()?;
    let window = Bulk::receive_shared(|index| client.window_page(index)).ok()?;
    let disks = client.disks().ok()?;
    let port = Arc::new(Mutex::new(Port { client, window }).ok()?);
    let writable = |disk| {
        let geometry = port.lock().client.geometry(disk).ok().filter(|g| !g.read_only)?;
        Some(Drive(Device::whole(port.clone(), disk, geometry)))
    };
    Some((0..disks).filter_map(writable).collect())
}

pub fn existing(drives: &[Drive]) -> Option<Drive> {
    drives.iter().find_map(|drive| {
        let area = partition::find(&mut drive.clone()).ok().flatten();
        area.or_else(|| labelled(drive)).map(|area| drive.part(area))
    })
}

fn labelled(drive: &Drive) -> Option<Area> {
    let mut disk = drive.0.clone();
    let parts = Table::read(&mut disk).ok()??.parts();
    let range = parts.into_iter().find(|part| part.kind == Kind::Swap)?.range;
    let area = Area {
        first: range.start / SECTORS_PER_BLOCK,
        blocks: range.sectors / SECTORS_PER_BLOCK,
    };
    let mut header = [0; BLOCK];
    disk.read(area.first, &mut header).ok()?;
    (range.start.is_multiple_of(SECTORS_PER_BLOCK) && header.starts_with(partition::MAGIC)).then_some(area)
}

pub fn room(drives: &[Drive]) -> u64 {
    let rooms = drives
        .iter()
        .filter_map(|drive| partition::room(&mut drive.clone()).ok());
    rooms.max().unwrap_or(0)
}

pub fn create(drives: &[Drive], blocks: u64) -> Result<Drive, CreateError> {
    let mut reason = CreateError::NotOurDisk;
    for drive in drives {
        match partition::create(&mut drive.clone(), blocks) {
            Ok(area) => return Ok(drive.part(area)),
            Err(CreateError::NotOurDisk) => {}
            Err(e) => reason = e,
        }
    }
    Err(reason)
}
