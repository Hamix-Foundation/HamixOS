use core::sync::atomic::{AtomicBool, Ordering};

use microhx_abi::Error;

use crate::drivers::uart::{Device, Uart};
use crate::sync::Global;

static CONSOLE: Global<Uart> = Global::new(Uart::None);
static RELEASED: AtomicBool = AtomicBool::new(false);

pub fn install(uart: Uart) {
    uart.init();
    *CONSOLE.get() = uart;
}

fn owned() -> bool {
    !RELEASED.load(Ordering::Acquire)
}

pub fn raw_putc(c: u8) {
    if owned() {
        CONSOLE.get().putc(c);
    }
}

pub fn putc(c: u8) {
    if !owned() {
        return;
    }
    if crate::gdb::console(c) {
        return;
    }
    let uart = CONSOLE.get();
    if c == b'\n' {
        uart.putc(b'\r');
    }
    uart.putc(c);
}

pub fn getc() -> Option<u8> {
    if owned() { CONSOLE.get().getc() } else { None }
}

pub fn typed() -> Option<(usize, [u8; size_of::<usize>()])> {
    if !owned() || !CONSOLE.get().is_connected() || crate::gdb::enabled() {
        return None;
    }
    let mut bytes = [0; size_of::<usize>()];
    let count = bytes
        .iter_mut()
        .map_while(|byte| getc().map(|typed| *byte = typed))
        .count();
    Some((count, bytes))
}

pub fn device() -> Option<Device> {
    CONSOLE.get().device()
}

pub fn release() -> Result<Device, Error> {
    if crate::gdb::enabled() || !owned() {
        return Err(Error::IllegalOperation);
    }
    let device = device().ok_or(Error::IllegalOperation)?;
    RELEASED.store(true, Ordering::Release);
    Ok(device)
}

pub fn reclaim_for_panic() {
    RELEASED.store(false, Ordering::Release);
}

pub fn select(name: &str) -> bool {
    match name {
        "none" | "null" => *CONSOLE.get() = Uart::None,
        #[cfg(target_arch = "riscv64")]
        "sbi" => *CONSOLE.get() = Uart::Sbi,
        "serial" | "uart" | "ttyS0" | "ttyAMA0" => {}
        _ => return false,
    }
    true
}
