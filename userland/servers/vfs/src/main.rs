#![no_std]
#![no_main]

extern crate alloc;

mod access;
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

use changes::Changes;
use config::Config;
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
const UNRELEASED: i32 = 2;

fn mount(config: &Config, registry: &Registry) -> Result<(Namespace, Devices), &'static str> {
    let files = hxrt::lookup(INITRD).ok_or("no /svc/initrd in the namespace")?;
    let files = initrd::Client::connect(Endpoint(files)).map_err(|_| "cannot reach /svc/initrd")?;
    let root = InitFs::load(files).map_err(|_| "cannot read the initrd")?;
    let base: Box<dyn FileSystem> = match config.overlay_bytes {
        Some(bytes) => {
            let upper = TmpFs::new(bytes, config.overlay_files, ROOT_MODE).map_err(|_| "cannot create the overlay")?;
            Box::new(UnionFs::new(Box::new(root), upper).map_err(|_| "cannot layer the root")?)
        }
        None => Box::new(root),
    };
    let mut namespace = Namespace::new(base);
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
    if let Some(volume) = Remote::connect() {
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
