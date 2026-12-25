use alloc::string::String;
use alloc::vec::Vec;
use core::ffi::{CStr, c_char, c_int, c_void};
use core::ptr::null_mut;

use crate::dynamic::{DlInfo, dladdr};
use crate::pthread::own_stack;
use crate::signal::alternate_stack;

const FRAME_RECORD_BYTES: usize = 2 * size_of::<usize>();

#[cfg(target_arch = "riscv64")]
const LINK_BELOW: usize = 2;
#[cfg(not(target_arch = "riscv64"))]
const LINK_BELOW: usize = 0;

fn link_at(frame: usize) -> (usize, usize) {
    let words = (frame - LINK_BELOW * size_of::<usize>()) as *const usize;
    unsafe { (words.read(), words.add(1).read()) }
}

fn walk(out: &mut [*mut c_void], mut at: usize, caller: *mut c_void) -> usize {
    let Some((first, rest)) = out.split_first_mut() else {
        return 0;
    };
    *first = caller;
    let alternate = alternate_stack();
    let stack = if alternate.contains(&at) {
        alternate
    } else {
        own_stack()
    };
    let mut count = 1;
    for place in rest {
        let first_word = at.wrapping_sub(LINK_BELOW * size_of::<usize>());
        let readable = stack.contains(&first_word) && stack.contains(&(first_word + FRAME_RECORD_BYTES - 1));
        if !readable || !at.is_multiple_of(align_of::<usize>()) {
            break;
        }
        let (next, back) = link_at(at);
        if back == 0 {
            break;
        }
        *place = back as *mut c_void;
        count += 1;
        if next <= at {
            break;
        }
        at = next;
    }
    count
}

unsafe extern "C" fn trace_from(out: *mut *mut c_void, room: c_int, frame: usize, caller: *mut c_void) -> c_int {
    let room = usize::try_from(room).unwrap_or(0);
    if out.is_null() || room == 0 {
        return 0;
    }
    walk(unsafe { core::slice::from_raw_parts_mut(out, room) }, frame, caller) as c_int
}

#[cfg(target_arch = "x86_64")]
#[unsafe(no_mangle)]
#[unsafe(naked)]
pub unsafe extern "C" fn backtrace(out: *mut *mut c_void, room: c_int) -> c_int {
    core::arch::naked_asm!("mov rdx, rbp", "mov rcx, [rsp]", "jmp {from}", from = sym trace_from)
}

#[cfg(target_arch = "aarch64")]
#[unsafe(no_mangle)]
#[unsafe(naked)]
pub unsafe extern "C" fn backtrace(out: *mut *mut c_void, room: c_int) -> c_int {
    core::arch::naked_asm!("mov x2, x29", "mov x3, x30", "b {from}", from = sym trace_from)
}

#[cfg(target_arch = "riscv64")]
#[unsafe(no_mangle)]
#[unsafe(naked)]
pub unsafe extern "C" fn backtrace(out: *mut *mut c_void, room: c_int) -> c_int {
    core::arch::naked_asm!("mv a2, s0", "mv a3, ra", "tail {from}", from = sym trace_from)
}

fn text_of(name: *const c_char) -> Option<String> {
    (!name.is_null()).then(|| unsafe { CStr::from_ptr(name) }.to_string_lossy().into_owned())
}

fn described(address: *mut c_void) -> String {
    let mut info = DlInfo {
        dli_fname: null_mut(),
        dli_fbase: null_mut(),
        dli_sname: null_mut(),
        dli_saddr: null_mut(),
    };
    let known = unsafe { dladdr(address, &mut info) } != 0;
    let file = known.then(|| text_of(info.dli_fname)).flatten();
    let place = match text_of(info.dli_sname).filter(|_| known) {
        Some(symbol) => alloc::format!("<{symbol}+{:#x}>", address as usize - info.dli_saddr as usize),
        None => String::from("<unknown>"),
    };
    let file = file.unwrap_or_else(|| String::from("?"));
    alloc::format!("{address:p} {place} at {file}")
}

fn lines(addresses: *const *mut c_void, count: c_int) -> Vec<String> {
    match (addresses.is_null(), usize::try_from(count)) {
        (false, Ok(count)) => unsafe { core::slice::from_raw_parts(addresses, count) }
            .iter()
            .map(|&address| described(address))
            .collect(),
        _ => Vec::new(),
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn backtrace_symbols(addresses: *const *mut c_void, count: usize) -> *mut *mut c_char {
    let lines = lines(addresses, count as c_int);
    let head = lines.len() * size_of::<*mut c_char>();
    let bytes = head + lines.iter().map(|line| line.len() + 1).sum::<usize>();
    let block = crate::malloc::malloc(bytes.max(1));
    if block.is_null() {
        return null_mut();
    }
    let table = block.cast::<*mut c_char>();
    let mut at = head;
    for (i, line) in lines.iter().enumerate() {
        unsafe {
            let place = block.cast::<u8>().add(at);
            core::ptr::copy_nonoverlapping(line.as_ptr(), place, line.len());
            place.add(line.len()).write(0);
            table.add(i).write(place.cast());
        }
        at += line.len() + 1;
    }
    table
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn backtrace_symbols_fd(addresses: *const *mut c_void, count: usize, fd: c_int) -> c_int {
    for line in lines(addresses, count as c_int) {
        let line = line + "\n";
        if unsafe { crate::unistd::write(fd, line.as_ptr().cast(), line.len()) } < 0 {
            return -1;
        }
    }
    0
}
