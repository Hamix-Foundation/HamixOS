use alloc::format;
use alloc::vec::Vec;
use core::ffi::{CStr, VaList, c_char, c_int, c_uint, c_void};
use core::ptr;
use core::sync::atomic::{AtomicBool, AtomicPtr, AtomicU32, Ordering};

use crate::errno::{self, EINVAL, EOPNOTSUPP, EPERM, Errno};
use crate::resource::{Rlimit, getrlimit, setrlimit};
use crate::spin::Spin;
use crate::stdio::{flush_all, formatted, write_stderr};

type Heading = extern "C" fn();

struct Origin {
    file: Vec<u8>,
    line: c_uint,
}

#[unsafe(no_mangle)]
pub static error_message_count: AtomicU32 = AtomicU32::new(0);
#[unsafe(no_mangle)]
pub static error_one_per_line: AtomicBool = AtomicBool::new(false);
#[unsafe(no_mangle)]
pub static error_print_progname: AtomicPtr<c_void> = AtomicPtr::new(ptr::null_mut());

static LAST_ORIGIN: Spin<Option<Origin>> = Spin::new(None);

fn is_repeated(file: &[u8], line: c_uint) -> bool {
    LAST_ORIGIN.with(|last| {
        let same = last.as_ref().is_some_and(|last| last.file == file && last.line == line);
        if !same {
            *last = Some(Origin {
                file: file.to_vec(),
                line,
            });
        }
        same
    })
}

unsafe fn tell(status: c_int, code: c_int, origin: Option<(&[u8], c_uint)>, fmt: *const c_char, args: &mut VaList) {
    flush_all();
    let mut message = Vec::new();
    let heading = error_print_progname.load(Ordering::Acquire);
    if heading.is_null() {
        message.extend_from_slice(unsafe { CStr::from_ptr(crate::program::full_name()) }.to_bytes());
        message.extend_from_slice(if origin.is_some() { b":" } else { b": " });
    } else {
        let heading = unsafe { core::mem::transmute::<*mut c_void, Heading>(heading) };
        heading();
        flush_all();
    }
    if let Some((file, line)) = origin {
        message.extend_from_slice(file);
        message.extend_from_slice(format!(":{line}: ").as_bytes());
    }
    if let Ok(text) = unsafe { formatted(fmt, args) } {
        message.extend_from_slice(&text);
    }
    if code != 0 {
        message.extend_from_slice(b": ");
        message.extend_from_slice(crate::string::message(code).to_bytes());
    }
    message.push(b'\n');
    write_stderr(&message);
    error_message_count.fetch_add(1, Ordering::Relaxed);
    if status != 0 {
        crate::stdlib::exit(status);
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn error(status: c_int, code: c_int, fmt: *const c_char, mut args: ...) {
    unsafe { tell(status, code, None, fmt, &mut args) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn error_at_line(
    status: c_int,
    code: c_int,
    file: *const c_char,
    line: c_uint,
    fmt: *const c_char,
    mut args: ...
) {
    let file = match file.is_null() {
        true => &b"?"[..],
        false => unsafe { CStr::from_ptr(file) }.to_bytes(),
    };
    if error_one_per_line.load(Ordering::Relaxed) && is_repeated(file, line) {
        return;
    }
    unsafe { tell(status, code, Some((file, line)), fmt, &mut args) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn prlimit(pid: c_int, resource: c_int, new: *const Rlimit, old: *mut Rlimit) -> c_int {
    if pid != 0 && pid != crate::unistd::getpid() {
        return errno::status(Err(Errno(EPERM)));
    }
    let mut before = Rlimit {
        rlim_cur: 0,
        rlim_max: 0,
    };
    if unsafe { getrlimit(resource, &raw mut before) } != 0 {
        return -1;
    }
    if !new.is_null() && unsafe { setrlimit(resource, new) } != 0 {
        return -1;
    }
    if !old.is_null() {
        unsafe { old.write(before) };
    }
    0
}

#[unsafe(no_mangle)]
pub extern "C" fn fallocate(fd: c_int, mode: c_int, offset: i64, length: i64) -> c_int {
    if mode != 0 {
        return errno::status(Err(Errno(EOPNOTSUPP)));
    }
    match crate::descriptors::posix_fallocate(fd, offset, length) {
        0 => 0,
        code => errno::status(Err(Errno(code))),
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn pvalloc(size: usize) -> *mut c_void {
    let page = hxrt::space::PAGE_SIZE;
    match size.max(1).checked_next_multiple_of(page) {
        Some(size) => crate::textual::valloc(size),
        None => {
            errno::set(Errno(crate::errno::ENOMEM));
            ptr::null_mut()
        }
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pthread_clockjoin_np(
    thread: crate::pthread::PthreadT,
    value: *mut *mut c_void,
    clock: crate::time::ClockId,
    until: *const crate::time::Timespec,
) -> c_int {
    match until.is_null() {
        true => EINVAL,
        false => unsafe { crate::pthread::join_until(thread, value, clock, until) },
    }
}
