use core::ffi::{CStr, c_char, c_int};
use core::ptr;

use crate::errno::{self, ENOMEM, Errno};
use crate::malloc::{calloc, free, reallocarray};

const FIRST_ROOM: usize = 20;

#[repr(C)]
pub struct StringList {
    sl_str: *mut *mut c_char,
    sl_max: usize,
    sl_cur: usize,
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn sl_init() -> *mut StringList {
    let list = calloc(1, size_of::<StringList>()).cast::<StringList>();
    if list.is_null() {
        return list;
    }
    let slots = calloc(FIRST_ROOM, size_of::<*mut c_char>()).cast::<*mut c_char>();
    if slots.is_null() {
        unsafe { free(list.cast()) };
        return ptr::null_mut();
    }
    unsafe {
        (*list).sl_str = slots;
        (*list).sl_max = FIRST_ROOM;
    }
    list
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn sl_add(list: *mut StringList, text: *mut c_char) -> c_int {
    let list = unsafe { &mut *list };
    if list.sl_cur + 1 >= list.sl_max {
        let room = list.sl_max.saturating_mul(2).max(FIRST_ROOM);
        let grown = unsafe { reallocarray(list.sl_str.cast(), room, size_of::<*mut c_char>()) };
        if grown.is_null() {
            return errno::status(Err(Errno(ENOMEM)));
        }
        list.sl_str = grown.cast();
        list.sl_max = room;
    }
    unsafe {
        list.sl_str.add(list.sl_cur).write(text);
        list.sl_str.add(list.sl_cur + 1).write(ptr::null_mut());
    }
    list.sl_cur += 1;
    0
}

fn entries(list: &StringList) -> &[*mut c_char] {
    match list.sl_str.is_null() {
        true => &[],
        false => unsafe { core::slice::from_raw_parts(list.sl_str, list.sl_cur) },
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn sl_find(list: *mut StringList, wanted: *const c_char) -> *mut c_char {
    let wanted = unsafe { CStr::from_ptr(wanted) };
    let same = |entry: &&*mut c_char| !entry.is_null() && unsafe { CStr::from_ptr(**entry) } == wanted;
    entries(unsafe { &*list })
        .iter()
        .find(same)
        .copied()
        .unwrap_or(ptr::null_mut())
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn sl_free(list: *mut StringList, each: c_int) {
    let Some(known) = (unsafe { list.as_ref() }) else {
        return;
    };
    if each != 0 {
        entries(known).iter().for_each(|&entry| unsafe { free(entry.cast()) });
    }
    unsafe {
        free(known.sl_str.cast());
        free(list.cast());
    }
}
