#![no_std]
#![no_main]

extern crate alloc;

mod access;
mod base;
mod changes;
mod clock;
mod config;
mod counter;
mod devfs;
mod fifo;
mod frames;
mod fs;
mod gate;
mod handles;
mod hangup;
mod initfs;
mod locks;
mod namespace;
mod pipe;
mod pts;
mod pty;
mod remote;
mod service;
mod share;
mod sleepers;
mod socket;
mod tmpfs;
mod unionfs;
mod view;
mod windows;

use alloc::boxed::Box;
use alloc::rc::Rc;
use core::cell::RefCell;

use hxproto::initrd;
use hxproto::transport::Listener;
use hxproto::vfs::{MountOptions, Service};
use hxrt::ipc::Endpoint;
use hxrt::println;

use base::Base;
use changes::Changes;
use config::{Config, Root};
use counter::Counters;
use devfs::DevFs;
use fifo::Fifos;
use fs::FileSystem;
use gate::Gate;
use handles::Table;
use initfs::InitFs;
use locks::Locks;
use namespace::{Namespace, Vnode};
use pipe::Pipes;
use pts::PtsFs;
use pty::{PTY_LIMIT, Ptys, Registry};
use remote::Remote;
use service::Devices;
use service::Vfs;
use sleepers::Sleepers;
use socket::Sockets;
use tmpfs::TmpFs;
use unionfs::UnionFs;
use windows::Windows;

hxrt::main!(main);

const SERVICE: &str = "/svc/vfs";
const INITRD: &str = "/svc/initrd";
const TMP: &[u8] = b"/tmp";
const TMP_MODE: u16 = 0o1777;
const ROOT_MODE: u16 = 0o755;
const DEV: &[u8] = b"/dev";
const SHM: &[u8] = b"/dev/shm";
const PTS: &[u8] = b"/dev/pts";
const VOLUME: &[u8] = b"/mnt";
const BASE_DIRECTORIES: [&[u8]; 2] = [b"/bin", b"/usr"];
const RUN: &[u8] = b"/var/run";
const LOCAL: &[u8] = b"/usr/local";
const UNRELEASED: i32 = 2;

fn read_initrd() -> Result<Box<dyn FileSystem>, &'static str> {
    let files = hxrt::lookup(INITRD).ok_or("no /svc/initrd in the namespace")?;
    let files = initrd::Client::connect(Endpoint(files)).map_err(|_| "cannot reach /svc/initrd")?;
    let files = InitFs::load(files).map_err(|_| "cannot read the initrd")?;
    Ok(Box::new(files))
}

fn open_root(config: &Config) -> Result<Box<dyn FileSystem>, &'static str> {
    match config.root {
        Root::Initrd => read_initrd(),
        Root::Overlay(bytes) => {
            let upper = TmpFs::new(bytes, config.overlay_files, ROOT_MODE).map_err(|_| "cannot create the overlay")?;
            let layered = UnionFs::new(read_initrd()?, upper).map_err(|_| "cannot layer the root")?;
            Ok(Box::new(layered))
        }
        Root::Volume => {
            let volume = Remote::connect().ok_or("the system volume is missing or damaged")?;
            Ok(Box::new(volume))
        }
    }
}

fn mount_base(namespace: &mut Namespace, version: &[u8]) -> Result<(), &'static str> {
    let local = Remote::connect_at(&[b"usr", b"local"]).ok_or("the volume has no /usr/local")?;
    for point in BASE_DIRECTORIES {
        let directory = Base::open(version, &point[1..]).ok_or("the system version of this start is missing")?;
        namespace
            .mount(point, Box::new(directory), MountOptions::default())
            .map_err(|_| "cannot mount the system version")?;
    }
    namespace
        .mount(LOCAL, Box::new(local), MountOptions::NO_SET_ID)
        .map(drop)
        .map_err(|_| "cannot mount /usr/local")
}

fn mount(config: &Config, registry: &Registry) -> Result<(Namespace, Devices), &'static str> {
    let mut namespace = Namespace::new(open_root(config)?);
    if let Some(version) = &config.base {
        mount_base(&mut namespace, version.as_slice())?;
    }
    let tmp = TmpFs::new(config.tmp_bytes, config.tmp_files, TMP_MODE).map_err(|_| "cannot create /tmp")?;
    namespace
        .mount(TMP, Box::new(tmp), MountOptions::NO_SET_ID)
        .map_err(|_| "cannot mount /tmp")?;
    let dev = namespace
        .mount(DEV, Box::new(DevFs::new()), MountOptions::NO_PROGRAMS)
        .map_err(|_| "cannot mount /dev")?;
    let pts = namespace
        .mount(PTS, Box::new(PtsFs::new(registry.clone())), MountOptions::NO_PROGRAMS)
        .map_err(|_| "cannot mount /dev/pts")?;
    let shm = TmpFs::new(config.shm_bytes, config.shm_files, TMP_MODE).map_err(|_| "cannot create /dev/shm")?;
    namespace
        .mount(SHM, Box::new(shm), MountOptions::NO_PROGRAMS)
        .map_err(|_| "cannot mount /dev/shm")?;
    let run = TmpFs::new(config.shm_bytes, config.tmp_files, ROOT_MODE).map_err(|_| "cannot create /var/run")?;
    if namespace.mount(RUN, Box::new(run), MountOptions::NO_PROGRAMS).is_err() {
        println!("hxvfs: no /var/run to mount, its files stay on the disk");
    }
    if config.root != Root::Volume
        && let Some(volume) = Remote::connect()
    {
        namespace
            .mount(VOLUME, Box::new(volume), MountOptions::NO_SET_ID)
            .map_err(|_| "cannot mount /mnt")?;
    }
    let devices = Devices {
        pty_master: Vnode {
            mount: dev,
            node: devfs::PTY_MASTER,
        },
        pts_mount: pts,
    };
    Ok((namespace, devices))
}

fn main() -> i32 {
    hxproto::root::grow_from_parent();
    let config = match Config::parse(hxrt::args().skip(1)) {
        Ok(c) => c,
        Err(e) => {
            println!("hxvfs: bad arguments: {e:?}");
            return 1;
        }
    };
    let Some(endpoint) = hxrt::lookup(SERVICE) else {
        println!("hxvfs: no {SERVICE} in the namespace");
        return 1;
    };
    let registry: Registry = Rc::new(RefCell::new([None; PTY_LIMIT]));
    let (namespace, devices) = match mount(&config, &registry) {
        Ok(n) => n,
        Err(e) => {
            println!("hxvfs: cannot start: {e}");
            return 1;
        }
    };
    let table = match Table::new(Endpoint(endpoint), config.handles) {
        Ok(t) => t,
        Err(e) => {
            println!("hxvfs: cannot start: {e:?}");
            return 1;
        }
    };
    let mut listener = match Listener::new(Endpoint(endpoint)) {
        Ok(l) => l,
        Err(e) => {
            println!("hxvfs: listener: {e:?}");
            return 1;
        }
    };
    let bell = match listener.bell() {
        Ok(b) => b,
        Err(e) => {
            println!("hxvfs: listener: {e:?}");
            return 1;
        }
    };
    let mut service = Gate(Service(Vfs {
        drafts: hxproto::drafts::Drafts::new(hxproto::vfs::LOCAL_MESSAGE_BYTES),
        namespace,
        table,
        pipes: Pipes::new(),
        fifos: Fifos::new(),
        ptys: Ptys::new(registry),
        devices,
        windows: Windows::new(),
        locks: Locks::new(),
        sleepers: Sleepers::new(),
        changes: Changes::new(),
        sockets: Sockets::new(),
        counters: Counters::new(bell),
    }));
    let sessions = config.sessions;
    let finished = |s: &Gate| sessions.is_some_and(|n| s.0.0.table.ended_sessions() >= n);
    listener.serve_with_bell(&mut service, |s| s.0.0.counters.expire(), finished);
    let table = &service.0.0.table;
    if table.live_handles() == 0
        && table.live_sessions() == 0
        && service.0.0.pipes.live() == 0
        && service.0.0.sockets.live() == 0
        && service.0.0.counters.live() == 0
        && service.0.0.ptys.live_count() == 0
    {
        println!("hxvfs: {} sessions ended, all handles closed", table.ended_sessions());
        return 0;
    }
    println!(
        "hxvfs: {} handles in {} sessions still open",
        table.live_handles(),
        table.live_sessions()
    );
    UNRELEASED
}
