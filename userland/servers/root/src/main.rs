#![no_std]
#![no_main]

extern crate alloc;

mod config;
mod devices;
mod initrd;
mod names;
mod platform;
mod pool;
mod power;
mod processor;
mod ration;
mod service;

use alloc::string::String;
use alloc::sync::Arc;
use alloc::vec::Vec;

use hxabi::start;
use hxproto::Bytes;
use hxproto::root::{Processor, Service};
use hxproto::transport::Listener;
use hxrt::ipc::{Endpoint, Msg, Reply};
use hxrt::sync::Mutex;
use hxrt::sys::abi::bootinfo::SLOT_ASID_POOL;
use hxrt::sys::abi::bootinfo::extra::{self, Initrd, InitrdMemory};
use hxrt::sys::abi::object::fault;
use hxrt::sys::abi::{BootInfo, CPtr};
use hxrt::sys::invoke::{cnode_revoke, platform_control_power_off, platform_control_reset};
use hxrt::{println, space, sys, thread};
use microhx_boot::cpio::Archive;

use config::{Config, INITRD_SERVICE, Idle, PLATFORM_SERVICE, POWER_SERVICE, ProgramSpec};
use hxspawn::{Parent, Prepared, Program};
use names::Registry;
use pool::{BlockId, Pool};
use service::{Root, Shared};

pub type Child = hxspawn::Child<BlockId>;

hxrt::main!(main);

const MIB: usize = 1 << 20;
const MIN_RESERVE: usize = 16 * MIB;
const MAX_RESERVE: usize = 32 * MIB;
const FAREWELL_NS: u64 = 3_000_000_000;
const RESERVE_SHARE: usize = 16;

pub fn cmdline(bi: &'static BootInfo) -> &'static str {
    sys::boot_records(bi)
        .record(extra::CMDLINE)
        .and_then(|b| core::str::from_utf8(b).ok())
        .map_or("", |s| s.trim_end_matches('\0'))
}

fn initrd(bi: &'static BootInfo) -> Option<Archive<'static>> {
    let record = Initrd::from_bytes(sys::boot_records(bi).record(extra::INITRD)?)?;
    let (va, size) = (usize::try_from(record.vaddr).ok()?, usize::try_from(record.size).ok()?);
    if va == 0 || size == 0 {
        return None;
    }
    let bytes = unsafe { core::slice::from_raw_parts(va as *const u8, size) };
    let archive = Archive::new(bytes);
    archive.validate().ok().map(|_| archive)
}

fn usable_memory(bi: &BootInfo) -> usize {
    let home = bi.cpu_cluster[0];
    bi.untyped_list[..bi.untyped.len().min(bi.untyped_list.len())]
        .iter()
        .filter(|u| u.is_device == 0 && (bi.clusters < 2 || u.cluster == home))
        .map(|u| 1usize << u.size_bits)
        .sum()
}

fn main() -> i32 {
    let Some(bi) = hxrt::boot_info() else {
        println!("hxroot: must run as the root task");
        return 1;
    };
    let config = match config::parse(cmdline(bi)) {
        Ok(c) => c,
        Err(e) => {
            println!("hxroot: bad command line: {e:?}");
            return 1;
        }
    };
    let Some(archive) = initrd(bi) else {
        println!("hxroot: no valid initrd");
        return 1;
    };
    let memory = usable_memory(bi);
    let mut pool = Pool::new();
    pool.fill(memory.saturating_sub((memory / RESERVE_SHARE).clamp(MIN_RESERVE, MAX_RESERVE)));
    println!(
        "hxroot: {} MiB for programs, {} cpu(s)",
        pool.total_bytes() / MIB,
        space::cpus()
    );
    let (Ok(supervisor), Ok(service), Ok(reply)) = (Endpoint::new(), Endpoint::new(), Reply::new()) else {
        println!("hxroot: cannot create endpoints");
        return 1;
    };
    let model = processor::model(platform::boot_fdt(bi).as_ref());
    let Ok(shared) = Mutex::new(Shared {
        pool,
        children: Vec::new(),
        names: Registry::new(bi.debug_control),
        processor: Processor {
            model: Bytes::from_slice(model.as_bytes()).unwrap_or_default(),
            cpus: space::cpus() as u32,
        },
    }) else {
        println!("hxroot: cannot create a mutex");
        return 1;
    };
    let shared = Arc::new(shared);
    if let Err(e) = serve(service, shared.clone()) {
        println!("hxroot: cannot start the service thread: {e:?}");
        return 1;
    }
    let keep_initrd = config.uses(INITRD_SERVICE);
    let services = [
        (keep_initrd, INITRD_SERVICE),
        (config.uses(PLATFORM_SERVICE), PLATFORM_SERVICE),
        (config.uses(POWER_SERVICE), POWER_SERVICE),
    ];
    for (_, name) in services.into_iter().filter(|(used, _)| *used) {
        let started = Endpoint::new().and_then(|ep| {
            match name {
                INITRD_SERVICE => initrd::serve(ep, archive),
                PLATFORM_SERVICE => platform::serve(ep, bi),
                _ => power::serve(ep, bi.platform_control),
            }
            .map(|()| ep)
        });
        match started {
            Ok(ep) => shared.lock().names.reserve(name, ep.0),
            Err(e) => {
                println!("hxroot: cannot serve {name}: {e:?}");
                return 1;
            }
        }
    }
    let parent = Parent {
        supervisor,
        service,
        counter_frequency: bi.counter_frequency,
        user_top: bi.user_top,
        asid_pool: SLOT_ASID_POOL,
    };
    if hxrt::random::strength() == hxrt::random::Strength::JitterOnly {
        println!("hxroot: no boot entropy, address layout seeded from timer jitter only");
    }
    let launcher = Launcher {
        config: &config,
        archive: Some(&archive),
        keep_initrd,
        parent: &parent,
        shared: &shared,
        next_id: 1,
    };
    supervise(launcher, reply, bi)
}

fn serve(endpoint: Endpoint, shared: Arc<Mutex<Shared>>) -> Result<(), hxrt::sys::abi::Error> {
    let handle = thread::spawn(move || match Listener::new(endpoint) {
        Ok(mut listener) => listener.serve(&mut Service(Root(shared)), |_| false),
        Err(e) => println!("hxroot: listener: {e:?}"),
    })?;
    drop(handle);
    Ok(())
}

struct Launcher<'a> {
    config: &'a Config,
    archive: Option<&'a Archive<'a>>,
    keep_initrd: bool,
    parent: &'a Parent,
    shared: &'a Mutex<Shared>,
    next_id: usize,
}

impl Launcher<'_> {
    fn launch(&mut self, group: &[ProgramSpec]) {
        for spec in group {
            let id = self.next_id;
            self.next_id += 1;
            let path = &spec.args[0];
            let Some(archive) = self.archive else {
                println!("hxroot: [{id}] {path}: the initrd is already released");
                continue;
            };
            let image = match archive.find(path) {
                Ok(Some(entry)) if entry.is_regular() => entry.data,
                _ => {
                    println!("hxroot: [{id}] {path}: not in the initrd");
                    continue;
                }
            };
            let mut s = self.shared.lock();
            let Shared {
                pool, children, names, ..
            } = &mut *s;
            let grants = match names.resolve(pool, spec, id) {
                Ok(g) => g,
                Err(e) => {
                    println!("hxroot: [{id}] {path}: refused: namespace {e:?}");
                    if let Err(e) = names.collect(pool, None, children) {
                        println!("hxroot: [{id}] {path}: namespace cleanup failed: {e:?}");
                    }
                    continue;
                }
            };
            let prepared = match Prepared::new(pool, image) {
                Ok(p) => p,
                Err(e) => {
                    println!("hxroot: [{id}] {path}: cannot load: {e:?}");
                    if let Err(e) = names.collect(pool, None, children) {
                        println!("hxroot: [{id}] {path}: namespace cleanup failed: {e:?}");
                    }
                    continue;
                }
            };
            let args: Vec<&[u8]> = spec.args.iter().map(String::as_bytes).collect();
            let program = Program {
                id,
                args: &args,
                environment: &[],
                names: &grants,
                image: &prepared,
                quota: spec.quota.unwrap_or(self.config.quota),
                memory_bits: spec.memory_bits,
                cpu: id,
                inheritance: start::Inheritance::DEFAULT,
            };
            let spawned = hxspawn::spawn(pool, self.parent, &program);
            match spawned {
                Ok(mut child) => {
                    child.adopt(prepared);
                    println!("hxroot: [{id}] {} started", child.name);
                    children.push(child);
                    names.bind(id, spec);
                }
                Err(e) => {
                    prepared.release(pool);
                    println!("hxroot: [{id}] {path}: cannot start: {e:?}");
                    if let Err(e) = names.collect(pool, None, children) {
                        println!("hxroot: [{id}] {path}: namespace cleanup failed: {e:?}");
                    }
                }
            }
        }
    }
}

fn outcome(msg: &Msg) -> String {
    let label = msg.label();
    match label {
        start::EXIT => alloc::format!("exited with {}", msg.mr[0] as isize),
        fault::VM_FAULT => alloc::format!(
            "faulted: vm fault at {:#x}, pc {:#x}",
            msg.mr[fault::VM_ADDR],
            msg.mr[fault::VM_PC]
        ),
        fault::USER_EXCEPTION => alloc::format!("faulted: exception {:#x}, pc {:#x}", msg.mr[1], msg.mr[0]),
        fault::UNKNOWN_SYSCALL => alloc::format!("faulted: unknown syscall {}, pc {:#x}", msg.mr[1], msg.mr[0]),
        _ => alloc::format!("faulted: label {label:#x}"),
    }
}

fn supervise(mut launcher: Launcher, reply: Reply, bi: &'static BootInfo) -> i32 {
    let config = launcher.config;
    let shared = launcher.shared;
    let supervisor = launcher.parent.supervisor;
    let mut groups = config.groups.iter().peekable();
    loop {
        if groups.peek().is_none() && launcher.archive.take().is_some() {
            if launcher.keep_initrd {
                println!("hxroot: initrd kept for {INITRD_SERVICE}");
            } else {
                release_initrd(&mut shared.lock().pool, bi);
            }
        }
        if shared.lock().children.is_empty() {
            if let Some(group) = groups.next() {
                launcher.launch(group);
                continue;
            }
            if config.idle == Idle::PowerOff {
                return power_off(shared, bi);
            }
        }
        let msg = supervisor.recv(reply);
        let mut s = shared.lock();
        let Shared {
            pool, children, names, ..
        } = &mut *s;
        let Some(index) = children.iter().position(|c| c.id == msg.badge) else {
            continue;
        };
        let child = children.swap_remove(index);
        let (id, name) = (child.id, child.name.clone());
        let vital = names.provides_any(id, &config.vital);
        let torn_down = child.teardown(pool);
        let stopped = torn_down.and(names.collect(pool, Some(id), children));
        match stopped {
            Ok(()) => println!("hxroot: [{id}] {name} {}", outcome(&msg)),
            Err(e) => println!("hxroot: [{id}] {name} {}, teardown failed: {e:?}", outcome(&msg)),
        }
        if vital {
            println!("hxroot: the system cannot work without {name}, restarting the computer");
            drop(s);
            let _ = hxrt::time::sleep_ns(FAREWELL_NS);
            return stop(bi.platform_control, true);
        }
    }
}

fn release_initrd(pool: &mut Pool, bi: &'static BootInfo) {
    let Some(memory) = sys::boot_records(bi)
        .record(extra::INITRD_MEMORY)
        .and_then(InitrdMemory::from_bytes)
    else {
        return;
    };
    if bi.clusters > 1 && memory.cluster != bi.cpu_cluster[0] as u64 {
        println!("hxroot: initrd memory belongs to another cluster, kept");
        return;
    }
    let slots = memory.untyped_start as usize..memory.untyped_end as usize;
    if slots.len() != memory.untyped_bits().count() {
        println!("hxroot: malformed initrd memory record");
        return;
    }
    let mut returned = 0;
    for (cap, bits) in slots.zip(memory.untyped_bits()) {
        match cnode_revoke(space::cnode(), cap, usize::BITS as usize) {
            Ok(()) => {
                pool.adopt(cap, bits as u8);
                returned += 1usize << bits;
            }
            Err(e) => println!("hxroot: initrd untyped {cap}: revoke failed: {e:?}"),
        }
    }
    println!(
        "hxroot: initrd memory returned: {} KiB, {} MiB for programs",
        returned >> 10,
        pool.total_bytes() / MIB
    );
}

fn power_off(shared: &Mutex<Shared>, bi: &BootInfo) -> i32 {
    {
        let s = shared.lock();
        if s.pool.is_whole() && s.names.is_empty() {
            println!("hxroot: all programs stopped, memory reclaimed");
        } else {
            println!(
                "hxroot: all programs stopped, {} of {} bytes not reclaimed",
                s.pool.total_bytes() - s.pool.free_bytes(),
                s.pool.total_bytes()
            );
        }
    }
    println!("hxroot: platform stop");
    stop(bi.platform_control, false)
}

fn stop(control: CPtr, restart: bool) -> i32 {
    let actions = match restart {
        true => [platform_control_reset, platform_control_power_off],
        false => [platform_control_power_off, platform_control_reset],
    };
    let refusals = actions.map(|act| act(control));
    println!("hxroot: platform control returned: {refusals:?}");
    1
}
