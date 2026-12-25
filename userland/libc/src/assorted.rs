use core::ffi::{CStr, c_char, c_int, c_long, c_longlong, c_uint, c_ulonglong, c_void};

use crate::errno::{self, EINVAL, ENOMEM, Errno};
use crate::signal::{SIG_BLOCK, SIG_SETMASK, SigSet, sigprocmask};
use crate::wide::WChar;

const UL_GETFSIZE: c_int = 1;
const UL_SETFSIZE: c_int = 2;
const BLOCK_BYTES: u64 = 512;
const MAXPATHLEN: usize = 1024;

fn exchange_mask(how: c_int, mask: Option<c_int>) -> c_int {
    let new = SigSet::from_low_word(mask.unwrap_or(0) as u32);
    let mut old = SigSet::default();
    unsafe { sigprocmask(how, &new, &mut old) };
    old.low_word() as c_int
}

#[unsafe(no_mangle)]
pub extern "C" fn sigblock(mask: c_int) -> c_int {
    exchange_mask(SIG_BLOCK, Some(mask))
}

#[unsafe(no_mangle)]
pub extern "C" fn sigsetmask(mask: c_int) -> c_int {
    exchange_mask(SIG_SETMASK, Some(mask))
}

#[unsafe(no_mangle)]
pub extern "C" fn siggetmask() -> c_int {
    exchange_mask(SIG_BLOCK, None)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn getwd(out: *mut c_char) -> *mut c_char {
    unsafe { crate::unistd::getcwd(out, MAXPATHLEN) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn strtoq(text: *const c_char, end: *mut *mut c_char, base: c_int) -> c_longlong {
    unsafe { crate::stdlib::strtoll(text, end, base) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn strtouq(text: *const c_char, end: *mut *mut c_char, base: c_int) -> c_ulonglong {
    unsafe { crate::stdlib::strtoull(text, end, base) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn wmempcpy(out: *mut WChar, from: *const WChar, count: usize) -> *mut WChar {
    unsafe {
        core::ptr::copy_nonoverlapping(from, out, count);
        out.add(count)
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn digittoint(c: c_int) -> c_int {
    u32::try_from(c)
        .ok()
        .and_then(char::from_u32)
        .and_then(|c| c.to_digit(16))
        .map_or(0, |digit| digit as c_int)
}

#[unsafe(no_mangle)]
pub extern "C" fn memalignment(at: *const c_void) -> usize {
    match at as usize {
        0 => 0,
        address => 1 << address.trailing_zeros(),
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn srandomdev() {
    crate::prng::srandom(hxrt::random::u64() as c_uint);
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn reallocarr(place: *mut c_void, count: usize, size: usize) -> c_int {
    let place = place.cast::<*mut c_void>();
    let Some(bytes) = count.checked_mul(size) else {
        return ENOMEM;
    };
    let old = unsafe { place.read_unaligned() };
    if bytes == 0 {
        unsafe {
            crate::malloc::free(old);
            place.write_unaligned(core::ptr::null_mut());
        }
        return 0;
    }
    let saved = errno::get();
    let new = unsafe { crate::malloc::realloc(old, bytes) };
    errno::set(Errno(saved));
    if new.is_null() {
        return ENOMEM;
    }
    unsafe { place.write_unaligned(new) };
    0
}

fn file_size_limit(command: c_int, blocks: c_long) -> Result<c_long, Errno> {
    let mut limit = crate::resource::Rlimit {
        rlim_cur: 0,
        rlim_max: 0,
    };
    let resource = crate::resource::RLIMIT_FSIZE;
    match command {
        UL_GETFSIZE => {}
        UL_SETFSIZE => {
            let blocks = u64::try_from(blocks).map_err(|_| Errno(EINVAL))?;
            limit.rlim_cur = blocks.saturating_mul(BLOCK_BYTES).min(i64::MAX as u64);
            limit.rlim_max = limit.rlim_cur;
            if unsafe { crate::resource::setrlimit(resource, &limit) } != 0 {
                return Err(Errno(errno::get()));
            }
        }
        _ => return Err(Errno(EINVAL)),
    }
    match unsafe { crate::resource::getrlimit(resource, &mut limit) } {
        0 => Ok((limit.rlim_cur / BLOCK_BYTES) as c_long),
        _ => Err(Errno(errno::get())),
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn ulimit(command: c_int, blocks: c_long) -> c_long {
    file_size_limit(command, blocks).unwrap_or_else(|e| {
        errno::set(e);
        -1
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn syncfs(fd: c_int) -> c_int {
    match crate::stat::of_fd(fd) {
        Ok(_) => {
            crate::stat::sync();
            0
        }
        Err(e) => errno::status(Err(e)),
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Conversion {
    kind: u8,
    width: u8,
}

fn conversions(format: &CStr) -> alloc::vec::Vec<Conversion> {
    let mut found = alloc::vec::Vec::new();
    let mut bytes = format.to_bytes().iter().copied();
    while bytes.by_ref().any(|b| b == b'%') {
        let mut width = 0;
        for b in bytes.by_ref() {
            match b {
                b'%' => break,
                b'*' => found.push(Conversion { kind: b'd', width: 0 }),
                b'l' | b'h' | b'j' | b'z' | b't' | b'q' | b'L' => width = if width == b'l' { b'q' } else { b },
                b'0'..=b'9' | b'.' | b'-' | b'+' | b' ' | b'#' | b'\'' | b'$' => {}
                _ => {
                    let kind = match b {
                        b'i' | b'u' | b'x' | b'X' | b'o' | b'c' => b'd',
                        b'e' | b'E' | b'F' | b'g' | b'G' | b'a' | b'A' => b'f',
                        other => other,
                    };
                    found.push(Conversion { kind, width });
                    break;
                }
            }
        }
    }
    found
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn fmtcheck(suspect: *const c_char, known: *const c_char) -> *const c_char {
    if suspect.is_null() {
        return known;
    }
    let (wanted, given) = unsafe { (CStr::from_ptr(known), CStr::from_ptr(suspect)) };
    let (wanted, given) = (conversions(wanted), conversions(given));
    let safe = given.len() <= wanted.len() && given == wanted[..given.len()] && given.iter().all(|c| c.kind != b'n');
    if safe { suspect } else { known }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn sigabbrev_np(number: c_int) -> *const c_char {
    crate::signal::sets::short_name(number)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn sigdescr_np(number: c_int) -> *const c_char {
    match crate::signal::sets::short_name(number).is_null() {
        true => core::ptr::null(),
        false => crate::signal::strsignal(number),
    }
}
