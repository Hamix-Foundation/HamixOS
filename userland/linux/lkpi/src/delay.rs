use core::ffi::c_uint;

use hxrt::time;

const NS_PER_US: u64 = 1_000;
const NS_PER_MS: u64 = 1_000_000;
const SPIN_LIMIT_US: u64 = 50;

#[unsafe(no_mangle)]
pub extern "C" fn msleep(milliseconds: c_uint) {
    let _ = time::sleep_ns(u64::from(milliseconds) * NS_PER_MS);
}

#[unsafe(no_mangle)]
pub extern "C" fn lkpi_delay(microseconds: u64) {
    let span = microseconds.saturating_mul(NS_PER_US);
    if microseconds > SPIN_LIMIT_US {
        let _ = time::sleep_ns(span);
        return;
    }
    let end = time::monotonic_ns().saturating_add(span);
    while time::monotonic_ns() < end {
        core::hint::spin_loop();
    }
}
