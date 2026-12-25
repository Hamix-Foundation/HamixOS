#![no_std]
#![no_main]

extern crate alloc;

mod ahci;
mod disk;
mod nvme;
mod virtio_blk;
mod window;

use alloc::boxed::Box;
use alloc::vec::Vec;

use hxdriver::DeviceError;
use hxdriver::pci::{self, Function};
use hxdriver::virtio::VENDOR;
use hxproto::blk::{self, Error, Geometry, Server, Service};
use hxproto::device::Address;
use hxproto::transport::Listener;
use hxproto::{Caller, Cap, device};
use hxrt::ipc::Endpoint;
use hxrt::println;

use disk::{Disk, Operation};
use virtio_blk::{MODERN, TRANSITIONAL, VirtioBlk};
use window::Window;

hxrt::main!(main);

const DEVICES: &str = device::DISK;

struct Disks {
    disks: Vec<Box<dyn Disk>>,
    window: Window,
}

impl Disks {
    fn disk(&mut self, index: u32) -> Result<(&mut dyn Disk, &Window), Error> {
        let disk = self.disks.get_mut(index as usize).ok_or(Error::NotFound)?;
        Ok((disk.as_mut(), &self.window))
    }

    fn transfer(&mut self, disk: u32, operation: Operation, first: u64, count: u32) -> Result<(), Error> {
        let (disk, window) = self.disk(disk)?;
        let pages = window.pages(count).ok_or(Error::Invalid)?;
        first
            .checked_add(u64::from(count))
            .filter(|&end| end <= disk.geometry().blocks)
            .ok_or(Error::Invalid)?;
        if operation == Operation::Write && disk.geometry().read_only {
            return Err(Error::ReadOnly);
        }
        match disk.transfer(operation, first, pages) {
            true => Ok(()),
            false => Err(Error::Io),
        }
    }
}

impl Server for Disks {
    fn disks(&mut self, _: &Caller) -> Result<u32, Error> {
        Ok(self.disks.len() as u32)
    }

    fn geometry(&mut self, _: &Caller, disk: u32) -> Result<Geometry, Error> {
        self.disk(disk).map(|(d, _)| d.geometry())
    }

    fn window_page(&mut self, _: &Caller, index: u8) -> Result<Cap, Error> {
        self.window.page(index).map(Cap::Slot).ok_or(Error::Invalid)
    }

    fn read(&mut self, _: &Caller, disk: u32, first: u64, count: u32) -> Result<(), Error> {
        self.transfer(disk, Operation::Read, first, count)
    }

    fn write(&mut self, _: &Caller, disk: u32, first: u64, count: u32) -> Result<(), Error> {
        self.transfer(disk, Operation::Write, first, count)
    }

    fn flush(&mut self, _: &Caller, disk: u32) -> Result<(), Error> {
        match self.disk(disk)?.0.flush() {
            true => Ok(()),
            false => Err(Error::Io),
        }
    }
}

type Opened = Result<Vec<Box<dyn Disk>>, DeviceError>;

fn open(devices: &device::Client, function: &Function) -> Opened {
    match (function.ids(), function.class()) {
        ((VENDOR, TRANSITIONAL | MODERN), _) => {
            let disk = VirtioBlk::open(devices, function)?;
            Ok(Vec::from([Box::new(disk) as Box<dyn Disk>]))
        }
        (_, nvme::CLASS) => nvme::open(devices, function),
        (_, ahci::CLASS) => ahci::open(devices, function),
        _ => Ok(Vec::new()),
    }
}

fn announce(address: &Address, disk: &dyn Disk) {
    let geometry = disk.geometry();
    println!(
        "hxblk: {} at {:02x}:{:02x}.{}, {} blocks, {}, {}",
        disk.kind(),
        address.bus,
        address.device,
        address.function,
        geometry.blocks,
        if geometry.read_only { "read-only" } else { "writable" },
        if disk.has_interrupt() { "msi" } else { "polled" }
    );
}

fn find(devices: &device::Client) -> Vec<Box<dyn Disk>> {
    let functions = pci::find_all(devices, |_| true).unwrap_or_default();
    let mut disks = Vec::new();
    for function in &functions {
        let a = &function.address;
        match open(devices, function) {
            Ok(found) => {
                found.iter().for_each(|disk| announce(a, disk.as_ref()));
                disks.extend(found);
            }
            Err(e) => println!("hxblk: {:02x}:{:02x}.{}: {e:?}", a.bus, a.device, a.function),
        }
    }
    disks
}

fn main() -> i32 {
    hxproto::root::grow_from_parent();
    let (Some(devices), Some(service)) = (hxrt::lookup(DEVICES), hxrt::lookup(blk::SERVICE)) else {
        println!("hxblk: needs {DEVICES} and {}", blk::SERVICE);
        return 1;
    };
    let Ok(devices) = device::Client::connect(Endpoint(devices)) else {
        println!("hxblk: cannot reach {DEVICES}");
        return 1;
    };
    let disks = find(&devices);
    let window = match Window::new() {
        Ok(w) => w,
        Err(e) => {
            println!("hxblk: cannot create the transfer window: {e:?}");
            return 1;
        }
    };
    match Listener::new(Endpoint(service)) {
        Ok(mut listener) => listener.serve(&mut Service(Disks { disks, window }), |_| false),
        Err(e) => println!("hxblk: listener: {e:?}"),
    }
    1
}
