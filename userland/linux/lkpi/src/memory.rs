use core::alloc::Layout;
use core::ffi::c_void;
use core::ptr::null_mut;

const ALIGNMENT: usize = 64;
const ZEROED: u32 = 0x100;

fn layout(size: usize) -> Option<Layout> {
    let whole = size.checked_add(ALIGNMENT)?;
    Layout::from_size_align(whole, ALIGNMENT).ok()
}

unsafe fn start_of(memory: *const c_void) -> *mut usize {
    unsafe { memory.byte_sub(ALIGNMENT) as *mut usize }
}

#[unsafe(no_mangle)]
pub extern "C" fn kmalloc(size: usize, flags: u32) -> *mut c_void {
    let Some(layout) = layout(size) else {
        return null_mut();
    };
    unsafe {
        let start = match flags & ZEROED {
            0 => alloc::alloc::alloc(layout),
            _ => alloc::alloc::alloc_zeroed(layout),
        };
        if start.is_null() {
            return null_mut();
        }
        start.cast::<usize>().write(size);
        start.add(ALIGNMENT).cast()
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ksize(memory: *const c_void) -> usize {
    match memory.is_null() {
        true => 0,
        false => unsafe { start_of(memory).read() },
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn kfree(memory: *const c_void) {
    if memory.is_null() {
        return;
    }
    unsafe {
        let start = start_of(memory);
        if let Some(layout) = layout(start.read()) {
            alloc::alloc::dealloc(start.cast(), layout);
        }
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn krealloc(memory: *const c_void, size: usize, flags: u32) -> *mut c_void {
    let new = kmalloc(size, flags);
    if new.is_null() || memory.is_null() {
        return new;
    }
    unsafe {
        let kept = ksize(memory).min(size);
        core::ptr::copy_nonoverlapping(memory.cast::<u8>(), new.cast::<u8>(), kept);
        kfree(memory);
    }
    new
}
