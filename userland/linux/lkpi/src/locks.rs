use core::ffi::c_int;
use core::sync::atomic::{AtomicU32, Ordering};

use hxrt::time;

use crate::parking;

const FREE: u32 = 0;
const HELD: u32 = 1;
const CONTENDED: u32 = 2;
const FOREVER: u64 = u64::MAX;

fn key(word: &AtomicU32) -> usize {
    core::ptr::from_ref(word) as usize
}

#[unsafe(no_mangle)]
pub extern "C" fn lkpi_lock(word: &AtomicU32) {
    if word
        .compare_exchange(FREE, HELD, Ordering::Acquire, Ordering::Relaxed)
        .is_ok()
    {
        return;
    }
    while word.swap(CONTENDED, Ordering::Acquire) != FREE {
        parking::park(key(word), || word.load(Ordering::Relaxed) == CONTENDED, None);
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn lkpi_trylock(word: &AtomicU32) -> c_int {
    word.compare_exchange(FREE, HELD, Ordering::Acquire, Ordering::Relaxed)
        .is_ok()
        .into()
}

#[unsafe(no_mangle)]
pub extern "C" fn lkpi_unlock(word: &AtomicU32) {
    if word.swap(FREE, Ordering::Release) == CONTENDED {
        parking::wake_one(key(word));
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn lkpi_wait_begin(turn: &AtomicU32) -> u32 {
    turn.load(Ordering::SeqCst)
}

#[unsafe(no_mangle)]
pub extern "C" fn lkpi_wait_until(turn: &AtomicU32, seen: u32, deadline: u64) {
    let deadline = (deadline != FOREVER).then_some(deadline);
    parking::park(key(turn), || turn.load(Ordering::SeqCst) == seen, deadline);
}

#[unsafe(no_mangle)]
pub extern "C" fn lkpi_wake(turn: &AtomicU32) {
    turn.fetch_add(1, Ordering::SeqCst);
    parking::wake_all(key(turn));
}

#[unsafe(no_mangle)]
pub extern "C" fn lkpi_now() -> u64 {
    time::monotonic_ns()
}
