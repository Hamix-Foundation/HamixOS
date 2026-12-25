#![no_std]
#![no_main]

extern crate alloc;

mod device;
mod service;

use alloc::sync::Arc;

use hxfs_volume::partition::partitions;
use hxfs_volume::{BLOCK, Disk, FsError, Volume, assume_accelerated, is_accelerated, probe};
use hxproto::blk;
use hxproto::fs::{self, Service};
use hxproto::transport::{Bulk, Listener};
use hxrt::cpu::ARM_CRC32;
use hxrt::ipc::Endpoint;
use hxrt::sync::Mutex;
use hxrt::{println, thread};

use device::{Device, Port};
use service::{Files, Mounted, now};

hxrt::main!(main);

const COMMIT_INTERVAL_NS: u64 = 5_000_000_000;
const MIB: u64 = 1 << 20;

fn mount(device: Device, disk: u32) -> Option<Volume<Device>> {
    probe(&mut device.clone()).ok()?;
    let mebibytes = device.blocks() * BLOCK as u64 / MIB;
    match Volume::mount(device) {
        Ok(mut volume) => {
            volume.set_time(now());
            println!(
                "hxfs: volume {:?} on disk {disk}, {mebibytes} MiB, generation {}",
                volume.identity().label_text(),
                volume.generation()
            );
            Some(volume)
        }
        Err(e) => {
            println!("hxfs: cannot mount the volume on disk {disk}: {e:?}");
            None
        }
    }
}

fn find() -> Option<Volume<Device>> {
    let client = blk::Client::connect(Endpoint(hxrt::lookup(blk::SERVICE)?)).ok()?;
    let window = Bulk::receive_shared(|index| client.window_page(index)).ok()?;
    let disks = client.disks().ok()?;
    let port = Arc::new(Mutex::new(Port { client, window }).ok()?);
    (0..disks).find_map(|disk| {
        let geometry = port.lock().client.geometry(disk).ok().filter(|g| !g.read_only)?;
        let mut whole = Device::whole(port.clone(), disk, geometry);
        let parts = partitions(&mut whole).unwrap_or_default();
        core::iter::once(whole.clone())
            .chain(parts.into_iter().map(|range| whole.part(range)))
            .find_map(|device| mount(device, disk))
    })
}

fn commit_periodically(volume: &Mounted) {
    loop {
        let _ = hxrt::time::sleep_ns(COMMIT_INTERVAL_NS);
        if let Some(volume) = volume.lock().as_mut().filter(|v| v.is_changed() && !v.is_failed())
            && let Err(e) = volume.commit()
            && e != FsError::ReadOnly
        {
            println!("hxfs: cannot commit: {e:?}, the volume is read-only now");
        }
    }
}

fn main() -> i32 {
    hxproto::root::grow_from_parent();
    let Some(service) = hxrt::lookup(fs::SERVICE) else {
        println!("hxfs: no {} in the namespace", fs::SERVICE);
        return 1;
    };
    if hxrt::cpu::features() & ARM_CRC32 != 0 {
        unsafe { assume_accelerated() };
    }
    println!(
        "hxfs: checksums by {}",
        if is_accelerated() { "cpu instructions" } else { "tables" }
    );
    let volume = find();
    let mounted = volume.is_some();
    if !mounted {
        println!("hxfs: no volume");
    }
    let (Ok(volume), Ok(window)) = (Mutex::new(volume), Bulk::create()) else {
        println!("hxfs: out of memory");
        return 1;
    };
    let volume = Arc::new(volume);
    let shared = volume.clone();
    if mounted && thread::spawn(move || commit_periodically(&shared)).is_err() {
        println!("hxfs: cannot start the commit thread");
        return 1;
    }
    match Listener::new(Endpoint(service)) {
        Ok(mut listener) => listener.serve(&mut Service(Files { volume, window }), |_| false),
        Err(e) => println!("hxfs: listener: {e:?}"),
    }
    1
}
