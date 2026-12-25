use core::ffi::c_char;

use crate::Native;

#[unsafe(no_mangle)]
unsafe extern "C" fn strlen(text: *const c_char) -> usize {
    unsafe { crate::text_length::<Native>(text.cast()) }
}

#[cfg(not(target_arch = "riscv64"))]
mod bulk {
    use core::ffi::{c_int, c_void};

    use crate::Native;

    #[unsafe(no_mangle)]
    unsafe extern "C" fn memcpy(to: *mut c_void, from: *const c_void, count: usize) -> *mut c_void {
        unsafe { crate::copy::<Native>(to.cast(), from.cast(), count) };
        to
    }

    #[unsafe(no_mangle)]
    unsafe extern "C" fn memmove(to: *mut c_void, from: *const c_void, count: usize) -> *mut c_void {
        unsafe { crate::copy::<Native>(to.cast(), from.cast(), count) };
        to
    }

    #[unsafe(no_mangle)]
    unsafe extern "C" fn memset(to: *mut c_void, byte: c_int, count: usize) -> *mut c_void {
        unsafe { crate::fill::<Native>(to.cast(), byte as u8, count) };
        to
    }

    #[unsafe(no_mangle)]
    unsafe extern "C" fn memcmp(a: *const c_void, b: *const c_void, count: usize) -> c_int {
        unsafe { crate::compare::<Native>(a.cast(), b.cast(), count) as c_int }
    }

    #[unsafe(no_mangle)]
    unsafe extern "C" fn bcmp(a: *const c_void, b: *const c_void, count: usize) -> c_int {
        c_int::from(unsafe { !crate::equal::<Native>(a.cast(), b.cast(), count) })
    }
}
