#![no_std]

extern crate alloc;

use alloc::vec::Vec;
use core::ffi::{c_char, c_int};

type Routine = unsafe extern "C" fn();

unsafe extern "C" {
    fn main(argc: c_int, argv: *const *const c_char, envp: *const *const c_char) -> c_int;
    static __preinit_array_start: Routine;
    static __preinit_array_end: Routine;
    static __init_array_start: Routine;
    static __init_array_end: Routine;
    static __fini_array_start: Routine;
    static __fini_array_end: Routine;
}

fn routines(start: *const Routine, end: *const Routine) -> &'static [Routine] {
    let count = (end as usize - start as usize) / size_of::<Routine>();
    unsafe { core::slice::from_raw_parts(start, count) }
}

fn constructors() -> impl Iterator<Item = &'static Routine> {
    let early = routines(&raw const __preinit_array_start, &raw const __preinit_array_end);
    let late = routines(&raw const __init_array_start, &raw const __init_array_end);
    early.iter().chain(late)
}

extern "C" fn run_destructors() {
    let table = routines(&raw const __fini_array_start, &raw const __fini_array_end);
    for routine in table.iter().rev() {
        unsafe { routine() };
    }
}

hxrt::main!(start);

fn start() -> i32 {
    hxlibc::init();
    let owned: Vec<Vec<u8>> = hxrt::args()
        .map(|a| {
            let mut v = a.to_vec();
            v.push(0);
            v
        })
        .collect();
    let mut argv: Vec<*const c_char> = owned.iter().map(|a| a.as_ptr().cast()).collect();
    argv.push(core::ptr::null());
    hxlibc::program::init(argv[0]);
    let envp = unsafe { core::ptr::addr_of!(hxlibc::env::environ).read() }.cast();
    hxlibc::stdlib::atexit(run_destructors);
    for routine in constructors() {
        unsafe { routine() };
    }
    let code = unsafe { main(owned.len() as c_int, argv.as_ptr(), envp) };
    hxlibc::stdlib::exit(code)
}
