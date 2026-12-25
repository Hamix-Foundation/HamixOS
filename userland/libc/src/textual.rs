use alloc::vec::Vec;
use core::cmp::Ordering;
use core::ffi::{CStr, c_char, c_int, c_void};
use core::ptr::{self, null_mut};

use crate::errno::{self, EINVAL, ENOMEM, Errno};
use crate::malloc::{aligned_alloc, free, malloc, malloc_usable_size, realloc};
use crate::stat::{S_IFBLK, S_IFCHR, S_IFDIR, S_IFIFO, S_IFLNK, S_IFMT, S_IFREG, S_IFSOCK};

const PAGE_BYTES: usize = 4096;
const SET_USER: u16 = 0o4000;
const SET_GROUP: u16 = 0o2000;
const STICKY: u16 = 0o1000;
const TRIPLET_BITS: usize = 3;
const MODE_TEXT: usize = 12;

unsafe fn bytes<'a>(text: *const c_void, count: usize) -> &'a [u8] {
    match count {
        0 => &[],
        _ => unsafe { core::slice::from_raw_parts(text.cast(), count) },
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn strnstr(text: *const c_char, wanted: *const c_char, limit: usize) -> *mut c_char {
    let wanted = unsafe { CStr::from_ptr(wanted) }.to_bytes();
    let length = unsafe { crate::string::strnlen(text, limit) };
    let text_bytes = unsafe { bytes(text.cast(), length) };
    let found = match wanted.len() {
        0 => Some(0),
        n => text_bytes.windows(n).position(|w| w == wanted),
    };
    found.map_or(null_mut(), |at| text.wrapping_add(at).cast_mut())
}

fn number_length(text: &[u8]) -> usize {
    text.iter().take_while(|b| b.is_ascii_digit()).count()
}

fn compare_numbers(a: &[u8], b: &[u8]) -> Ordering {
    let fraction = a.starts_with(b"0") || b.starts_with(b"0");
    if !fraction {
        return a.len().cmp(&b.len()).then_with(|| a.cmp(b));
    }
    let zeros = |t: &[u8]| t.iter().take_while(|&&c| c == b'0').count();
    let (za, zb) = (zeros(a), zeros(b));
    match za == zb {
        true if za == a.len() || zb == b.len() => b.len().cmp(&a.len()),
        true => a.cmp(b),
        false => zb.cmp(&za),
    }
}

fn compare_versions(a: &[u8], b: &[u8]) -> Ordering {
    let mut at = 0;
    while at < a.len() && at < b.len() && a[at] == b[at] {
        at += 1;
    }
    let start = a[..at].iter().rposition(|c| !c.is_ascii_digit()).map_or(0, |i| i + 1);
    let digit = |t: &[u8], i: usize| t.get(i).is_some_and(u8::is_ascii_digit);
    let both_numeric = (digit(a, start) && digit(b, start)) && (digit(a, at) || digit(b, at));
    match both_numeric {
        true => {
            let (left, right) = (&a[start..], &b[start..]);
            compare_numbers(&left[..number_length(left)], &right[..number_length(right)])
                .then_with(|| a[at..].cmp(&b[at..]))
        }
        false => a[at..].cmp(&b[at..]),
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn strverscmp(a: *const c_char, b: *const c_char) -> c_int {
    let (a, b) = unsafe { (CStr::from_ptr(a).to_bytes(), CStr::from_ptr(b).to_bytes()) };
    compare_versions(a, b) as c_int
}

fn execute_letter(mode: u16, shift: usize, special: u16, letters: [u8; 2]) -> u8 {
    match (mode >> shift & 1 != 0, mode & special != 0) {
        (true, true) => letters[0],
        (false, true) => letters[1],
        (true, false) => b'x',
        (false, false) => b'-',
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn strmode(mode: c_int, out: *mut c_char) {
    let mode = mode as u16;
    let mut text = [b' '; MODE_TEXT];
    text[0] = match mode & S_IFMT {
        S_IFDIR => b'd',
        S_IFCHR => b'c',
        S_IFBLK => b'b',
        S_IFREG => b'-',
        S_IFLNK => b'l',
        S_IFSOCK => b's',
        S_IFIFO => b'p',
        _ => b'?',
    };
    let classes = [(SET_USER, *b"sS"), (SET_GROUP, *b"sS"), (STICKY, *b"tT")];
    for (class, (special, letters)) in classes.into_iter().enumerate() {
        let shift = (classes.len() - 1 - class) * TRIPLET_BITS;
        let place = 1 + class * TRIPLET_BITS;
        text[place] = if mode >> shift & 4 != 0 { b'r' } else { b'-' };
        text[place + 1] = if mode >> shift & 2 != 0 { b'w' } else { b'-' };
        text[place + 2] = execute_letter(mode, shift, special, letters);
    }
    text[MODE_TEXT - 1] = 0;
    unsafe { ptr::copy_nonoverlapping(text.as_ptr(), out.cast(), MODE_TEXT) };
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn timingsafe_bcmp(a: *const c_void, b: *const c_void, count: usize) -> c_int {
    let (a, b) = unsafe { (bytes(a, count), bytes(b, count)) };
    let differing = a
        .iter()
        .zip(b)
        .fold(0u8, |d, (x, y)| core::hint::black_box(d | (x ^ y)));
    c_int::from(differing != 0)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn timingsafe_memcmp(a: *const c_void, b: *const c_void, count: usize) -> c_int {
    let (a, b) = unsafe { (bytes(a, count), bytes(b, count)) };
    let (order, _) = a.iter().zip(b).fold((0i32, 0i32), |(order, decided), (&x, &y)| {
        let (x, y) = (i32::from(x), i32::from(y));
        let less = (x - y) >> 8;
        let greater = (y - x) >> 8;
        core::hint::black_box((order | ((less - greater) & !decided), decided | less | greater))
    });
    order
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn memset_explicit(out: *mut c_void, value: c_int, count: usize) -> *mut c_void {
    unsafe { ptr::write_bytes(out.cast::<u8>(), value as u8, count) };
    core::hint::black_box(out)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn mempcpy(out: *mut c_void, from: *const c_void, count: usize) -> *mut c_void {
    unsafe {
        ptr::copy_nonoverlapping(from.cast::<u8>(), out.cast::<u8>(), count);
        out.byte_add(count)
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn getsubopt(
    options: *mut *mut c_char,
    names: *const *mut c_char,
    value: *mut *mut c_char,
) -> c_int {
    unsafe {
        value.write(null_mut());
        let start = *options;
        let text = CStr::from_ptr(start).to_bytes();
        if text.is_empty() {
            return -1;
        }
        let length = text.iter().position(|&b| b == b',').unwrap_or(text.len());
        let option = text[..length].to_vec();
        *options = start.add((length + 1).min(text.len()));
        start.add(length).write(0);
        let equals = option.iter().position(|&b| b == b'=');
        let name = &option[..equals.unwrap_or(length)];
        let known = crate::env::entries(names).position(|n| CStr::from_ptr(n).to_bytes() == name);
        match (known, equals) {
            (Some(_), Some(at)) => value.write(start.add(at + 1)),
            (None, _) => value.write(start),
            _ => {}
        }
        known.map_or(-1, |index| index as c_int)
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn reallocf(old: *mut c_void, size: usize) -> *mut c_void {
    let new = unsafe { realloc(old, size) };
    if new.is_null() && size != 0 {
        unsafe { free(old) };
    }
    new
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn freezero(memory: *mut c_void, size: usize) {
    if !memory.is_null() {
        unsafe {
            memset_explicit(memory, 0, size.min(malloc_usable_size(memory)));
            free(memory);
        }
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn recallocarray(
    old: *mut c_void,
    old_count: usize,
    new_count: usize,
    size: usize,
) -> *mut c_void {
    let (Some(old_bytes), Some(new_bytes)) = (old_count.checked_mul(size), new_count.checked_mul(size)) else {
        errno::set(Errno(ENOMEM));
        return null_mut();
    };
    let new = malloc(new_bytes);
    if new.is_null() {
        return new;
    }
    let kept = if old.is_null() { 0 } else { old_bytes.min(new_bytes) };
    unsafe {
        ptr::copy_nonoverlapping(old.cast::<u8>(), new.cast::<u8>(), kept);
        ptr::write_bytes(new.cast::<u8>().add(kept), 0, new_bytes - kept);
        freezero(old, old_bytes);
    }
    new
}

#[unsafe(no_mangle)]
pub extern "C" fn memalign(align: usize, size: usize) -> *mut c_void {
    match align.is_power_of_two() {
        true => aligned_alloc(align.max(size_of::<usize>()), size),
        false => {
            errno::set(Errno(EINVAL));
            null_mut()
        }
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn valloc(size: usize) -> *mut c_void {
    memalign(PAGE_BYTES, size)
}

struct Merge<'a, F> {
    base: *mut u8,
    size: usize,
    spare: &'a mut Vec<u8>,
    order: F,
}

impl<F: Fn(*const u8, *const u8) -> c_int> Merge<'_, F> {
    fn sort(&mut self, start: usize, end: usize) {
        if end - start < 2 {
            return;
        }
        let middle = start + (end - start) / 2;
        self.sort(start, middle);
        self.sort(middle, end);
        self.merge(start, middle, end);
    }

    fn merge(&mut self, start: usize, middle: usize, end: usize) {
        let size = self.size;
        let at = |i: usize| unsafe { self.base.add(i * size) };
        if (self.order)(at(middle - 1), at(middle)) <= 0 {
            return;
        }
        let left_bytes = (middle - start) * size;
        unsafe { ptr::copy_nonoverlapping(at(start), self.spare.as_mut_ptr(), left_bytes) };
        let left = |i: usize| self.spare.as_ptr().wrapping_add(i * size);
        let (mut i, mut j, mut out) = (0, middle, start);
        while i < middle - start && j < end {
            let from = match (self.order)(left(i), at(j)) <= 0 {
                true => {
                    i += 1;
                    left(i - 1)
                }
                false => {
                    j += 1;
                    at(j - 1).cast_const()
                }
            };
            unsafe { ptr::copy(from, at(out), size) };
            out += 1;
        }
        unsafe { ptr::copy_nonoverlapping(left(i), at(out), (middle - start - i) * size) };
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn mergesort(
    base: *mut c_void,
    count: usize,
    size: usize,
    compare: crate::sort::Compare,
) -> c_int {
    if size == 0 {
        return errno::status(Err(Errno(EINVAL)));
    }
    let mut spare = Vec::new();
    if spare.try_reserve_exact(count.div_ceil(2) * size).is_err() {
        return errno::status(Err(Errno(ENOMEM)));
    }
    let order = |a: *const u8, b: *const u8| unsafe { compare(a.cast(), b.cast()) };
    Merge {
        base: base.cast(),
        size,
        spare: &mut spare,
        order,
    }
    .sort(0, count);
    0
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn heapsort(
    base: *mut c_void,
    count: usize,
    size: usize,
    compare: crate::sort::Compare,
) -> c_int {
    if size == 0 {
        return errno::status(Err(Errno(EINVAL)));
    }
    unsafe { crate::sort::qsort(base, count, size, Some(compare)) };
    0
}
