#![no_std]
#![no_main]
#![feature(thread_local)]

extern crate alloc;

use alloc::boxed::Box;
use alloc::sync::Arc;
use alloc::vec;
use alloc::vec::Vec;
use core::alloc::Layout;
use core::cell::Cell;
use core::hint::black_box;
use core::sync::atomic::{AtomicUsize, Ordering};

use hxrt::ipc::{Endpoint, Msg, Notification, Reply};
use hxrt::space::{self, PAGE_SIZE};
use hxrt::sync::Mutex;
use hxrt::sys::abi::message::receive_window as window;
use hxrt::sys::abi::object::fault;
use hxrt::sys::abi::{CPtr, Error, MessageInfo, Rights};
use hxrt::sys::invoke::{platform_control_power_off, platform_control_reset};
use hxrt::thread::{self, Builder};
use hxrt::time::{self, Date};
use hxrt::{println, random, sys};

hxrt::main!(main);

const PASS: &str = "HXRT-TEST: PASS";
const FAIL: &str = "HXRT-TEST: FAIL";
const STOP: &str = "hxrt-test: platform stop";

macro_rules! check {
    ($cond:expr, $($arg:tt)*) => {
        if !$cond {
            println!("  check failed: {}", format_args!($($arg)*));
            fail();
        }
    };
}

fn fail() -> ! {
    println!("{FAIL}");
    hxrt::abort()
}

fn ok<T>(r: Result<T, Error>, what: &str) -> T {
    r.unwrap_or_else(|e| {
        println!("  {what}: {e:?}");
        fail()
    })
}

fn run(name: &str, test: fn()) {
    println!("hxrt-test: {name}");
    test();
}

const FRAGMENTS: usize = 2000;
const RESEED_BYTES: usize = 256 * 1024;

fn main() -> i32 {
    println!(
        "hxrt-test: {} cpu(s), {} free slots",
        space::cpus(),
        space::free_slots()
    );
    run("relocations", relocations);
    run("thread local storage", thread_local_storage);
    run("random reseeding", random_reseeding);
    run("heap", heap);
    run("heap alignment", heap_alignment);
    run("large heap", large_heap);
    run("resize in place", resize_in_place);
    run("threads", threads);
    run("detached threads", detached_threads);
    run("mutex", mutex);
    run("heap threads", heap_threads);
    run("ipc", ipc);
    run("notifications", notifications);
    run("slot growth", slot_growth);
    run("receive window", receive_window);
    run("debug strings", debug_strings);
    run("floating point", floating_point);
    run("stack guard", stack_guard);
    run("thread reuse", thread_reuse);
    run("address space reuse", address_space_reuse);
    run("fragmented address space", fragmented_address_space);
    run("calendar", calendar);
    run("sleep", sleep);
    println!("{PASS}");
    stop()
}

fn stop() -> ! {
    let Some(bi) = hxrt::boot_info() else { fail() };
    println!("{STOP}");
    let power = platform_control_power_off(bi.platform_control);
    let reset = platform_control_reset(bi.platform_control);
    println!("  platform control returned: power off {power:?}, reset {reset:?}");
    fail()
}

fn double(x: usize) -> usize {
    x * 2
}

fn triple(x: usize) -> usize {
    x * 3
}

static NAMES: [&str; 3] = ["alpha", "beta", "gamma"];
static OPERATIONS: [fn(usize) -> usize; 2] = [double, triple];

fn relocations() {
    let name = NAMES[black_box(1)];
    check!(name == "beta", "relocated string table gives {name:?}");
    let op = OPERATIONS[black_box(1)];
    check!(op(14) == 42, "relocated function table gives {}", op(14));
    check!(
        NAMES.iter().map(|s| s.len()).sum::<usize>() == 14,
        "string lengths through relocated pointers"
    );
}

#[repr(C, align(64))]
struct Aligned(Cell<u64>);

#[thread_local]
static INITIALISED: Cell<u64> = Cell::new(0x1234_5678_9abc_def0);
#[thread_local]
static ZEROED: [Cell<u64>; 16] = [const { Cell::new(0) }; 16];
#[thread_local]
static ALIGNED: Aligned = Aligned(Cell::new(77));

struct TlsView {
    initialised: u64,
    zeroed: bool,
    aligned: u64,
    address: usize,
}

fn tls_view() -> TlsView {
    TlsView {
        initialised: INITIALISED.get(),
        zeroed: ZEROED.iter().all(|c| c.get() == 0),
        aligned: ALIGNED.0.get(),
        address: &ALIGNED as *const Aligned as usize,
    }
}

fn check_fresh(v: &TlsView, who: &str) {
    check!(
        v.initialised == 0x1234_5678_9abc_def0,
        "{who}: .tdata value {:#x}",
        v.initialised
    );
    check!(v.zeroed, "{who}: .tbss is not zero");
    check!(v.aligned == 77, "{who}: aligned value {}", v.aligned);
    check!(v.address.is_multiple_of(64), "{who}: aligned TLS at {:#x}", v.address);
}

fn thread_local_storage() {
    let main = tls_view();
    check_fresh(&main, "main thread");
    INITIALISED.set(1);
    ZEROED[3].set(9);
    ALIGNED.0.set(5);
    let handles: Vec<_> = (0..4)
        .map(|i| {
            ok(
                thread::spawn(move || {
                    let fresh = tls_view();
                    INITIALISED.set(100 + i);
                    for _ in 0..100 {
                        sys::yield_now();
                    }
                    (fresh, INITIALISED.get())
                }),
                "spawn",
            )
        })
        .collect();
    for (i, h) in handles.into_iter().enumerate() {
        let (fresh, later) = h.join();
        check_fresh(&fresh, "child thread");
        check!(fresh.address != main.address, "thread {i} shares TLS with main");
        check!(later == 100 + i as u64, "thread {i} TLS changed to {later}");
    }
    check!(INITIALISED.get() == 1, "main TLS overwritten: {}", INITIALISED.get());
    check!(ZEROED[3].get() == 9 && ALIGNED.0.get() == 5, "main TLS overwritten");
    INITIALISED.set(0x1234_5678_9abc_def0);
    ZEROED[3].set(0);
    ALIGNED.0.set(77);
}

fn pattern(seed: usize, i: usize) -> u8 {
    (seed.wrapping_mul(31) ^ i.wrapping_mul(7)) as u8
}

fn random_reseeding() {
    let hardware = hxrt::cpu::random_words::<2>();
    check!(
        hardware.is_none_or(|[first, second]| first != second),
        "the cpu repeats random words"
    );
    check!(
        random::reseed() == hardware.is_some(),
        "reseeding ignores the cpu generator"
    );
    let before = random::reseeds();
    let mut output = vec![0u8; RESEED_BYTES];
    random::fill(&mut output);
    let automatic = random::reseeds() - before;
    check!(automatic >= 1, "no reseeding within {RESEED_BYTES} bytes");
    let ones: u32 = output.iter().map(|b| b.count_ones()).sum();
    let expected = RESEED_BYTES as u32 * u8::BITS / 2;
    check!(
        ones.abs_diff(expected) < expected / 100,
        "{ones} ones, expected {expected}"
    );
    println!(
        "  cpu generator {}, {automatic} automatic reseeds",
        if hardware.is_some() { "present" } else { "absent" }
    );
}

fn fragmented_address_space() {
    let mut ranges: Vec<usize> = Vec::with_capacity(FRAGMENTS);
    for _ in 0..FRAGMENTS {
        let Ok(at) = space::reserve(PAGE_SIZE) else {
            println!("  no address space after {} ranges", ranges.len());
            fail()
        };
        ranges.push(at);
    }
    let span = (
        ranges.iter().copied().min().unwrap_or(0),
        ranges.iter().copied().max().unwrap_or(0),
    );
    let halves = [0, 1].map(|odd| ranges.iter().copied().skip(odd).step_by(2));
    for at in halves.into_iter().flatten() {
        space::release(at, PAGE_SIZE);
    }
    let whole = FRAGMENTS / 2 * PAGE_SIZE;
    match space::reserve(whole) {
        Ok(at) => {
            check!(
                at >= span.0 && at + whole <= span.1 + PAGE_SIZE,
                "released fragments are lost: {at:#x} outside {span:#x?}"
            );
            space::release(at, whole);
        }
        Err(e) => {
            println!("  reserve after releasing fragments: {e:?}");
            fail()
        }
    }
}

fn heap() {
    let v: Vec<u32> = (0..100_000).collect();
    let sum: u64 = v.iter().map(|&x| x as u64).sum();
    check!(sum == 4_999_950_000, "vector sum {sum}");
    let mut boxes: Vec<Box<[u8]>> = Vec::new();
    for size in (1..5000).step_by(37) {
        let b: Box<[u8]> = (0..size).map(|i| pattern(size, i)).collect();
        boxes.push(b);
    }
    for b in &boxes {
        let size = b.len();
        check!(
            b.iter().enumerate().all(|(i, &x)| x == pattern(size, i)),
            "box of {size} bytes was overwritten"
        );
    }
    drop(boxes);
    let top = hxrt::heap_usage().top;
    for _ in 0..10_000 {
        drop(black_box(Box::new([0u8; 100])));
    }
    check!(
        hxrt::heap_usage().top == top,
        "freed small blocks are not reused: the heap grew"
    );
    let big = black_box(Vec::<u8>::with_capacity(64 * 1024));
    let at = big.as_ptr() as usize;
    drop(big);
    let big = black_box(Vec::<u8>::with_capacity(64 * 1024));
    check!(big.as_ptr() as usize == at, "freed page run not reused");
}

fn heap_alignment() {
    for shift in 0..15 {
        let align = 1usize << shift;
        for size in [1, align, align + 1, 3 * align] {
            let layout = ok(
                Layout::from_size_align(size, align).map_err(|_| Error::InvalidArgument),
                "layout",
            );
            let p = unsafe { alloc::alloc::alloc(layout) };
            check!(!p.is_null(), "allocation of {size} bytes aligned to {align} failed");
            check!((p as usize).is_multiple_of(align), "{p:p} is not aligned to {align}");
            unsafe {
                core::ptr::write_bytes(p, 0xa5, size);
                alloc::alloc::dealloc(p, layout);
            }
        }
    }
}

fn large_heap() {
    let slots = space::free_slots();
    let size = 12 << 20;
    let mut v = alloc::vec![0u8; size];
    for (i, b) in v.iter_mut().enumerate().step_by(PAGE_SIZE) {
        *b = pattern(size, i);
    }
    check!(
        v.iter()
            .enumerate()
            .step_by(PAGE_SIZE)
            .all(|(i, &b)| b == pattern(size, i)),
        "large allocation was overwritten"
    );
    let used = slots - space::free_slots();
    check!(used < 64, "12 MiB of heap took {used} slots");
    drop(v);
    let mapped = hxrt::heap_usage().mapped;
    for _ in 0..20 {
        drop(black_box(alloc::vec![1u8; size]));
    }
    check!(
        hxrt::heap_usage().mapped == mapped,
        "repeated large allocations grew the heap"
    );
}

fn threads() {
    let cpus = space::cpus();
    let handles: Vec<_> = (0..cpus * 2)
        .map(|i| {
            let data: Vec<usize> = (0..1000).map(|x| x * i).collect();
            ok(
                Builder::new().cpu(i % cpus).spawn(move || data.iter().sum::<usize>()),
                "spawn",
            )
        })
        .collect();
    for (i, h) in handles.into_iter().enumerate() {
        let sum = h.join();
        check!(sum == 499_500 * i, "thread {i} returned {sum}");
    }
}

fn detached_threads() {
    let done = Arc::new(AtomicUsize::new(0));
    for _ in 0..4 {
        let done = done.clone();
        drop(ok(
            thread::spawn(move || {
                done.fetch_add(1, Ordering::AcqRel);
            }),
            "spawn",
        ));
    }
    while done.load(Ordering::Acquire) != 4 {
        sys::yield_now();
    }
    let h = ok(thread::spawn(|| 5), "spawn after detached threads");
    check!(h.join() == 5, "thread after detached threads");
}

fn mutex() {
    const THREADS: usize = 4;
    const ROUNDS: usize = 20_000;
    let shared = Arc::new(ok(Mutex::new((0u64, Vec::new())), "mutex"));
    let handles: Vec<_> = (0..THREADS)
        .map(|i| {
            let shared = shared.clone();
            ok(
                thread::spawn(move || {
                    for r in 0..ROUNDS {
                        let mut g = shared.lock();
                        g.0 += 1;
                        if r % 100 == 0 {
                            g.1.push(i);
                        }
                    }
                }),
                "spawn",
            )
        })
        .collect();
    handles.into_iter().for_each(|h| h.join());
    let g = shared.lock();
    check!(g.0 == (THREADS * ROUNDS) as u64, "counter {} after racing", g.0);
    check!(g.1.len() == THREADS * ROUNDS / 100, "vector length {}", g.1.len());
    check!(shared.try_lock().is_none(), "try_lock succeeded on a held mutex");
}

fn heap_threads() {
    const THREADS: usize = 4;
    const ROUNDS: usize = 20_000;
    const HELD: usize = 32;
    let passed: Arc<Mutex<Vec<Vec<u8>>>> = Arc::new(ok(Mutex::new(Vec::new()), "mutex"));
    let started = hxrt::time::monotonic_ns();
    let handles: Vec<_> = (0..THREADS)
        .map(|t| {
            let passed = passed.clone();
            ok(
                thread::spawn(move || {
                    let mut held: Vec<Vec<u8>> = (0..HELD).map(|_| Vec::new()).collect();
                    for r in 0..ROUNDS {
                        let size = 1 + (r * 37 + t * 101) % 700;
                        let fresh = alloc::vec![(r ^ t) as u8; size];
                        let old = core::mem::replace(&mut held[r % HELD], fresh);
                        check!(
                            old.iter().all(|&b| b == old[0]),
                            "thread {t}: a block was shared with another thread"
                        );
                        if r % 64 == 0 {
                            passed.lock().push(old);
                        }
                    }
                }),
                "spawn",
            )
        })
        .collect();
    handles.into_iter().for_each(|h| h.join());
    let elapsed = hxrt::time::monotonic_ns() - started;
    println!(
        "hxrt-test: {} ns per allocation round with {THREADS} threads",
        elapsed / (THREADS * ROUNDS) as u64
    );
}

fn resize_in_place() {
    let mut v: Vec<u8> = Vec::with_capacity(PAGE_SIZE);
    v.resize(PAGE_SIZE, 7);
    let mut moves = 0;
    let mut at = v.as_ptr();
    for _ in 0..200 {
        v.resize(v.len() + PAGE_SIZE, 7);
        moves += usize::from(core::mem::replace(&mut at, v.as_ptr()) != v.as_ptr());
    }
    check!(moves < 8, "growing a large block moved it {moves} times");
    v.truncate(100);
    v.shrink_to_fit();
    check!(v.iter().all(|&b| b == 7), "shrinking a block lost its contents");
    let clean = alloc::vec![0u8; 3 * PAGE_SIZE];
    check!(clean.iter().all(|&b| b == 0), "zeroed allocation has old data");
}

const QUIT: usize = 0;
const DOUBLE: usize = 1;
const CALLS: usize = 1000;
const BADGE: usize = 7;

fn ipc() {
    let ep = ok(Endpoint::new(), "endpoint");
    let server = ok(
        thread::spawn(move || {
            let reply = ok(Reply::new(), "reply");
            let mut served = 0;
            let mut msg = ep.recv(reply);
            loop {
                match msg.label() {
                    DOUBLE => {
                        served += 1;
                        msg = ep.reply_recv(&Msg::new(0, &[msg.mr[0] * 2 + msg.badge]), reply);
                    }
                    _ => {
                        reply.send(&Msg::new(0, &[served]));
                        break;
                    }
                }
            }
            served
        }),
        "spawn",
    );
    let client = ok(ep.mint(Rights::ALL, BADGE), "mint");
    for i in 0..CALLS {
        let r = client.call(&Msg::new(DOUBLE, &[i]));
        check!(r.mr[0] == i * 2 + BADGE, "call {i} returned {}", r.mr[0]);
    }
    let quit = client.call(&Msg::new(QUIT, &[]));
    check!(quit.mr[0] == CALLS, "server counted {} calls", quit.mr[0]);
    let served = server.join();
    check!(served == CALLS, "server returned {served}");
    ok(client.destroy(), "destroy");
    ok(ep.destroy(), "destroy");
}

fn notifications() {
    let n = ok(Notification::new(), "notification");
    let a = ok(n.mint(1 << 3), "mint");
    let b = ok(n.mint(1 << 5), "mint");
    let waiter = ok(thread::spawn(move || n.wait()), "spawn");
    a.signal();
    let first = waiter.join();
    check!(first == 1 << 3, "waiter got badge {first:#x}");
    a.signal();
    b.signal();
    let both = n.wait();
    check!(both == (1 << 3 | 1 << 5), "merged badges {both:#x}");
    check!(n.poll() == 0, "notification still active");
    for c in [a, b, n] {
        ok(c.destroy(), "destroy");
    }
}

fn debug_strings() {
    use hxrt::sys::abi::Syscall;
    use hxrt::sys::abi::syscall::DEBUG_STRING_BYTES;
    let buf = sys::ipc_buffer();
    let marks: [usize; 120] = core::array::from_fn(|i| 0x5a00 + i);
    buf.msg = marks;
    println!("hxrt-test: a line printed in one call keeps the message intact");
    check!(buf.msg == marks, "printing changed the IPC buffer");
    let long = sys::raw_syscall(Syscall::DebugPutString as usize, DEBUG_STRING_BYTES + 1, 0, [0; 4], 0);
    check!(
        long.label() == Error::RangeError as usize,
        "an oversized string returned {}",
        long.label()
    );
    check!(buf.msg == marks, "a refused string changed the IPC buffer");
}

const WINDOW_SLOTS: usize = 3;
const FULL_DEPTH: usize = usize::BITS as usize;

#[derive(Clone, Copy)]
struct WindowCase {
    name: &'static str,
    depth: usize,
    occupied: Option<usize>,
    unwrap_first: bool,
    expect_extra: usize,
    expect_badges: usize,
}

const WINDOW_CASES: [WindowCase; 5] = [
    WindowCase {
        name: "three slots",
        depth: window(FULL_DEPTH, 3),
        occupied: None,
        unwrap_first: false,
        expect_extra: 3,
        expect_badges: 0b111,
    },
    WindowCase {
        name: "legacy single slot",
        depth: FULL_DEPTH,
        occupied: None,
        unwrap_first: false,
        expect_extra: 1,
        expect_badges: 0b001,
    },
    WindowCase {
        name: "oversized window",
        depth: window(FULL_DEPTH, 4),
        occupied: None,
        unwrap_first: false,
        expect_extra: 0,
        expect_badges: 0,
    },
    WindowCase {
        name: "second slot occupied",
        depth: window(FULL_DEPTH, 3),
        occupied: Some(1),
        unwrap_first: false,
        expect_extra: 1,
        expect_badges: 0b001,
    },
    WindowCase {
        name: "unwrapped badge takes no slot",
        depth: window(FULL_DEPTH, 2),
        occupied: None,
        unwrap_first: true,
        expect_extra: 3,
        expect_badges: 0b110,
    },
];

fn receive_window() {
    let ep = ok(Endpoint::new(), "endpoint");
    let target = ok(Notification::new(), "notification");
    let badged: Vec<Notification> = (0..WINDOW_SLOTS).map(|i| ok(target.mint(1 << i), "mint")).collect();
    let self_badged = ok(ep.mint(Rights::ALL, 0x55), "mint endpoint");
    let slots_before = space::free_slots();
    for case in WINDOW_CASES {
        let base = ok(space::alloc_slots(WINDOW_SLOTS), "receive slots");
        let blocker = case.occupied.map(|i| {
            let copy = ok(target.mint(1 << 7), "blocker");
            let moved =
                hxrt::sys::invoke::cnode_move(space::cnode(), base + i, FULL_DEPTH, space::cnode(), copy.0, FULL_DEPTH);
            ok(moved, "move the blocker");
            space::free_slot(copy.0);
            base + i
        });
        let receiver = ok(
            thread::spawn(move || {
                let reply = ok(Reply::new(), "reply");
                let buf = sys::ipc_buffer();
                buf.receive_cnode = space::cnode();
                buf.receive_index = base;
                buf.receive_depth = case.depth;
                let msg = ep.recv(reply);
                buf.receive_depth = 0;
                let _ = reply.destroy();
                (msg.info, buf.caps_or_badges[0])
            }),
            "spawn",
        );
        let buf = sys::ipc_buffer();
        let caps: [CPtr; WINDOW_SLOTS] = core::array::from_fn(|i| match (case.unwrap_first, i) {
            (true, 0) => self_badged.0,
            _ => badged[i].0,
        });
        buf.caps_or_badges = caps;
        ep.send(&Msg {
            info: MessageInfo::new(1, 0, WINDOW_SLOTS, 0),
            badge: 0,
            mr: [0; 4],
        });
        let (info, first) = receiver.join();
        check!(
            info.extra_caps() == case.expect_extra,
            "{}: {} caps arrived",
            case.name,
            info.extra_caps()
        );
        let filled = info.extra_caps() - info.caps_unwrapped().count_ones() as usize;
        for i in 0..filled {
            Notification(base + i).signal();
        }
        let got = target.poll();
        check!(got == case.expect_badges, "{}: badges {got:#b}", case.name);
        if case.unwrap_first {
            check!(
                info.caps_unwrapped() == 1 && first == 0x55,
                "{}: unwrapped {:#b}, badge {first:#x}",
                case.name,
                info.caps_unwrapped()
            );
        }
        for i in 0..WINDOW_SLOTS {
            let slot = base + i;
            if i < filled || blocker == Some(slot) {
                ok(space::destroy(slot), "destroy a received cap");
            } else {
                space::free_slot(slot);
            }
        }
    }
    check!(
        space::free_slots() == slots_before,
        "receive windows leaked {} slots",
        slots_before - space::free_slots()
    );
    for c in badged.into_iter().chain([target]) {
        ok(c.destroy(), "destroy");
    }
    ok(self_badged.destroy(), "destroy");
    ok(ep.destroy(), "destroy");
}

const EXTRA_SLOTS: usize = 2048;
const LEAF_SLOTS: usize = 1 << 12;
const PROBE_STEP: usize = 97;

fn slot_growth() {
    let mut caps: Vec<Notification> = Vec::with_capacity(space::free_slots() + EXTRA_SLOTS);
    let (before, cnodes) = (space::free_slots(), space::cnodes());
    for _ in 0..before + EXTRA_SLOTS {
        caps.push(ok(Notification::new(), "notification past the first CNode"));
    }
    let grown = space::cnodes() - cnodes;
    check!(grown >= 1, "{} caps fit into {cnodes} CNode(s)", caps.len());
    let Some(&high) = caps.last() else { fail() };
    check!(high.0 >= LEAF_SLOTS, "last cap at {:#x}", high.0);
    for n in caps.iter().step_by(PROBE_STEP) {
        let probe = ok(n.mint(1), "mint a probe");
        probe.signal();
        check!(n.poll() == 1, "notification at {:#x} lost a signal", n.0);
        ok(probe.destroy(), "destroy a probe");
    }
    let badged = ok(high.mint(7), "mint into a second-level CNode");
    let signaller = ok(thread::spawn(move || badged.signal()), "spawn");
    signaller.join();
    check!(high.wait() == 7, "a new thread signalled through a high slot");
    ok(badged.destroy(), "destroy");
    for c in caps {
        ok(c.destroy(), "destroy");
    }
    let free = space::free_slots();
    let expected = before + grown * (LEAF_SLOTS - 1);
    check!(free == expected, "{free} free slots after growth, expected {expected}");
}

fn harmonic(n: u32) -> f64 {
    let mut sum = 0.0;
    for i in 1..=n {
        sum += 1.0 / black_box(i as f64);
        if i % 1000 == 0 {
            sys::yield_now();
        }
    }
    sum
}

fn floating_point() {
    let expected = harmonic(black_box(20_000));
    let close = (expected - 10.480728).abs() < 1e-5;
    check!(close, "harmonic number {expected}");
    let handles: Vec<_> = (0..4)
        .map(|_| ok(thread::spawn(|| harmonic(black_box(20_000))), "spawn"))
        .collect();
    for h in handles {
        let got = h.join();
        check!(got.to_bits() == expected.to_bits(), "thread computed {got}");
    }
}

fn recurse(depth: usize) -> usize {
    let frame = black_box([depth as u8; 512]);
    frame[depth % 512] as usize + if depth > 1 << 20 { 0 } else { recurse(depth + 1) }
}

fn stack_guard() {
    let ep = ok(Endpoint::new(), "endpoint");
    let h = ok(
        Builder::new()
            .stack_size(16 * 1024)
            .fault_endpoint(ep.0)
            .spawn(|| recurse(0)),
        "spawn",
    );
    let stack = h.stack();
    let reply = ok(Reply::new(), "reply");
    let m = ep.recv(reply);
    check!(m.label() == fault::VM_FAULT, "fault label {}", m.label());
    let addr = m.mr[fault::VM_ADDR];
    check!(
        addr < stack.start && addr >= stack.start - PAGE_SIZE,
        "fault at {addr:#x}, stack {:#x}..{:#x}",
        stack.start,
        stack.end
    );
    drop(h);
}

fn thread_reuse() {
    ok(thread::spawn(|| ()), "spawn").join();
    let slots = space::free_slots();
    for i in 0..50 {
        let h = ok(thread::spawn(move || i * 3), "spawn");
        check!(h.join() == i * 3, "thread {i}");
    }
    check!(
        space::free_slots() == slots,
        "50 threads leaked {} slots",
        slots - space::free_slots()
    );
}

const REUSE_RANGES: usize = 100;

fn reuse_size(i: usize) -> usize {
    (1 + i % 5) * PAGE_SIZE
}

fn reserve_all() -> Vec<(usize, usize)> {
    (0..REUSE_RANGES)
        .map(|i| (ok(space::reserve(reuse_size(i)), "reserve"), reuse_size(i)))
        .collect()
}

fn check_guarded(ranges: &[(usize, usize)], top: usize) {
    let mut sorted = ranges.to_vec();
    sorted.sort_unstable();
    for pair in sorted.windows(2) {
        let ((a, a_bytes), (b, _)) = (pair[0], pair[1]);
        check!(
            a + a_bytes + PAGE_SIZE <= b,
            "ranges {a:#x} and {b:#x} overlap or share a guard page"
        );
    }
    check!(
        sorted.iter().all(|&(va, bytes)| va + bytes <= top),
        "a reused range lies above the old top"
    );
}

fn top_probe() -> usize {
    let probe = ok(space::reserve(PAGE_SIZE), "probe");
    space::release(probe, PAGE_SIZE);
    probe
}

fn address_space_reuse() {
    let top = top_probe();
    let ranges = reserve_all();
    check_guarded(&ranges, usize::MAX);
    for (i, &(va, bytes)) in ranges.iter().enumerate() {
        if i % 2 == 1 {
            space::release(va, bytes);
        }
    }
    let refilled: Vec<(usize, usize)> = (0..REUSE_RANGES)
        .filter(|i| i % 2 == 1)
        .map(|i| (ok(space::reserve(reuse_size(i)), "reserve a hole"), reuse_size(i)))
        .collect();
    let kept: Vec<(usize, usize)> = ranges.iter().copied().step_by(2).collect();
    let all: Vec<(usize, usize)> = kept.iter().chain(&refilled).copied().collect();
    let end = ranges.iter().map(|&(va, b)| va + b).max().unwrap_or(0);
    check_guarded(&all, end);
    for &(va, bytes) in all.iter().rev() {
        space::release(va, bytes);
    }
    check!(top_probe() == top, "released ranges did not return to the top");
    for _ in 0..3 {
        let again = reserve_all();
        check_guarded(&again, end);
        for &(va, bytes) in &again {
            space::release(va, bytes);
        }
        check!(top_probe() == top, "address space grew over repeated reuse");
    }
}

fn calendar() {
    let known = [
        (1970, 1, 1, 0),
        (1969, 12, 31, -1),
        (2000, 3, 1, 11_017),
        (2024, 2, 29, 19_782),
        (1600, 1, 1, -135_140),
        (2400, 12, 31, 157_419),
    ];
    for (year, month, day, days) in known {
        let date = Date { year, month, day };
        check!(date.is_valid(), "{date:?} is valid");
        check!(
            time::days_from_civil(date) == days,
            "{date:?} gives {}",
            time::days_from_civil(date)
        );
        check!(
            time::civil_from_days(days) == date,
            "day {days} gives {:?}",
            time::civil_from_days(days)
        );
    }
    for (year, month, day) in [(2023, 2, 29), (1900, 2, 29), (2024, 4, 31), (2024, 13, 1), (2024, 1, 0)] {
        check!(!Date { year, month, day }.is_valid(), "{year}-{month}-{day} is invalid");
    }
    let mut previous = time::civil_from_days(-1_000_001);
    for days in -1_000_000..1_000_000 {
        let date = time::civil_from_days(days);
        check!(
            time::days_from_civil(date) == days,
            "day {days} round trip gives {date:?}"
        );
        let next_day = date.day == previous.day + 1 && date.month == previous.month;
        let next_month = date.day == 1 && (date.month == previous.month % 12 + 1);
        check!(
            date.is_valid() && (next_day || next_month),
            "{previous:?} is followed by {date:?}"
        );
        previous = date;
    }
}

fn sleep() {
    const NAP_NS: u64 = 20_000_000;
    const SLEEPERS: usize = 4;
    let frequency = time::frequency();
    check!(frequency > 1, "counter frequency {frequency}");
    check!(
        time::ns_to_ticks(time::ticks_to_ns(frequency)) == frequency,
        "tick conversion round trip"
    );
    let start = time::monotonic_ns();
    ok(time::sleep_ns(NAP_NS), "sleep");
    let slept = time::monotonic_ns() - start;
    check!(slept >= NAP_NS, "slept {slept} ns, asked {NAP_NS}");
    let before = time::ticks();
    ok(time::sleep_until(before.saturating_sub(1)), "past deadline");
    ok(time::sleep_until(0), "zero deadline");
    let handles: Vec<_> = (0..SLEEPERS)
        .map(|i| {
            ok(
                thread::spawn(move || {
                    let start = time::monotonic_ns();
                    let nap = NAP_NS * (i as u64 + 1);
                    let result = time::sleep_ns(nap);
                    (result, time::monotonic_ns() - start, nap)
                }),
                "spawn sleeper",
            )
        })
        .collect();
    for handle in handles {
        let (result, slept, nap) = handle.join();
        ok(result, "thread sleep");
        check!(slept >= nap, "thread slept {slept} ns, asked {nap}");
    }
}
