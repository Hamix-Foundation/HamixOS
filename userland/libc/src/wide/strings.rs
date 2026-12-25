use core::cmp::Ordering;
use core::ptr;

use super::{WChar, length, slice};

#[unsafe(no_mangle)]
pub unsafe extern "C" fn wcslen(text: *const WChar) -> usize {
    unsafe { length(text) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn wcsnlen(text: *const WChar, limit: usize) -> usize {
    let mut n = 0;
    while n < limit && unsafe { *text.add(n) } != 0 {
        n += 1;
    }
    n
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn wmemcpy(dst: *mut WChar, src: *const WChar, n: usize) -> *mut WChar {
    unsafe { ptr::copy_nonoverlapping(src, dst, n) };
    dst
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn wmemmove(dst: *mut WChar, src: *const WChar, n: usize) -> *mut WChar {
    unsafe { ptr::copy(src, dst, n) };
    dst
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn wmemset(dst: *mut WChar, c: WChar, n: usize) -> *mut WChar {
    for i in 0..n {
        unsafe { *dst.add(i) = c };
    }
    dst
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn wmemchr(text: *const WChar, c: WChar, n: usize) -> *mut WChar {
    (0..n)
        .find(|&i| unsafe { *text.add(i) } == c)
        .map_or(ptr::null_mut(), |i| unsafe { text.add(i) }.cast_mut())
}

fn sign(o: Ordering) -> i32 {
    o as i32
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn wmemcmp(a: *const WChar, b: *const WChar, n: usize) -> i32 {
    for i in 0..n {
        let (x, y) = unsafe { (*a.add(i), *b.add(i)) };
        if x != y {
            return sign(x.cmp(&y));
        }
    }
    0
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn wcscpy(dst: *mut WChar, src: *const WChar) -> *mut WChar {
    unsafe { wmemcpy(dst, src, length(src) + 1) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn wcpcpy(dst: *mut WChar, src: *const WChar) -> *mut WChar {
    let n = unsafe { length(src) };
    unsafe {
        wmemcpy(dst, src, n + 1);
        dst.add(n)
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn wcsncpy(dst: *mut WChar, src: *const WChar, n: usize) -> *mut WChar {
    let copied = unsafe { wcsnlen(src, n) };
    unsafe {
        wmemcpy(dst, src, copied);
        wmemset(dst.add(copied), 0, n - copied);
    }
    dst
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn wcscat(dst: *mut WChar, src: *const WChar) -> *mut WChar {
    unsafe { wcscpy(dst.add(length(dst)), src) };
    dst
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn wcsncat(dst: *mut WChar, src: *const WChar, n: usize) -> *mut WChar {
    let end = unsafe { dst.add(length(dst)) };
    let copied = unsafe { wcsnlen(src, n) };
    unsafe {
        wmemcpy(end, src, copied);
        *end.add(copied) = 0;
    }
    dst
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn wcslcpy(dst: *mut WChar, src: *const WChar, size: usize) -> usize {
    let n = unsafe { length(src) };
    if size > 0 {
        let copied = n.min(size - 1);
        unsafe {
            wmemcpy(dst, src, copied);
            *dst.add(copied) = 0;
        }
    }
    n
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn wcslcat(dst: *mut WChar, src: *const WChar, size: usize) -> usize {
    let used = unsafe { wcsnlen(dst, size) };
    if used == size {
        return size + unsafe { length(src) };
    }
    used + unsafe { wcslcpy(dst.add(used), src, size - used) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn wcscmp(a: *const WChar, b: *const WChar) -> i32 {
    unsafe { wcsncmp(a, b, usize::MAX) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn wcsncmp(a: *const WChar, b: *const WChar, n: usize) -> i32 {
    for i in 0..n {
        let (x, y) = unsafe { (*a.add(i), *b.add(i)) };
        if x != y || x == 0 {
            return sign(x.cmp(&y));
        }
    }
    0
}

fn fold(c: WChar) -> WChar {
    super::towlower(c)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn wcsncasecmp(a: *const WChar, b: *const WChar, n: usize) -> i32 {
    for i in 0..n {
        let (x, y) = unsafe { (fold(*a.add(i)), fold(*b.add(i))) };
        if x != y || x == 0 {
            return sign(x.cmp(&y));
        }
    }
    0
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn wcscasecmp(a: *const WChar, b: *const WChar) -> i32 {
    unsafe { wcsncasecmp(a, b, usize::MAX) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn wcscoll(a: *const WChar, b: *const WChar) -> i32 {
    unsafe { wcscmp(a, b) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn wcsxfrm(dst: *mut WChar, src: *const WChar, n: usize) -> usize {
    let len = unsafe { length(src) };
    if len < n {
        unsafe { wmemcpy(dst, src, len + 1) };
    }
    len
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn wcschr(text: *const WChar, c: WChar) -> *mut WChar {
    let mut at = text;
    loop {
        let w = unsafe { *at };
        if w == c {
            return at.cast_mut();
        }
        if w == 0 {
            return ptr::null_mut();
        }
        at = unsafe { at.add(1) };
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn wcsrchr(text: *const WChar, c: WChar) -> *mut WChar {
    let n = unsafe { length(text) };
    (0..=n)
        .rev()
        .find(|&i| unsafe { *text.add(i) } == c)
        .map_or(ptr::null_mut(), |i| unsafe { text.add(i) }.cast_mut())
}

unsafe fn span(text: *const WChar, set: *const WChar, inside: bool) -> usize {
    let set = unsafe { slice(set) };
    let mut n = 0;
    loop {
        let c = unsafe { *text.add(n) };
        if c == 0 || set.contains(&c) != inside {
            return n;
        }
        n += 1;
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn wcsspn(text: *const WChar, set: *const WChar) -> usize {
    unsafe { span(text, set, true) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn wcscspn(text: *const WChar, set: *const WChar) -> usize {
    unsafe { span(text, set, false) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn wcspbrk(text: *const WChar, set: *const WChar) -> *mut WChar {
    let at = unsafe { text.add(span(text, set, false)) };
    match unsafe { *at } {
        0 => ptr::null_mut(),
        _ => at.cast_mut(),
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn wcsstr(text: *const WChar, needle: *const WChar) -> *mut WChar {
    let needle = unsafe { slice(needle) };
    let hay = unsafe { slice(text) };
    if needle.is_empty() {
        return text.cast_mut();
    }
    hay.windows(needle.len())
        .position(|w| w == needle)
        .map_or(ptr::null_mut(), |i| unsafe { text.add(i) }.cast_mut())
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn wcstok(text: *mut WChar, separators: *const WChar, saved: *mut *mut WChar) -> *mut WChar {
    let start = match text.is_null() {
        true => unsafe { *saved },
        false => text,
    };
    if start.is_null() {
        return ptr::null_mut();
    }
    let token = unsafe { start.add(span(start, separators, true)) };
    if unsafe { *token } == 0 {
        unsafe { *saved = ptr::null_mut() };
        return ptr::null_mut();
    }
    let end = unsafe { token.add(span(token, separators, false)) };
    unsafe {
        *saved = match *end {
            0 => ptr::null_mut(),
            _ => {
                *end = 0;
                end.add(1)
            }
        };
    }
    token
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn wcsdup(text: *const WChar) -> *mut WChar {
    let n = unsafe { length(text) } + 1;
    let Some(bytes) = n.checked_mul(size_of::<WChar>()) else {
        return ptr::null_mut();
    };
    let copy = crate::malloc::malloc(bytes).cast::<WChar>();
    if !copy.is_null() {
        unsafe { wmemcpy(copy, text, n) };
    }
    copy
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn wcpncpy(dst: *mut WChar, src: *const WChar, n: usize) -> *mut WChar {
    let copied = (0..n).take_while(|&i| unsafe { *src.add(i) } != 0).count();
    unsafe {
        core::ptr::copy_nonoverlapping(src, dst, copied);
        core::ptr::write_bytes(dst.add(copied), 0, n - copied);
        dst.add(copied)
    }
}
