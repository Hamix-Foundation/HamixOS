#![no_std]
#![no_main]

extern crate alloc;

mod blocks;
mod command;
mod energy;
mod image;
mod images;
mod load;
mod pending;
mod service;
mod table;
mod watchers;

use images::Images;

use alloc::sync::Arc;
use alloc::vec::Vec;

use hxproto::proc::DEFAULT_HOST_NAME;
use hxproto::proc::{FAULTED, Service};
use hxproto::transport::Listener;
use hxproto::{initrd, power, root, vfs};
use hxrt::ipc::{Endpoint, Reply};
use hxrt::sync::Mutex;
use hxrt::sys::abi::Rights;
use hxrt::{println, thread};
use hxspawn::{NameGrant, Parent};

use blocks::Blocks;
use energy::Meter;
use load::Load;
use service::{Gate, HostName, Processes, Shared};
use table::{Life, Table, exit_of, pid_of};

hxrt::main!(main);

const SERVICE: &str = "/svc/proc";
const INITRD: &str = "/svc/initrd";
const ASID_POOL: &str = "/cap/asid";
const VFS: &str = "/svc/vfs";
const FROM_ROOT: [&str; 2] = [INITRD, power::SERVICE];
const FOR_INIT: [&str; 4] = [INITRD, "/svc/console", power::SERVICE, power::SOFT_OFF];
const CLOCK: &str = "/svc/clock";
const INIT_PID: u64 = 1;
const MIB: usize = 1 << 20;
const DEFAULT_CHILD_QUOTA_MIB: usize = 32;
const DEFAULT_IMAGE_CACHE_MIB: usize = 8;
const WHOLE_PERCENT: u64 = 100;
const UNRELEASED: i32 = 2;
const CLIENT_RIGHTS: Rights = Rights::WRITE.union(Rights::GRANT).union(Rights::GRANT_REPLY);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ArgError {
    Quota,
    Spawns,
    Images,
    Init,
    Unknown,
}

#[derive(Clone, Copy)]
enum ChildQuota {
    Bytes(usize),
    Percent(u64),
}

impl ChildQuota {
    fn parse(text: &str) -> Option<Self> {
        match text.strip_suffix('%') {
            Some(percent) => percent
                .parse()
                .ok()
                .filter(|p| (1..=WHOLE_PERCENT).contains(p))
                .map(Self::Percent),
            None => text
                .parse::<usize>()
                .ok()
                .filter(|&mib| mib > 0)
                .and_then(|mib| mib.checked_mul(MIB))
                .map(Self::Bytes),
        }
    }

    fn resolve(self, root: &root::Client) -> Result<usize, root::Error> {
        match self {
            Self::Bytes(bytes) => Ok(bytes),
            Self::Percent(percent) => Ok((root.system_usage()?.limit / WHOLE_PERCENT * percent) as usize),
        }
    }
}

struct Config<'a> {
    child_quota: ChildQuota,
    spawns: Option<usize>,
    images: usize,
    init: Option<&'a str>,
}

fn parse<'a>(args: impl Iterator<Item = &'a [u8]>) -> Result<Config<'a>, ArgError> {
    let mut config = Config {
        child_quota: ChildQuota::Bytes(DEFAULT_CHILD_QUOTA_MIB * MIB),
        spawns: None,
        images: DEFAULT_IMAGE_CACHE_MIB * MIB,
        init: None,
    };
    for arg in args {
        let arg = core::str::from_utf8(arg).map_err(|_| ArgError::Unknown)?;
        if let Some(quota) = arg.strip_prefix("quota=") {
            config.child_quota = ChildQuota::parse(quota).ok_or(ArgError::Quota)?;
        } else if let Some(path) = arg.strip_prefix("init=") {
            config.init = Some(path).filter(|p| !p.is_empty());
            if config.init.is_none() {
                return Err(ArgError::Init);
            }
        } else if let Some(mib) = arg.strip_prefix("images=") {
            config.images = mib.parse::<usize>().map_err(|_| ArgError::Images)? * MIB;
        } else if let Some(n) = arg.strip_prefix("spawns=") {
            config.spawns = Some(n.parse().ok().filter(|&n| n > 0).ok_or(ArgError::Spawns)?);
        } else {
            return Err(ArgError::Unknown);
        }
    }
    Ok(config)
}

fn inherited_names() -> Vec<NameGrant<'static>> {
    hxrt::names()
        .filter_map(|(name, cap)| core::str::from_utf8(name).ok().map(|name| (name, cap)))
        .filter(|(name, _)| ![SERVICE, ASID_POOL, VFS].contains(name))
        .map(|(name, cap)| NameGrant {
            name,
            cap,
            rights: CLIENT_RIGHTS,
            badge: None,
        })
        .collect()
}

fn main() -> i32 {
    hxproto::root::grow_from_parent();
    let Some(si) = hxrt::start_info() else {
        println!("hxproc: must be started by hxroot");
        return 1;
    };
    let config = match parse(hxrt::args().skip(1)) {
        Ok(c) => c,
        Err(e) => {
            println!("hxproc: bad arguments: {e:?}");
            return 1;
        }
    };
    let (Some(service), Some(files), Some(asid_pool)) =
        (hxrt::lookup(SERVICE), hxrt::lookup(INITRD), hxrt::lookup(ASID_POOL))
    else {
        println!("hxproc: needs {SERVICE}, {INITRD} and {ASID_POOL} in the namespace");
        return 1;
    };
    let (Ok(root), Ok(files)) = (
        root::Client::connect(Endpoint(si.parent)),
        initrd::Client::connect(Endpoint(files)),
    ) else {
        println!("hxproc: cannot connect to hxroot or {INITRD}");
        return 1;
    };
    let Ok(child_quota) = config.child_quota.resolve(&root) else {
        println!("hxproc: hxroot does not tell how much memory there is");
        return 1;
    };
    let (Ok(supervisor), Ok(reply)) = (Endpoint::new(), Reply::new()) else {
        println!("hxproc: cannot create endpoints");
        return 1;
    };
    let files_service = hxrt::lookup(VFS).and_then(|ep| vfs::Client::connect(Endpoint(ep)).ok());
    let Ok(table) = Mutex::new(Table::new(
        Blocks::new(root),
        Images::new(config.images),
        config.spawns,
        files_service,
    )) else {
        println!("hxproc: cannot create a mutex");
        return 1;
    };
    let default_name = HostName::from_slice(DEFAULT_HOST_NAME.as_bytes()).unwrap_or_default();
    let Ok(host_name) = Mutex::new(default_name) else {
        println!("hxproc: no memory for the host name");
        return 1;
    };
    let Ok(energy) = Meter::new() else {
        println!("hxproc: out of memory");
        return 1;
    };
    let shared = Arc::new(Shared {
        table,
        parent: Parent {
            supervisor,
            service: Endpoint(service),
            counter_frequency: si.counter_frequency,
            user_top: si.user_top,
            asid_pool,
        },
        child_quota,
        host_name,
        load: Load::new(),
        energy,
    });
    let measured = shared.clone();
    if let Err(e) = thread::spawn(move || measured.load.keep()) {
        println!("hxproc: no load averages: {e:?}");
    }
    let processes = Processes {
        shared: shared.clone(),
        files,
        wake: supervisor,
        inherited: inherited_names(),
    };
    if let Some(init) = config.init {
        match processes.start(table::ORPHAN, &service::Job::program(init.as_bytes()), &[], None) {
            Ok(pid) => {
                shared.table.lock().set_init(pid);
                println!("hxproc: {init} started as pid {pid}");
            }
            Err(e) => {
                println!("hxproc: cannot start {init}: {e:?}");
                return 1;
            }
        }
    }
    let served = thread::spawn(move || match Listener::new(Endpoint(service)) {
        Ok(mut listener) => listener.serve(&mut Gate(Service(processes)), |_| false),
        Err(e) => println!("hxproc: listener: {e:?}"),
    });
    match served {
        Ok(handle) => drop(handle),
        Err(e) => {
            println!("hxproc: cannot start the service thread: {e:?}");
            return 1;
        }
    }
    supervise(&shared, supervisor, reply)
}

fn supervise(shared: &Shared, supervisor: Endpoint, reply: Reply) -> i32 {
    loop {
        let msg = supervisor.recv(reply);
        let mut table = shared.table.lock();
        let exit = table
            .admit(msg.badge)
            .and_then(pid_of)
            .map(|pid| (pid, exit_of(pid, &msg)));
        if let Some((pid, exit)) = exit
            && exit.how == FAULTED
            && let Some(Life::Running(child)) = table.get(pid).map(|p| &p.life)
        {
            let [pc, address, access, ..] = msg.mr;
            println!(
                "hxproc: [{pid}] {} fault {:#x} at pc {pc:#x} (link address {:#x}), address {address:#x}, access {access:#x}",
                child.process.name,
                exit.code,
                pc.wrapping_sub(child.process.slide)
            );
        }
        if let Some((pid, exit)) = exit
            && let Err(e) = table.end(pid, exit)
        {
            println!("hxproc: [{pid}] teardown failed: {e:?}");
        }
        if table.finished() {
            return match table.memory.all_free() {
                true => 0,
                false => {
                    println!("hxproc: {} memory blocks still in use", table.memory.in_use());
                    UNRELEASED
                }
            };
        }
    }
}
