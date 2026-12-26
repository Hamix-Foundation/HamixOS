use core::alloc::Layout;
use core::ffi::{c_int, c_void};
use core::ptr;

use hxrt::heap::{self, Misuse};

use crate::errno::{self, EINVAL, ENOMEM, Errno};

const MIN_ALIGN: usize = 16;

fn allocate(size: usize, align: usize, zeroed: bool) -> Result<*mut c_void, Errno> {
    crate::swapping::before_allocation(size);
    let layout = Layout::from_size_align(size, align.max(MIN_ALIGN)).map_err(|_| Errno(ENOMEM))?;
    let block = match zeroed {
        true => heap::allocate_zeroed(layout),
        false => heap::allocate(layout),
    };
    block.map(|p| p.as_ptr().cast()).ok_or(Errno(ENOMEM))
}

fn stop_on_misuse(p: *mut c_void, misuse: Misuse) -> ! {
    crate::stdio::write_stderr(alloc::format!("heap misuse at {p:p}: {misuse:?}; terminated\n").as_bytes());
    crate::signal::abort_process()
}

unsafe fn release(p: *mut c_void) {
    if p.is_null() {
        return;
    }
    if let Err(misuse) = heap::release(p.cast()) {
        stop_on_misuse(p, misuse)
    }
}

fn or_null(r: Result<*mut c_void, Errno>) -> *mut c_void {
    r.unwrap_or_else(|e| {
        errno::set(e);
        ptr::null_mut()
    })
}

pub fn heap_bytes(size: usize) -> *mut c_void {
    or_null(allocate(size, MIN_ALIGN, false))
}

#[unsafe(no_mangle)]
pub extern "C" fn malloc(size: usize) -> *mut c_void {
    heap_bytes(size)
}

#[unsafe(no_mangle)]
pub extern "C" fn calloc(count: usize, size: usize) -> *mut c_void {
    or_null(
        count
            .checked_mul(size)
            .ok_or(Errno(ENOMEM))
            .and_then(|n| allocate(n, MIN_ALIGN, true)),
    )
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn free(p: *mut c_void) {
    unsafe { release(p) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn free_sized(p: *mut c_void, _size: usize) {
    unsafe { release(p) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn free_aligned_sized(p: *mut c_void, _align: usize, _size: usize) {
    unsafe { release(p) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn realloc(p: *mut c_void, size: usize) -> *mut c_void {
    if p.is_null() {
        return malloc(size);
    }
    let usable = match heap::usable_size(p.cast()) {
        Ok(usable) => usable,
        Err(misuse) => stop_on_misuse(p, misuse),
    };
    if heap::resize_in_place(p.cast(), size) == Ok(true) {
        return p;
    }
    let resized = allocate(size, MIN_ALIGN, false).inspect(|&fresh| unsafe {
        ptr::copy_nonoverlapping(p.cast::<u8>(), fresh.cast::<u8>(), usable.min(size));
        release(p);
    });
    or_null(resized)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn reallocarray(p: *mut c_void, count: usize, size: usize) -> *mut c_void {
    match count.checked_mul(size) {
        Some(n) => unsafe { realloc(p, n) },
        None => {
            errno::set(Errno(ENOMEM));
            ptr::null_mut()
        }
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn malloc_usable_size(p: *const c_void) -> usize {
    if p.is_null() {
        return 0;
    }
    heap::usable_size(p.cast()).unwrap_or_else(|misuse| stop_on_misuse(p.cast_mut(), misuse))
}

fn valid_alignment(align: usize) -> bool {
    align.is_power_of_two() && align.is_multiple_of(size_of::<*mut c_void>())
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn posix_memalign(out: *mut *mut c_void, align: usize, size: usize) -> c_int {
    if !valid_alignment(align) {
        return EINVAL;
    }
    match allocate(size, align, false) {
        Ok(p) => {
            unsafe { *out = p };
            0
        }
        Err(e) => e.0,
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn aligned_alloc(align: usize, size: usize) -> *mut c_void {
    match align.is_power_of_two() {
        true => or_null(allocate(size, align, false)),
        false => {
            errno::set(Errno(EINVAL));
            ptr::null_mut()
        }
    }
}
