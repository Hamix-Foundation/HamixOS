#![no_std]
#![no_main]

use core::ffi::c_int;

use hxrt::println;

hxrt::main!(main);

const DEVICES: &str = "/svc/dev/display";

unsafe extern "C" {
    fn lkpi_module_init() -> c_int;
    fn lkpi_module_exit();
    fn lkpi_check() -> c_int;
}

#[cfg(feature = "linux-sources")]
fn check_sources() -> c_int {
    unsafe extern "C" {
        fn lkpi_check_sources() -> c_int;
    }
    let failed = unsafe { lkpi_check_sources() };
    if failed == 0 {
        println!("hxlkpi-check: drm_mm of Linux manages memory");
    }
    failed
}

#[cfg(not(feature = "linux-sources"))]
fn check_sources() -> c_int {
    println!("hxlkpi-check: drm_mm of Linux is skipped, `cargo xtask linux` imports it");
    0
}

fn main() -> i32 {
    if let Err(e) = hxlkpi::start(DEVICES, lkpi_module_init) {
        println!("HXLKPI-TEST: FAIL the driver does not start: {e:?}");
        return 1;
    }
    let failed = match unsafe { lkpi_check() } {
        0 => check_sources(),
        line => line,
    };
    unsafe { lkpi_module_exit() };
    match failed {
        0 => println!("HXLKPI-TEST: PASS"),
        line => println!("HXLKPI-TEST: FAIL at line {line}"),
    }
    failed
}
