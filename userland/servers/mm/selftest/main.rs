#![no_std]
#![no_main]

extern crate alloc;

use hxproto::Cap;
use hxproto::mm::{Client, Error, MAX_PAGES_PER_CALL, PROT_EXEC, PROT_READ, PROT_WRITE};
use hxrt::ipc::{Endpoint, Reply};
use hxrt::space::{self, PAGE_SIZE};
use hxrt::sys::abi::CPtr;
use hxrt::sys::abi::object::fault;
use hxrt::sys::invoke::tcb_suspend;
use hxrt::thread::Builder;
use hxrt::{println, sys};

hxrt::main!(main);

const PASS: &str = "HXMM-TEST: PASS";
const FAIL: &str = "HXMM-TEST: FAIL";
const SERVICE: &str = "/svc/mm";
const MIB: usize = 1 << 20;
const LIMIT: usize = 12 * MIB;
const PAGES: usize = 16;
const ROUNDS: usize = 200;
const ROUND_PAGES: usize = 8;
const RECLAIM: usize = 10 * MIB;
const RECLAIM_SECONDS: u64 = 60;
const RW: u8 = PROT_READ | PROT_WRITE;
const NONE: u8 = 0;

static IMAGE_PAGE: [u8; PAGE_SIZE] = [7; PAGE_SIZE];

type Outcome = Result<(), ()>;
type Step = (&'static str, fn(&Client) -> Outcome);

macro_rules! check {
    ($cond:expr, $($arg:tt)*) => {
        if !$cond {
            println!("  check failed: {}", format_args!($($arg)*));
            return Err(());
        }
    };
}

fn main() -> i32 {
    let Some(ep) = hxrt::lookup(SERVICE) else {
        println!("hxmm-test: no {SERVICE}");
        return 1;
    };
    let Ok(mm) = Client::connect(Endpoint(ep)) else {
        println!("hxmm-test: cannot connect");
        return 1;
    };
    match hxrt::args().nth(1) {
        Some(b"die") => die(&mm),
        None => full(&mm),
        Some(_) => {
            println!("hxmm-test: unknown mode");
            1
        }
    }
}

fn die(mm: &Client) -> i32 {
    let mapped = space::reserve(RECLAIM)
        .ok()
        .filter(|_| mm.attach(Cap::Slot(space::vspace())).is_ok())
        .filter(|&va| mm.map(va, RECLAIM / PAGE_SIZE, RW).is_ok());
    match mapped {
        Some(va) => {
            touch(va, RECLAIM);
            0
        }
        None => 1,
    }
}

fn full(mm: &Client) -> i32 {
    let steps: [Step; 8] = [
        ("attach", attach),
        ("map", map),
        ("refusals", refusals),
        ("protection", protection),
        ("reuse", reuse),
        ("quota", quota),
        ("rounds", rounds),
        ("reclaim", reclaim),
    ];
    for (name, step) in steps {
        println!("hxmm-test: {name}");
        if step(mm).is_err() {
            println!("{FAIL}");
            return 1;
        }
    }
    println!("{PASS}");
    0
}

fn page(va: usize, k: usize) -> *mut usize {
    (va + k * PAGE_SIZE) as *mut usize
}

fn touch(va: usize, bytes: usize) {
    for k in 0..bytes / PAGE_SIZE {
        unsafe { page(va, k).write_volatile(k) };
    }
}

fn is_zero(va: usize, pages: usize) -> bool {
    (0..pages).all(|k| {
        let words = unsafe { core::slice::from_raw_parts(page(va, k), PAGE_SIZE / size_of::<usize>()) };
        words.iter().all(|&w| w == 0)
    })
}

fn pattern(va: usize, pages: usize) {
    for k in 0..pages {
        unsafe { page(va, k).write_volatile(0xa5a5 ^ k) };
    }
}

fn has_pattern(va: usize, pages: usize) -> bool {
    (0..pages).all(|k| unsafe { page(va, k).read_volatile() } == 0xa5a5 ^ k)
}

fn used(mm: &Client) -> usize {
    mm.usage().map_or(usize::MAX, |u| u.used as usize)
}

fn region(bytes: usize) -> Result<usize, ()> {
    space::reserve(bytes).map_err(|e| println!("  cannot reserve {bytes} bytes: {e:?}"))
}

fn attach(mm: &Client) -> Outcome {
    check!(
        mm.map(0x1000_0000, 1, RW) == Err(Error::NotAttached),
        "map before attach"
    );
    check!(mm.usage() == Err(Error::NotAttached), "usage before attach");
    check!(mm.attach(Cap::Slot(space::vspace())) == Ok(()), "attach");
    check!(
        mm.attach(Cap::Slot(space::vspace())) == Err(Error::Attached),
        "attached twice"
    );
    let usage = mm.usage();
    check!(
        usage.is_ok_and(|u| u.limit == LIMIT as u64 && u.used == 0),
        "usage {usage:?}"
    );
    Ok(())
}

fn map(mm: &Client) -> Outcome {
    let va = region(PAGES * PAGE_SIZE)?;
    check!(mm.map(va, PAGES, RW) == Ok(()), "map {PAGES} pages");
    check!(is_zero(va, PAGES), "fresh memory is not zero");
    pattern(va, PAGES);
    check!(has_pattern(va, PAGES), "pattern lost");
    check!(used(mm) >= PAGES * PAGE_SIZE, "usage {}", used(mm));
    check!(mm.unmap(va, PAGES) == Ok(()), "unmap");
    Ok(())
}

fn refusals(mm: &Client) -> Outcome {
    let va = region((PAGES + 1) * PAGE_SIZE)?;
    check!(mm.map(va, PAGES, RW) == Ok(()), "map");
    pattern(va, PAGES);
    let before = used(mm);
    let next = va + PAGES * PAGE_SIZE;
    let image = IMAGE_PAGE.as_ptr() as usize;
    let refused = [
        ("overlap", mm.map(va + PAGE_SIZE, 2, RW), Error::Mapped),
        ("unaligned", mm.map(va + 1, 1, RW), Error::BadRange),
        ("empty", mm.map(next, 0, RW), Error::BadRange),
        ("too long", mm.map(next, MAX_PAGES_PER_CALL + 1, RW), Error::BadRange),
        (
            "past the top",
            mm.map(usize::MAX & !(PAGE_SIZE - 1), 1, RW),
            Error::BadRange,
        ),
        (
            "write and execute",
            mm.map(next, 1, PROT_WRITE | PROT_EXEC),
            Error::BadProtection,
        ),
        ("no access", mm.map(next, 1, NONE), Error::BadProtection),
        ("unknown bits", mm.map(next, 1, 8), Error::BadProtection),
        (
            "over own memory",
            mm.map((image & !(PAGE_SIZE - 1)) + PAGE_SIZE, 1, RW),
            Error::Mapped,
        ),
        (
            "unmap a hole",
            mm.unmap(va + (PAGES - 1) * PAGE_SIZE, 2),
            Error::NotMapped,
        ),
        ("protect a hole", mm.protect(va, PAGES + 1, PROT_READ), Error::NotMapped),
        (
            "protect write and execute",
            mm.protect(va, 1, PROT_WRITE | PROT_EXEC),
            Error::BadProtection,
        ),
    ];
    for (what, got, expected) in refused {
        check!(got == Err(expected), "{what}: {got:?}");
    }
    check!(has_pattern(va, PAGES), "a refused call changed the memory");
    check!(
        used(mm) == before,
        "a refused call changed the usage: {before} -> {}",
        used(mm)
    );
    check!(IMAGE_PAGE[PAGE_SIZE - 1] == 7, "own memory was replaced");
    check!(mm.unmap(va, PAGES) == Ok(()), "unmap");
    Ok(())
}

fn faulting_access(target: usize, write: bool) -> Result<(usize, usize), ()> {
    let (Ok(ep), Ok(reply)) = (Endpoint::new(), Reply::new()) else {
        return Err(());
    };
    let handle = Builder::new().fault_endpoint(ep.0).spawn(move || unsafe {
        if write {
            core::ptr::write_volatile(target as *mut usize, 0);
        } else {
            core::ptr::read_volatile(target as *const usize);
        }
    });
    let Ok(handle) = handle else { return Err(()) };
    let msg = ep.recv(reply);
    let tcb: CPtr = handle.tcb();
    let _ = tcb_suspend(tcb);
    core::mem::forget(handle);
    Ok((msg.label(), msg.mr[fault::VM_ADDR]))
}

fn expect_fault(target: usize, write: bool) -> Outcome {
    let (label, addr) = faulting_access(target, write)?;
    check!(
        label == fault::VM_FAULT && addr == target,
        "{} at {target:#x}: label {label}, address {addr:#x}",
        if write { "write" } else { "read" }
    );
    Ok(())
}

fn protection(mm: &Client) -> Outcome {
    let va = region(PAGES * PAGE_SIZE)?;
    check!(mm.map(va, PAGES, RW) == Ok(()), "map");
    pattern(va, PAGES);
    check!(mm.protect(va, PAGES, PROT_READ) == Ok(()), "protect read-only");
    check!(has_pattern(va, PAGES), "read-only memory lost its data");
    expect_fault(va + 3 * PAGE_SIZE, true)?;
    check!(mm.protect(va, PAGES, NONE) == Ok(()), "protect none");
    expect_fault(va + 5 * PAGE_SIZE, false)?;
    check!(mm.protect(va, PAGES, RW) == Ok(()), "protect read-write");
    check!(has_pattern(va, PAGES), "data lost across protection changes");
    pattern(va, PAGES);
    check!(
        mm.protect(va, 2, PROT_READ | PROT_EXEC) == Ok(()),
        "protect read-execute"
    );
    check!(mm.unmap(va, PAGES) == Ok(()), "unmap");
    check!(mm.map(va, 1, PROT_READ | PROT_EXEC) == Ok(()), "map read-execute");
    check!(is_zero(va, 1), "read-execute memory is not zero");
    check!(mm.unmap(va, 1) == Ok(()), "unmap read-execute");
    Ok(())
}

fn reuse(mm: &Client) -> Outcome {
    let va = region(PAGES * PAGE_SIZE)?;
    check!(mm.map(va, PAGES, RW) == Ok(()), "map");
    pattern(va, PAGES);
    check!(mm.unmap(va, PAGES) == Ok(()), "unmap");
    check!(mm.map(va, PAGES, RW) == Ok(()), "map again");
    check!(is_zero(va, PAGES), "reused memory kept old data");
    check!(mm.unmap(va, PAGES) == Ok(()), "unmap");
    Ok(())
}

fn quota(mm: &Client) -> Outcome {
    let pages = LIMIT / PAGE_SIZE + 1;
    let va = region(pages * PAGE_SIZE)?;
    let before = used(mm);
    check!(mm.map(va, pages, RW) == Err(Error::Quota), "map over the quota");
    check!(used(mm) == before, "a refused map was charged");
    Ok(())
}

fn rounds(mm: &Client) -> Outcome {
    let va = region(ROUND_PAGES * PAGE_SIZE)?;
    let mut baseline = 0;
    for round in 0..ROUNDS {
        check!(mm.map(va, ROUND_PAGES, RW) == Ok(()), "round {round}: map");
        check!(round > 0 || is_zero(va, ROUND_PAGES), "round {round}: not zero");
        pattern(va, ROUND_PAGES);
        check!(mm.unmap(va, ROUND_PAGES) == Ok(()), "round {round}: unmap");
        if round == 0 {
            baseline = used(mm);
        }
    }
    check!(used(mm) == baseline, "usage grew: {baseline} -> {}", used(mm));
    Ok(())
}

fn reclaim(mm: &Client) -> Outcome {
    let va = region(RECLAIM)?;
    let frequency = hxrt::start_info().map_or(0, |si| si.counter_frequency as u64);
    let deadline = sys::counter() + RECLAIM_SECONDS * frequency;
    loop {
        match mm.map(va, RECLAIM / PAGE_SIZE, RW) {
            Ok(()) => break,
            Err(Error::NoMemory) if sys::counter() < deadline => sys::yield_now(),
            Err(e) => {
                println!("  memory of the exited client was not reclaimed: {e:?}");
                return Err(());
            }
        }
    }
    check!(is_zero(va, RECLAIM / PAGE_SIZE), "reclaimed memory is not zero");
    touch(va, RECLAIM);
    check!(mm.unmap(va, RECLAIM / PAGE_SIZE) == Ok(()), "unmap");
    check!(mm.detach() == Ok(()), "detach");
    check!(mm.detach() == Err(Error::NotAttached), "detached twice");
    check!(mm.usage() == Err(Error::NotAttached), "usage after detach");
    check!(mm.attach(Cap::Slot(space::vspace())) == Ok(()), "attach after detach");
    check!(used(mm) == 0, "a new attachment inherited usage");
    check!(mm.detach() == Ok(()), "last detach");
    Ok(())
}
