use core::ffi::{CStr, c_char, c_int, c_long, c_void};
use core::ptr;

#[unsafe(no_mangle)]
pub unsafe extern "C" fn strcasestr(hay: *const c_char, needle: *const c_char) -> *mut c_char {
    let hay_bytes = unsafe { CStr::from_ptr(hay) }.to_bytes();
    let needle = unsafe { CStr::from_ptr(needle) }.to_bytes();
    if needle.is_empty() {
        return hay.cast_mut();
    }
    hay_bytes
        .windows(needle.len())
        .position(|w| w.eq_ignore_ascii_case(needle))
        .map_or(ptr::null_mut(), |i| unsafe { hay.add(i) }.cast_mut())
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn memccpy(dst: *mut c_void, src: *const c_void, c: c_int, n: usize) -> *mut c_void {
    let (dst, src) = (dst.cast::<u8>(), src.cast::<u8>());
    for i in 0..n {
        let b = unsafe { *src.add(i) };
        unsafe { *dst.add(i) = b };
        if b == c as u8 {
            return unsafe { dst.add(i + 1) }.cast();
        }
    }
    ptr::null_mut()
}

#[cfg(target_arch = "riscv64")]
#[unsafe(no_mangle)]
pub unsafe extern "C" fn bcmp(a: *const c_void, b: *const c_void, n: usize) -> c_int {
    let a = unsafe { core::slice::from_raw_parts(a.cast::<u8>(), n) };
    let b = unsafe { core::slice::from_raw_parts(b.cast::<u8>(), n) };
    c_int::from(a != b)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn bcopy(src: *const c_void, dst: *mut c_void, n: usize) {
    unsafe { ptr::copy(src.cast::<u8>(), dst.cast::<u8>(), n) };
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn bzero(dst: *mut c_void, n: usize) {
    unsafe { ptr::write_bytes(dst.cast::<u8>(), 0, n) };
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn explicit_bzero(dst: *mut c_void, n: usize) {
    let dst = dst.cast::<u8>();
    for i in 0..n {
        unsafe { ptr::write_volatile(dst.add(i), 0) };
    }
    core::sync::atomic::compiler_fence(core::sync::atomic::Ordering::SeqCst);
}

#[unsafe(no_mangle)]
pub extern "C" fn ffs(n: c_int) -> c_int {
    ffsll(i64::from(n))
}

#[unsafe(no_mangle)]
pub extern "C" fn ffsl(n: c_long) -> c_int {
    ffsll(n)
}

#[unsafe(no_mangle)]
pub extern "C" fn ffsll(n: i64) -> c_int {
    match n {
        0 => 0,
        n => n.trailing_zeros() as c_int + 1,
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn fls(n: c_int) -> c_int {
    match n {
        0 => 0,
        n => (c_int::BITS - n.leading_zeros()) as c_int,
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn flsl(n: c_long) -> c_int {
    flsll(n)
}

#[unsafe(no_mangle)]
pub extern "C" fn flsll(n: i64) -> c_int {
    match n {
        0 => 0,
        n => (i64::BITS - n.leading_zeros()) as c_int,
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn index(text: *const c_char, c: c_int) -> *mut c_char {
    unsafe { crate::string::strchr(text, c) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rindex(text: *const c_char, c: c_int) -> *mut c_char {
    unsafe { crate::string::strrchr(text, c) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn swab(src: *const c_void, dst: *mut c_void, n: isize) {
    let (src, dst) = (src.cast::<u8>(), dst.cast::<u8>());
    let pairs = usize::try_from(n).unwrap_or(0) / 2;
    for i in 0..pairs {
        unsafe {
            let (a, b) = (*src.add(2 * i), *src.add(2 * i + 1));
            *dst.add(2 * i) = b;
            *dst.add(2 * i + 1) = a;
        }
    }
}
