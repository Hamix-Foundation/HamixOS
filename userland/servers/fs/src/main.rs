#![no_std]
#![no_main]

extern crate alloc;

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

use hxblk_disk::{Device, Port};
use service::{Files, Mounted, now};

hxrt::main!(main);

const COMMIT_INTERVAL_NS: u64 = 5_000_000_000;
const MIB: u64 = 1 << 20;

type Uuid = [u8; 16];

const UUID_DIGITS: usize = 2 * size_of::<Uuid>();
const VOLUME_ARGUMENT: &[u8] = b"volume=";

fn parse_uuid(digits: &[u8]) -> Option<Uuid> {
    let digits = core::str::from_utf8(digits).ok()?;
    (digits.len() == UUID_DIGITS).then_some(())?;
    let whole = u128::from_str_radix(digits, 16).ok()?;
    Some(whole.to_be_bytes())
}

fn wanted_volume() -> Result<Option<Uuid>, &'static str> {
    hxrt::args().skip(1).try_fold(None, |_, argument| {
        argument
            .strip_prefix(VOLUME_ARGUMENT)
            .and_then(parse_uuid)
            .map(Some)
            .ok_or("bad arguments, expected volume=<32 hexadecimal digits>")
    })
}

fn mount(device: Device, disk: u32, wanted: Option<Uuid>) -> Option<Volume<Device>> {
    let identity = probe(&mut device.clone()).ok()?;
    if wanted.is_some_and(|uuid| uuid != identity.uuid) {
        return None;
    }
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

fn find(wanted: Option<Uuid>) -> Option<Volume<Device>> {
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
            .find_map(|device| mount(device, disk, wanted))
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
    let wanted = match wanted_volume() {
        Ok(wanted) => wanted,
        Err(e) => {
            println!("hxfs: {e}");
            return 1;
        }
    };
    let volume = find(wanted);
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
