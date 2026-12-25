use alloc::sync::Arc;

use hxrt::sync::Mutex;
use hxrt::sys;
use hxrt::sys::abi::syscall::DEBUG_STRING_BYTES;

use crate::Display;

const POLL_NS: u64 = 50_000_000;

fn step(display: &Mutex<Display>, position: &mut usize) -> bool {
    let mut copy = [0u8; DEBUG_STRING_BYTES];
    let chunk = sys::debug_log_read(*position);
    let n = chunk.bytes.len().min(copy.len());
    copy[..n].copy_from_slice(&chunk.bytes[..n]);
    *position = chunk.start + n;
    if n > 0 {
        display.lock().show_log(&copy[..n]);
    }
    n > 0
}

pub fn catch_up(display: &Mutex<Display>) -> usize {
    let mut position = 0;
    while step(display, &mut position) {}
    position
}

pub fn follow(display: Arc<Mutex<Display>>, mut position: usize) {
    loop {
        if !step(&display, &mut position) {
            let _ = hxrt::time::sleep_ns(POLL_NS);
        }
    }
}
