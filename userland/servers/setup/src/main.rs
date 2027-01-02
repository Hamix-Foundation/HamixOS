#![no_std]
#![no_main]

extern crate alloc;

use alloc::sync::Arc;
use alloc::vec;

use hxblk_disk::{Device, Port};
use hxfs_volume::{BLOCK, Disk, DiskError};
use hxproto::blk::{self, Geometry};
use hxproto::setup::{self, Error, Server, Service, Target};
use hxproto::transport::{BULK_BYTES, Bulk, Listener};
use hxproto::{Caller, Cap, fs, role, swap};
use hxrt::ipc::Endpoint;
use hxrt::println;
use hxrt::sync::Mutex;

hxrt::main!(main);

const DESCRIPTOR_BLOCK: u64 = 8;
const DESCRIPTOR: &[u8; 6] = b"\x01CD001";

struct Setup {
    port: Arc<Mutex<Port>>,
    disks: u32,
    window: Bulk,
    claimed: Option<u32>,
}

fn failure(e: DiskError) -> Error {
    match e {
        DiskError::OutOfRange => Error::Invalid,
        DiskError::Io => Error::Io,
    }
}

fn admit(caller: &Caller) -> Result<(), Error> {
    role::is_superuser(caller.badge)
        .then_some(())
        .ok_or(Error::NotPermitted)
}

fn is_medium(device: &mut Device) -> bool {
    let mut block = vec![0; BLOCK];
    device.read(DESCRIPTOR_BLOCK, &mut block).is_ok() && block.starts_with(DESCRIPTOR)
}

fn leave_volume() -> Result<(), Error> {
    let Some(service) = hxrt::lookup(fs::SERVICE) else {
        return Ok(());
    };
    let client = fs::Client::connect(Endpoint(service)).map_err(|_| Error::Busy)?;
    match client.release() {
        Ok(()) | Err(fs::Error::Absent) => Ok(()),
        Err(_) => Err(Error::Busy),
    }
}

fn leave_swap() -> Result<(), Error> {
    let Some(service) = hxrt::lookup(swap::SERVICE) else {
        return Ok(());
    };
    let client = swap::Client::connect(Endpoint(service)).map_err(|_| Error::Busy)?;
    match client.release_disk() {
        Ok(()) | Err(swap::Error::NoDisk) => Ok(()),
        Err(_) => Err(Error::Busy),
    }
}

impl Setup {
    fn geometry(&self, disk: u32) -> Result<Geometry, Error> {
        if disk >= self.disks {
            return Err(Error::NotFound);
        }
        self.port.lock().client.geometry(disk).map_err(|_| Error::Io)
    }

    fn device(&self, disk: u32) -> Result<Device, Error> {
        Ok(Device::whole(self.port.clone(), disk, self.geometry(disk)?))
    }

    fn bytes(count: u32) -> Result<usize, Error> {
        let bytes = (count as usize).checked_mul(BLOCK);
        bytes
            .filter(|bytes| (BLOCK..=BULK_BYTES).contains(bytes))
            .ok_or(Error::Invalid)
    }

    fn claimed(&self, disk: u32) -> Result<(), Error> {
        (self.claimed == Some(disk)).then_some(()).ok_or(Error::NotPermitted)
    }
}

impl Server for Setup {
    fn disks(&mut self, caller: &Caller) -> Result<u32, Error> {
        admit(caller).map(|()| self.disks)
    }

    fn target(&mut self, caller: &Caller, disk: u32) -> Result<Target, Error> {
        admit(caller)?;
        let geometry = self.geometry(disk)?;
        Ok(Target {
            blocks: geometry.blocks,
            read_only: geometry.read_only,
            is_medium: is_medium(&mut self.device(disk)?),
        })
    }

    fn window_page(&mut self, caller: &Caller, index: u8) -> Result<Cap, Error> {
        admit(caller)?;
        self.window.page(index).map(Cap::Slot).ok_or(Error::Invalid)
    }

    fn claim(&mut self, caller: &Caller, disk: u32) -> Result<(), Error> {
        let target = self.target(caller, disk)?;
        if target.read_only || target.is_medium {
            return Err(Error::ReadOnly);
        }
        leave_volume()?;
        leave_swap()?;
        self.claimed = Some(disk);
        println!("hxsetup: disk {disk} is given to the installer");
        Ok(())
    }

    fn read(&mut self, caller: &Caller, disk: u32, first: u64, count: u32) -> Result<(), Error> {
        admit(caller)?;
        let bytes = Self::bytes(count)?;
        let mut device = self.device(disk)?;
        device
            .read(first, &mut self.window.bytes_mut()[..bytes])
            .map_err(failure)
    }

    fn write(&mut self, caller: &Caller, disk: u32, first: u64, count: u32) -> Result<(), Error> {
        admit(caller)?;
        self.claimed(disk)?;
        let bytes = Self::bytes(count)?;
        let mut device = self.device(disk)?;
        device.write(first, &self.window.bytes()[..bytes]).map_err(failure)
    }

    fn flush(&mut self, caller: &Caller, disk: u32) -> Result<(), Error> {
        admit(caller)?;
        self.claimed(disk)?;
        self.device(disk)?.flush().map_err(failure)
    }
}

fn open() -> Option<Setup> {
    let client = blk::Client::connect(Endpoint(hxrt::lookup(blk::SERVICE)?)).ok()?;
    let window = Bulk::receive_shared(|index| client.window_page(index)).ok()?;
    let disks = client.disks().ok()?;
    Some(Setup {
        port: Arc::new(Mutex::new(Port { client, window }).ok()?),
        disks,
        window: Bulk::create().ok()?,
        claimed: None,
    })
}

fn main() -> i32 {
    hxproto::root::grow_from_parent();
    let Some(service) = hxrt::lookup(setup::SERVICE) else {
        println!("hxsetup: no {} in the namespace", setup::SERVICE);
        return 1;
    };
    let Some(setup) = open() else {
        println!("hxsetup: no disk driver, nothing can be installed");
        return 1;
    };
    match Listener::new(Endpoint(service)) {
        Ok(mut listener) => listener.serve(&mut Service(setup), |_| false),
        Err(e) => println!("hxsetup: listener: {e:?}"),
    }
    1
}
