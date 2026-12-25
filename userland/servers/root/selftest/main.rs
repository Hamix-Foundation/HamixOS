#![no_std]
#![no_main]

extern crate alloc;

use alloc::sync::Arc;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicUsize, Ordering};

use hxproto::platform::{self, CLIENT_INTERRUPTS, CLIENT_PAGES, CLIENT_PORT_RANGES};
use hxproto::root::{Client, Error, MIN_GRANT_BITS};
use hxproto::selftest::{self, DATA_BYTES, Grant, Record};
use hxproto::transport::Listener;
use hxproto::{Bytes, Caller, Cap, ProtoError};
use hxrt::hxabi::start;
use hxrt::ipc::{Endpoint, Notification, Reply};
use hxrt::sys::abi::object::fault;
use hxrt::sys::abi::{CPtr, ObjectType};
use hxrt::sys::invoke::{tcb_read_registers, tcb_suspend};
use hxrt::thread::{self, Builder};
use hxrt::{println, space};

hxrt::main!(main);

const PASS: &str = "HXROOT-TEST: PASS";
const FAIL: &str = "HXROOT-TEST: FAIL";
const PROGRAM: &[u8] = b"bin/hxroot-test";
const SERVICE: &str = "/svc/test";
const PLATFORM: &str = "/svc/platform";
const REQUESTER: u16 = 8;
const FIRST_PORT: u16 = 0xe000;
const EXTRA_SLOTS: usize = 64;
const LINK_BASE: usize = 0x20_0000;

unsafe extern "C" {
    static __ehdr_start: u8;
}
const LEAF_SLOTS: usize = 1 << 12;
const QUOTA: u64 = 64 << 20;
const CRASH_ADDRESS: usize = 0x10;
const THREADS: usize = 4;
const INCREMENTS: usize = 10_000;
const HEAP_BYTES: usize = 1 << 20;
static RELOCATED: [&str; 3] = ["alpha", "beta", "gamma"];

macro_rules! check {
    ($cond:expr, $($arg:tt)*) => {
        if !$cond {
            println!("  check failed: {}", format_args!($($arg)*));
            return Err(());
        }
    };
}

type Outcome = Result<(), ()>;

fn main() -> i32 {
    let args: Vec<&[u8]> = hxrt::args().collect();
    match args.get(1..) {
        Some([b"exit", code]) => parse(code),
        Some([b"crash"]) => crash(),
        Some([b"hoard"]) => verdict(hoard()),
        Some([b"serve"]) => verdict(serve()),
        Some([b"client", id]) => verdict(client(id)),
        Some([]) => match run(&args) {
            Ok(()) => {
                println!("{PASS}");
                0
            }
            Err(()) => {
                println!("{FAIL}");
                1
            }
        },
        _ => 2,
    }
}

fn verdict(outcome: Outcome) -> i32 {
    match outcome {
        Ok(()) => 0,
        Err(()) => 1,
    }
}

fn parse(code: &[u8]) -> i32 {
    core::str::from_utf8(code)
        .ok()
        .and_then(|c| c.parse().ok())
        .unwrap_or(-1)
}

fn crash() -> i32 {
    unsafe { core::ptr::write_volatile(core::ptr::without_provenance_mut::<usize>(CRASH_ADDRESS), 1) };
    3
}

fn run(args: &[&[u8]]) -> Outcome {
    println!(
        "hxroot-test: {} cpu(s), {} free slots",
        space::cpus(),
        space::free_slots()
    );
    check!(hxrt::boot_info().is_none(), "a child sees BootInfo");
    let Some(si) = hxrt::start_info() else {
        println!("  no start block");
        return Err(());
    };
    check!(args == [PROGRAM], "arguments {args:?}");
    check!(hxrt::names().next().is_none(), "a namespace nobody asked for");
    check!(si.counter_frequency != 0, "counter frequency");
    layout(si)?;
    heap()?;
    threads()?;
    relocations()?;
    slots()?;
    protection()?;
    memory(Endpoint(si.parent))?;
    Ok(())
}

fn layout(si: &start::StartInfo) -> Outcome {
    let base = (&raw const __ehdr_start) as usize;
    let stack = (&raw const base) as usize;
    check!(base != LINK_BASE, "image left at its link address {base:#x}");
    check!(base.is_multiple_of(4096) && base >= LINK_BASE, "image at {base:#x}");
    check!(
        base < si.user_top / 4,
        "image at {base:#x} above a quarter of {:#x}",
        si.user_top
    );
    check!(stack > base && stack < si.user_top / 2, "stack at {stack:#x}");
    check!(si.seed != [0; start::SEED_BYTES], "no seed in the start block");
    check!(
        hxrt::random::strength() == hxrt::random::Strength::Seeded,
        "the runtime ignored the seed"
    );
    let draws: Vec<u64> = (0..4).map(|_| hxrt::random::u64()).collect();
    check!(draws.windows(2).all(|w| w[0] != w[1]), "random draws {draws:x?}");
    let heap = Vec::<u8>::with_capacity(HEAP_BYTES);
    let at = heap.as_ptr() as usize;
    let window = si.user_top / 2..si.user_top / 2 + si.user_top / 4;
    check!(window.contains(&at), "heap block at {at:#x} outside {window:#x?}");
    Ok(())
}

fn heap() -> Outcome {
    let block: Vec<u8> = (0..HEAP_BYTES).map(|i| i as u8).collect();
    check!(block.iter().enumerate().all(|(i, &b)| b == i as u8), "heap contents");
    Ok(())
}

fn threads() -> Outcome {
    let counter = Arc::new(AtomicUsize::new(0));
    let handles: Vec<_> = (0..THREADS)
        .filter_map(|_| {
            let counter = counter.clone();
            thread::spawn(move || {
                for _ in 0..INCREMENTS {
                    counter.fetch_add(1, Ordering::Relaxed);
                }
            })
            .inspect_err(|e| println!("  spawn: {e:?}"))
            .ok()
        })
        .collect();
    check!(handles.len() == THREADS, "spawned {} threads", handles.len());
    handles.into_iter().for_each(|h| h.join());
    check!(
        counter.load(Ordering::Relaxed) == THREADS * INCREMENTS,
        "counter {}",
        counter.load(Ordering::Relaxed)
    );
    Ok(())
}

fn slots() -> Outcome {
    let mut caps = Vec::with_capacity(space::free_slots() + EXTRA_SLOTS);
    let before = space::free_slots();
    for _ in 0..before + EXTRA_SLOTS {
        match Notification::new() {
            Ok(n) => caps.push(n),
            Err(e) => {
                println!("  notification {}: {e:?}", caps.len());
                return Err(());
            }
        }
    }
    check!(space::cnodes() == 2, "{} CNodes", space::cnodes());
    let Some(&high) = caps.last() else { return Err(()) };
    let Ok(probe) = high.mint(1) else { return Err(()) };
    let Ok(signaller) = thread::spawn(move || probe.signal()) else {
        return Err(());
    };
    signaller.join();
    check!(high.wait() == 1, "a thread signalled through a second-level slot");
    check!(probe.destroy().is_ok(), "destroy the probe");
    for c in caps {
        check!(c.destroy().is_ok(), "destroy {:#x}", c.0);
    }
    check!(
        space::free_slots() == before + LEAF_SLOTS - 1,
        "{} free slots after growth",
        space::free_slots()
    );
    Ok(())
}

fn relocations() -> Outcome {
    let table = core::hint::black_box(&RELOCATED);
    check!(table[1] == "beta" && table[2].len() == 5, "relocated table");
    Ok(())
}

fn faulting_write(target: usize) -> Result<(usize, usize), ()> {
    let Ok(ep) = Endpoint::new() else { return Err(()) };
    let Ok(reply) = Reply::new() else { return Err(()) };
    let handle = Builder::new()
        .fault_endpoint(ep.0)
        .spawn(move || unsafe { core::ptr::write_volatile(target as *mut usize, 0) });
    let Ok(handle) = handle else { return Err(()) };
    let msg = ep.recv(reply);
    let tcb: CPtr = handle.tcb();
    let _ = tcb_suspend(tcb);
    core::mem::forget(handle);
    Ok((msg.label(), msg.mr[fault::VM_ADDR]))
}

fn protection() -> Outcome {
    let relro = RELOCATED.as_ptr() as usize;
    let text = (protection as fn() -> Outcome as usize) & !(align_of::<usize>() - 1);
    for (what, target) in [("relro", relro), ("text", text)] {
        let (label, addr) = faulting_write(target)?;
        check!(
            label == fault::VM_FAULT && addr == target,
            "write to {what} at {target:#x}: label {label}, address {addr:#x}"
        );
    }
    let free = 7..16;
    for s in free {
        check!(
            tcb_read_registers(s, 1).is_err(),
            "slot {s} is not empty in a child CSpace"
        );
    }
    Ok(())
}

fn memory(parent: Endpoint) -> Outcome {
    let Ok(root) = Client::connect(parent) else {
        println!("  cannot connect to hxroot");
        return Err(());
    };
    let Ok(before) = root.usage() else { return Err(()) };
    check!(before.limit == QUOTA && before.used > 0, "usage {before:?}");
    check!(
        root.memory(MIN_GRANT_BITS - 1) == Err(Error::BadSize),
        "grant below a page"
    );
    check!(root.memory(40) == Err(Error::BadSize), "huge grant");
    check!(root.memory(29) == Err(Error::Quota), "grant over the quota");
    let Ok(Cap::Slot(untyped)) = root.memory(MIN_GRANT_BITS + 1) else {
        println!("  no grant");
        return Err(());
    };
    let Ok(after) = root.usage() else { return Err(()) };
    check!(
        after.used == before.used + (1 << (MIN_GRANT_BITS + 1)),
        "usage after a grant {after:?}"
    );
    let Ok(slot) = space::alloc_slot() else { return Err(()) };
    let made = space::retype(untyped, ObjectType::SmallFrame, 0, slot);
    check!(made.is_ok(), "retype from granted memory {made:?}");
    let Ok(more) = space::alloc_slot() else { return Err(()) };
    let made = space::retype(untyped, ObjectType::SmallFrame, 0, more);
    check!(made.is_ok(), "second page from granted memory {made:?}");
    let Ok(third) = space::alloc_slot() else { return Err(()) };
    let full = space::retype(untyped, ObjectType::SmallFrame, 0, third);
    check!(full.is_err(), "granted memory is larger than asked");
    Ok(())
}

struct Echo {
    stopped: bool,
}

impl selftest::Server for Echo {
    fn add(&mut self, _: &Caller, a: u32, b: u32) -> Result<u32, selftest::Error> {
        a.checked_add(b).ok_or(selftest::Error::Overflow)
    }

    fn negate(&mut self, _: &Caller, _: i64) -> Result<i64, selftest::Error> {
        Err(selftest::Error::Denied)
    }

    fn reverse(&mut self, _: &Caller, _: Bytes<DATA_BYTES>) -> Result<Bytes<DATA_BYTES>, selftest::Error> {
        Err(selftest::Error::Denied)
    }

    fn whoami(&mut self, caller: &Caller) -> Result<usize, selftest::Error> {
        Ok(caller.badge)
    }

    fn give(&mut self, _: &Caller, _: Cap) -> Result<Option<usize>, selftest::Error> {
        Err(selftest::Error::Denied)
    }

    fn take(&mut self, _: &Caller) -> Result<Cap, selftest::Error> {
        Err(selftest::Error::Denied)
    }

    fn mix(
        &mut self,
        _: &Caller,
        _: [u8; 4],
        _: bool,
        _: Option<i8>,
    ) -> Result<(u16, bool, Option<i8>), selftest::Error> {
        Err(selftest::Error::Denied)
    }

    fn stop(&mut self, _: &Caller) -> Result<(), selftest::Error> {
        self.stopped = true;
        Ok(())
    }

    fn inspect(&mut self, _: &Caller, _: Record) -> Result<Record, selftest::Error> {
        Err(selftest::Error::Denied)
    }

    fn grant(&mut self, _: &Caller, _: Grant) -> Result<(u8, Option<usize>), selftest::Error> {
        Err(selftest::Error::Denied)
    }

    fn trio(
        &mut self,
        _: &Caller,
        _: Cap,
        _: Cap,
        _: Cap,
    ) -> Result<(Option<usize>, Option<usize>, Option<usize>), selftest::Error> {
        Err(selftest::Error::Denied)
    }

    fn deal(&mut self, _: &Caller) -> Result<(Cap, Cap, Cap), selftest::Error> {
        Err(selftest::Error::Denied)
    }

    fn later(&mut self, _: &Caller, _: u32) -> Result<u32, selftest::Error> {
        Err(selftest::Error::Denied)
    }

    fn waiting(&mut self, _: &Caller) -> Result<u32, selftest::Error> {
        Ok(0)
    }

    fn release(&mut self, _: &Caller) -> Result<u32, selftest::Error> {
        Ok(0)
    }

    fn abandon(&mut self, _: &Caller) -> Result<u32, selftest::Error> {
        Ok(0)
    }
}

fn granted<T>(
    limit: usize,
    mut ask: impl FnMut(usize) -> Result<T, platform::Error>,
) -> (usize, Option<platform::Error>) {
    let refused = (0..=limit).find_map(|i| ask(i).err().map(|e| (i, Some(e))));
    refused.unwrap_or((limit + 1, None))
}

fn hoard() -> Outcome {
    let connected = hxrt::lookup(PLATFORM).map(|cap| platform::Client::connect(Endpoint(cap)));
    let Some(Ok(platform)) = connected else {
        println!("  cannot connect to {PLATFORM}");
        return Err(());
    };
    let Ok(host) = platform.pci_host() else {
        println!("  no PCI host");
        return Err(());
    };
    let pages = granted(CLIENT_PAGES, |i| platform.device_page(host.ecam + (i << 12) as u64));
    check!(
        pages == (CLIENT_PAGES, Some(platform::Error::Quota)),
        "device pages {pages:?}"
    );
    check!(
        platform.device_page(host.ecam).is_ok(),
        "a page that was already issued"
    );
    let interrupts = granted(CLIENT_INTERRUPTS, |_| platform.msi(REQUESTER));
    check!(
        matches!(
            interrupts,
            (CLIENT_INTERRUPTS, Some(platform::Error::Quota)) | (0, Some(platform::Error::Unsupported))
        ),
        "interrupts {interrupts:?}"
    );
    let ports = granted(CLIENT_PORT_RANGES, |i| {
        platform.io_ports(FIRST_PORT + i as u16, FIRST_PORT + i as u16)
    });
    check!(
        matches!(
            ports,
            (CLIENT_PORT_RANGES, Some(platform::Error::Quota)) | (0, Some(platform::Error::Unsupported))
        ),
        "port ranges {ports:?}"
    );
    println!(
        "hxroot-test: hoarder got {} pages, {} interrupts, {} port ranges",
        pages.0, interrupts.0, ports.0
    );
    Ok(())
}

fn single_name() -> Result<CPtr, ()> {
    let names: Vec<(&[u8], CPtr)> = hxrt::names().collect();
    check!(names.len() == 1, "namespace {names:?}");
    check!(hxrt::lookup("/svc/none").is_none(), "an unknown name resolves");
    match hxrt::lookup(SERVICE) {
        Some(cap) if names[0] == (SERVICE.as_bytes(), cap) => Ok(cap),
        found => {
            println!("  check failed: {SERVICE} resolves to {found:?}");
            Err(())
        }
    }
}

fn serve() -> Outcome {
    let endpoint = Endpoint(single_name()?);
    let Ok(mut listener) = Listener::new(endpoint) else {
        println!("  cannot listen on {SERVICE}");
        return Err(());
    };
    let mut service = selftest::Service(Echo { stopped: false });
    listener.serve(&mut service, |s| s.0.stopped);
    Ok(())
}

fn client(id: &[u8]) -> Outcome {
    let id = usize::try_from(parse(id)).map_err(|_| ())?;
    let endpoint = Endpoint(single_name()?);
    let Ok(echo) = selftest::Client::connect(endpoint) else {
        println!("  cannot connect to {SERVICE}");
        return Err(());
    };
    check!(echo.whoami() == Ok(id), "badge {:?}, expected {id}", echo.whoami());
    check!(echo.add(2, 3) == Ok(5), "call through the namespace");
    check!(echo.stop() == Ok(()), "stop the provider");
    let gone = Err(selftest::Error::Protocol(ProtoError::Transport));
    let after = echo.whoami();
    check!(after == gone, "call after the provider stopped: {after:?}");
    let again = echo.whoami();
    check!(again == gone, "call through a revoked name: {again:?}");
    Ok(())
}
