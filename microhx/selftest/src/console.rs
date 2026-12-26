use core::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};

use microhx_sys::abi::bootinfo::{SLOT_CNODE, SLOT_TCB};
use microhx_sys::abi::object::console;
use microhx_sys::abi::{Error, ObjectType, Syscall};
use microhx_sys::invoke::*;
use microhx_sys::println;

use super::{Env, contains, handoff};

const CONSOLE_VA: usize = 0x3b00_0000;
const PAGE: usize = 4096;
const NS16550_THR: usize = 0;
const NS16550_LSR: usize = 5;
const LSR_THR_EMPTY: u8 = 1 << 5;
const PL011_DR: usize = 0x00;
const PL011_FR: usize = 0x18;
const FR_TXFF: u32 = 1 << 5;
const STILL_ACTIVE: &str = "selftest: kernel console still active";
const LOG_TAIL: usize = 1024;
const SCREEN_RELEASED: &str = "microhx: screen handed over to user space";
const ECHOED: &str = "selftest: echo kept out of the log\n";
const LOGGED: &str = "selftest: line kept in the log\n";
const GDB_OPTION: &str = "gdb";

static KIND: AtomicUsize = AtomicUsize::new(0);
static BASE: AtomicUsize = AtomicUsize::new(0);
static SHIFT: AtomicU32 = AtomicU32::new(0);
static WIDE: AtomicBool = AtomicBool::new(false);

fn mmio_read8(reg: usize) -> u8 {
    let at = BASE.load(Ordering::Relaxed) + (reg << SHIFT.load(Ordering::Relaxed));
    if WIDE.load(Ordering::Relaxed) {
        unsafe { (at as *const u32).read_volatile() as u8 }
    } else {
        unsafe { (at as *const u8).read_volatile() }
    }
}

fn mmio_write8(reg: usize, v: u8) {
    let at = BASE.load(Ordering::Relaxed) + (reg << SHIFT.load(Ordering::Relaxed));
    if WIDE.load(Ordering::Relaxed) {
        unsafe { (at as *mut u32).write_volatile(v as u32) }
    } else {
        unsafe { (at as *mut u8).write_volatile(v) }
    }
}

fn put_raw(c: u8) {
    let base = BASE.load(Ordering::Relaxed);
    match KIND.load(Ordering::Relaxed) {
        console::NS16550_MMIO => {
            while mmio_read8(NS16550_LSR) & LSR_THR_EMPTY == 0 {}
            mmio_write8(NS16550_THR, c);
        }
        console::NS16550_PORT => {
            let (cap, port) = (base, PORT.load(Ordering::Relaxed) as u16);
            while io_port_in8(cap, port + NS16550_LSR as u16).unwrap_or(LSR_THR_EMPTY) & LSR_THR_EMPTY == 0 {}
            let _ = io_port_out8(cap, port + NS16550_THR as u16, c);
        }
        _ => {
            let fr = (base + PL011_FR) as *const u32;
            while unsafe { fr.read_volatile() } & FR_TXFF != 0 {}
            unsafe { ((base + PL011_DR) as *mut u32).write_volatile(c as u32) };
        }
    }
}

static PORT: AtomicUsize = AtomicUsize::new(0);

fn put(c: u8) {
    if c == b'\n' {
        put_raw(b'\r');
    }
    put_raw(c);
}

fn log_tail_contains(needle: &[u8]) -> bool {
    let head = microhx_sys::debug_log_read(0).head;
    let mut pos = head.saturating_sub(LOG_TAIL);
    let mut tail = [0u8; LOG_TAIL];
    let mut len = 0;
    while len < tail.len() {
        let c = microhx_sys::debug_log_read(pos);
        if c.bytes.is_empty() {
            break;
        }
        let n = c.bytes.len().min(tail.len() - len);
        tail[len..len + n].copy_from_slice(&c.bytes[..n]);
        len += n;
        pos = c.start + c.bytes.len();
    }
    contains(&tail[..len], needle)
}

fn attach(env: &mut Env, slot: usize, d: ConsoleDevice) {
    match d.kind {
        console::NS16550_PORT => {
            PORT.store(d.address, Ordering::Relaxed);
            BASE.store(slot, Ordering::Relaxed);
        }
        _ => {
            let frame = env.slot();
            untyped_retype(slot, ObjectType::SmallFrame, 0, SLOT_CNODE, 0, 0, frame, 1).expect("console frame");
            env.map_frame(frame, CONSOLE_VA);
            BASE.store(CONSOLE_VA + (d.address & (PAGE - 1)), Ordering::Relaxed);
            SHIFT.store(d.shift, Ordering::Relaxed);
            WIDE.store(d.wide, Ordering::Relaxed);
        }
    }
    KIND.store(d.kind, Ordering::Relaxed);
    microhx_sys::debug::set_output(put);
}

const FORGED: &str = "  debug string with \x1b[2J inside\n";
const FORGED_FILTERED: &str = "  debug string with ?[2J inside\n";

pub fn test_debug_control(env: &mut Env) {
    let guarded = (0..=u8::MAX as usize)
        .filter_map(Syscall::from_word)
        .filter(|s| s.needs_debug_control());
    let mut refused = 0;
    for call in guarded {
        for control in [0, SLOT_TCB, env.bi.platform_control] {
            let r = microhx_sys::raw_syscall(call as usize, 0, 0, [0; 4], control);
            check!(
                r.label() == Error::IllegalOperation as usize,
                "{call:?} with capability {control} was not refused: {:#x}",
                r.label()
            );
            refused += 1;
        }
    }
    microhx_sys::debug::set_control(0);
    microhx_sys::debug_echo(FORGED.as_bytes());
    microhx_sys::debug::set_control(env.bi.debug_control);
    check!(
        log_tail_contains(FORGED_FILTERED.as_bytes()),
        "a string without debug control reached the console unfiltered or unlogged"
    );
    println!("  {refused} debug calls refused without debug control, control bytes filtered");
}

pub fn test_screen_handoff(env: &mut Env) {
    for attempt in 0..2 {
        let r = platform_control_release_screen(env.bi.platform_control);
        check!(r.is_ok(), "screen release {attempt} failed: {r:?}");
    }
    check!(
        log_tail_contains(SCREEN_RELEASED.as_bytes()),
        "the screen release is not in the kernel log"
    );
    microhx_sys::debug_echo(ECHOED.as_bytes());
    microhx_sys::debug_put_string(LOGGED.as_bytes());
    check!(
        log_tail_contains(LOGGED.as_bytes()),
        "a logged debug string did not reach the kernel log"
    );
    check!(
        !log_tail_contains(ECHOED.as_bytes()),
        "an unlogged debug string reached the kernel log"
    );
    println!("  screen released twice, unlogged echo kept out of the kernel log");
}

pub fn test_console_handoff(env: &mut Env) {
    let control = env.bi.platform_control;
    let slot = env.slot();
    let gdb = handoff::cmdline(env).split_ascii_whitespace().any(|a| a == GDB_OPTION);
    let r = platform_control_release_console(control, SLOT_CNODE, slot, 64);
    if gdb {
        check!(
            r == Err(Error::IllegalOperation),
            "console released under the gdb stub: {r:?}"
        );
        println!("  console kept by the kernel gdb stub");
        return;
    }
    let Ok(device) = r else {
        check!(false, "console not released: {r:?}");
        return;
    };
    let again = env.slot();
    let r = platform_control_release_console(control, SLOT_CNODE, again, 64);
    check!(r == Err(Error::IllegalOperation), "console released twice: {r:?}");
    attach(env, slot, device);
    STILL_ACTIVE.bytes().chain(*b"\n").for_each(microhx_sys::debug_putchar);
    check!(
        log_tail_contains(STILL_ACTIVE.as_bytes()),
        "debug output after the handoff did not reach the kernel log"
    );
    println!(
        "  console {} at {:#x} driven from user space, kernel output kept in its log",
        match device.kind {
            console::NS16550_MMIO => "ns16550",
            console::NS16550_PORT => "ns16550 ports",
            _ => "pl011",
        },
        device.address
    );
}
