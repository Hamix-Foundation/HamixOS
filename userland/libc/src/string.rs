use core::ffi::{CStr, c_char, c_int, c_void};

use hxmem::Native;

unsafe fn at(s: *const c_char, i: usize) -> u8 {
    unsafe { s.cast::<u8>().add(i).read() }
}

unsafe fn length(s: *const c_char) -> usize {
    unsafe { hxmem::text_length::<Native>(s.cast()) }
}

fn position(base: *const c_char, at: Option<usize>) -> *mut c_char {
    at.map_or(core::ptr::null_mut(), |i| unsafe { base.add(i) }.cast_mut())
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn strnlen(s: *const c_char, limit: usize) -> usize {
    unsafe { hxmem::find_byte::<Native>(s.cast(), 0, limit) }.unwrap_or(limit)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn strcmp(a: *const c_char, b: *const c_char) -> c_int {
    unsafe { strncmp(a, b, usize::MAX) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn strncmp(a: *const c_char, b: *const c_char, limit: usize) -> c_int {
    unsafe { hxmem::compare_text::<Native>(a.cast(), b.cast(), limit) as c_int }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn strchr(s: *const c_char, c: c_int) -> *mut c_char {
    let found = unsafe { hxmem::find_byte_or_end::<Native>(s.cast(), c as u8) };
    match unsafe { *found } == c as u8 {
        true => found.cast_mut().cast(),
        false => core::ptr::null_mut(),
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn strrchr(s: *const c_char, c: c_int) -> *mut c_char {
    position(s, unsafe {
        hxmem::find_last_byte::<Native>(s.cast(), c as u8, length(s) + 1)
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn memchr(s: *const c_void, c: c_int, n: usize) -> *mut c_void {
    position(s.cast(), unsafe { hxmem::find_byte::<Native>(s.cast(), c as u8, n) }).cast()
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn strlcpy(dst: *mut c_char, src: *const c_char, size: usize) -> usize {
    let len = unsafe { length(src) };
    if size > 0 {
        let n = len.min(size - 1);
        unsafe {
            core::ptr::copy_nonoverlapping(src, dst, n);
            *dst.add(n) = 0;
        }
    }
    len
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn strlcat(dst: *mut c_char, src: *const c_char, size: usize) -> usize {
    let used = unsafe { strnlen(dst, size) };
    if used == size {
        return size + unsafe { length(src) };
    }
    used + unsafe { strlcpy(dst.add(used), src, size - used) }
}

pub fn message(e: c_int) -> &'static CStr {
    use crate::errno::*;
    match e {
        0 => c"No error",
        EPERM => c"Operation not permitted",
        ENOENT => c"No such file or directory",
        ESRCH => c"No such process",
        EINTR => c"Interrupted system call",
        EIO => c"Input/output error",
        ENXIO => c"Device not configured",
        E2BIG => c"Argument list too long",
        ENOEXEC => c"Exec format error",
        EBADF => c"Bad file descriptor",
        ECHILD => c"No child processes",
        EDEADLK => c"Resource deadlock avoided",
        ENOMEM => c"Cannot allocate memory",
        EACCES => c"Permission denied",
        EFAULT => c"Bad address",
        ENOTBLK => c"Block device required",
        EBUSY => c"Device busy",
        EEXIST => c"File exists",
        EXDEV => c"Cross-device link",
        ENODEV => c"Operation not supported by device",
        ENOTDIR => c"Not a directory",
        EISDIR => c"Is a directory",
        EINVAL => c"Invalid argument",
        ENFILE => c"Too many open files in system",
        EMFILE => c"Too many open files",
        ENOTTY => c"Inappropriate ioctl for device",
        ETXTBSY => c"Text file busy",
        EFBIG => c"File too large",
        ENOSPC => c"No space left on device",
        ESPIPE => c"Illegal seek",
        EROFS => c"Read-only file system",
        EMLINK => c"Too many links",
        EPIPE => c"Broken pipe",
        EDOM => c"Numerical argument out of domain",
        ERANGE => c"Result too large",
        EAGAIN => c"Resource temporarily unavailable",
        EINPROGRESS => c"Operation now in progress",
        EALREADY => c"Operation already in progress",
        ENOTSOCK => c"Socket operation on non-socket",
        EDESTADDRREQ => c"Destination address required",
        EMSGSIZE => c"Message too long",
        EPROTOTYPE => c"Protocol wrong type for socket",
        ENOPROTOOPT => c"Protocol not available",
        EPROTONOSUPPORT => c"Protocol not supported",
        ESOCKTNOSUPPORT => c"Socket type not supported",
        ENOTSUP => c"Operation not supported",
        EPFNOSUPPORT => c"Protocol family not supported",
        EAFNOSUPPORT => c"Address family not supported by protocol family",
        EADDRINUSE => c"Address already in use",
        EADDRNOTAVAIL => c"Can't assign requested address",
        ENETDOWN => c"Network is down",
        ENETUNREACH => c"Network is unreachable",
        ENETRESET => c"Network dropped connection on reset",
        ECONNABORTED => c"Software caused connection abort",
        ECONNRESET => c"Connection reset by peer",
        ENOBUFS => c"No buffer space available",
        EISCONN => c"Socket is already connected",
        ENOTCONN => c"Socket is not connected",
        ESHUTDOWN => c"Can't send after socket shutdown",
        ETOOMANYREFS => c"Too many references: can't splice",
        ETIMEDOUT => c"Operation timed out",
        ECONNREFUSED => c"Connection refused",
        ELOOP => c"Too many levels of symbolic links",
        ENAMETOOLONG => c"File name too long",
        EHOSTDOWN => c"Host is down",
        EHOSTUNREACH => c"No route to host",
        ENOTEMPTY => c"Directory not empty",
        EPROCLIM => c"Too many processes",
        EUSERS => c"Too many users",
        EDQUOT => c"Disc quota exceeded",
        ESTALE => c"Stale NFS file handle",
        EREMOTE => c"Too many levels of remote in path",
        EBADRPC => c"RPC struct is bad",
        ERPCMISMATCH => c"RPC version wrong",
        EPROGUNAVAIL => c"RPC program not available",
        EPROGMISMATCH => c"Program version wrong",
        EPROCUNAVAIL => c"Bad procedure for program",
        ENOLCK => c"No locks available",
        ENOSYS => c"Function not implemented",
        EFTYPE => c"Inappropriate file type or format",
        EAUTH => c"Authentication error",
        ENEEDAUTH => c"Need authenticator",
        EIDRM => c"Identifier removed",
        ENOMSG => c"No message of desired type",
        EOVERFLOW => c"Value too large to be stored in data type",
        ECANCELED => c"Operation canceled",
        EILSEQ => c"Illegal byte sequence",
        ENOATTR => c"Attribute not found",
        EDOOFUS => c"Programming error",
        EBADMSG => c"Bad message",
        EMULTIHOP => c"Multihop attempted",
        ENOLINK => c"Link has been severed",
        EPROTO => c"Protocol error",
        ENOTCAPABLE => c"Capabilities insufficient",
        ECAPMODE => c"Not permitted in capability mode",
        ENOTRECOVERABLE => c"State not recoverable",
        EOWNERDEAD => c"Previous owner died",
        EINTEGRITY => c"Integrity check failed",
        _ => c"Unknown error",
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn strerror(e: c_int) -> *mut c_char {
    message(e).as_ptr().cast_mut()
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn strerror_r(e: c_int, buf: *mut c_char, size: usize) -> c_int {
    let text = message(e).to_bytes_with_nul();
    if buf.is_null() || size < text.len() {
        return crate::errno::ERANGE;
    }
    unsafe { core::ptr::copy_nonoverlapping(text.as_ptr(), buf.cast::<u8>(), text.len()) };
    0
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn strcpy(dst: *mut c_char, src: *const c_char) -> *mut c_char {
    let n = unsafe { length(src) };
    unsafe { core::ptr::copy_nonoverlapping(src, dst, n + 1) };
    dst
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn strcat(dst: *mut c_char, src: *const c_char) -> *mut c_char {
    let used = unsafe { length(dst) };
    unsafe { strcpy(dst.add(used), src) };
    dst
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn strndup(src: *const c_char, limit: usize) -> *mut c_char {
    let n = unsafe { strnlen(src, limit) };
    let p = crate::malloc::heap_bytes(n + 1).cast::<c_char>();
    if !p.is_null() {
        unsafe {
            core::ptr::copy_nonoverlapping(src, p, n);
            *p.add(n) = 0;
        }
    }
    p
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn strdup(src: *const c_char) -> *mut c_char {
    unsafe { strndup(src, usize::MAX) }
}

const SET_WORDS: usize = 256 / u64::BITS as usize;

struct ByteSet([u64; SET_WORDS]);

impl ByteSet {
    fn of(bytes: &[u8]) -> Self {
        let mut words = [0; SET_WORDS];
        for &b in bytes {
            words[usize::from(b) / 64] |= 1 << (b % 64);
        }
        Self(words)
    }

    fn contains(&self, b: u8) -> bool {
        self.0[usize::from(b) / 64] >> (b % 64) & 1 != 0
    }
}

unsafe fn span(s: *const c_char, set: *const c_char, inside: bool) -> usize {
    let set = ByteSet::of(unsafe { CStr::from_ptr(set) }.to_bytes());
    let mut i = 0;
    loop {
        let b = unsafe { at(s, i) };
        if b == 0 || set.contains(b) != inside {
            return i;
        }
        i += 1;
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn strspn(s: *const c_char, set: *const c_char) -> usize {
    unsafe { span(s, set, true) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn strcspn(s: *const c_char, set: *const c_char) -> usize {
    unsafe { span(s, set, false) }
}

pub(crate) fn find_in(bytes: &[u8], wanted: u8) -> Option<usize> {
    unsafe { hxmem::find_byte::<Native>(bytes.as_ptr(), wanted, bytes.len()) }
}

const SHORT_NEEDLE: usize = 8;

fn maximal_suffix(needle: &[u8], reversed: bool) -> (usize, usize) {
    let (mut start, mut candidate, mut offset, mut period) = (0, 1, 0, 1);
    while candidate + offset < needle.len() {
        let (next, best) = (needle[candidate + offset], needle[start + offset]);
        if next == best {
            if offset + 1 == period {
                candidate += period;
                offset = 0;
            } else {
                offset += 1;
            }
        } else if (next < best) != reversed {
            candidate += offset + 1;
            offset = 0;
            period = candidate - start;
        } else {
            start = candidate;
            candidate += 1;
            offset = 0;
            period = 1;
        }
    }
    (start, period)
}

fn two_way(hay: &[u8], needle: &[u8]) -> Option<usize> {
    let length = needle.len();
    let last = hay.len().checked_sub(length)?;
    let (forward, backward) = (maximal_suffix(needle, false), maximal_suffix(needle, true));
    let (split, period) = if forward.0 >= backward.0 { forward } else { backward };
    let periodic = needle.get(period..period + split) == Some(&needle[..split]);
    let shift = match periodic {
        true => period,
        false => split.max(length - split) + 1,
    };
    let (mut at, mut known) = (0, 0);
    while at <= last {
        if known == 0 {
            at += find_in(&hay[at + split..=last + split], needle[split])?;
        }
        let mut right = split.max(known);
        while right < length && needle[right] == hay[at + right] {
            right += 1;
        }
        if right < length {
            at += right - split + 1;
            known = 0;
            continue;
        }
        let mut left = split;
        while left > known && needle[left - 1] == hay[at + left - 1] {
            left -= 1;
        }
        if left <= known {
            return Some(at);
        }
        at += shift;
        known = if periodic { length - period } else { 0 };
    }
    None
}

fn find(hay: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.len() > SHORT_NEEDLE {
        return two_way(hay, needle);
    }
    let (&first, rest) = needle.split_first()?;
    let starts = hay.len().checked_sub(rest.len())?;
    let mut from = 0;
    while from < starts {
        from += find_in(&hay[from..starts], first)?;
        if hay[from + 1..].starts_with(rest) {
            return Some(from);
        }
        from += 1;
    }
    None
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn strstr(hay: *const c_char, needle: *const c_char) -> *mut c_char {
    let hay_bytes = unsafe { CStr::from_ptr(hay) }.to_bytes();
    let needle = unsafe { CStr::from_ptr(needle) }.to_bytes();
    if needle.is_empty() {
        return hay.cast_mut();
    }
    position(hay, find(hay_bytes, needle))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn stpcpy(dst: *mut c_char, src: *const c_char) -> *mut c_char {
    let n = unsafe { length(src) };
    unsafe {
        core::ptr::copy_nonoverlapping(src, dst, n + 1);
        dst.add(n)
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn stpncpy(dst: *mut c_char, src: *const c_char, limit: usize) -> *mut c_char {
    let n = unsafe { strnlen(src, limit) };
    unsafe {
        core::ptr::copy_nonoverlapping(src, dst, n);
        core::ptr::write_bytes(dst.add(n), 0, limit - n);
        dst.add(n)
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn strncpy(dst: *mut c_char, src: *const c_char, limit: usize) -> *mut c_char {
    unsafe { stpncpy(dst, src, limit) };
    dst
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn strncat(dst: *mut c_char, src: *const c_char, limit: usize) -> *mut c_char {
    unsafe {
        let end = dst.add(length(dst));
        let n = strnlen(src, limit);
        core::ptr::copy_nonoverlapping(src, end, n);
        end.add(n).write(0);
    }
    dst
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn strpbrk(s: *const c_char, set: *const c_char) -> *mut c_char {
    let at_stop = unsafe { strcspn(s, set) };
    match unsafe { at(s, at_stop) } {
        0 => core::ptr::null_mut(),
        _ => unsafe { s.add(at_stop) }.cast_mut(),
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn strchrnul(s: *const c_char, c: c_int) -> *mut c_char {
    unsafe { hxmem::find_byte_or_end::<Native>(s.cast(), c as u8) }
        .cast_mut()
        .cast()
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn strsep(cursor: *mut *mut c_char, delimiters: *const c_char) -> *mut c_char {
    let token = unsafe { *cursor };
    if token.is_null() {
        return token;
    }
    let stop = unsafe { token.add(strcspn(token, delimiters)) };
    unsafe {
        *cursor = match stop.read() {
            0 => core::ptr::null_mut(),
            _ => {
                stop.write(0);
                stop.add(1)
            }
        };
    }
    token
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn strtok_r(s: *mut c_char, delimiters: *const c_char, saved: *mut *mut c_char) -> *mut c_char {
    let start = if s.is_null() { unsafe { *saved } } else { s };
    if start.is_null() {
        return start;
    }
    let token = unsafe { start.add(strspn(start, delimiters)) };
    if unsafe { token.read() } == 0 {
        unsafe { *saved = core::ptr::null_mut() };
        return core::ptr::null_mut();
    }
    let stop = unsafe { token.add(strcspn(token, delimiters)) };
    unsafe {
        *saved = match stop.read() {
            0 => core::ptr::null_mut(),
            _ => {
                stop.write(0);
                stop.add(1)
            }
        };
    }
    token
}

#[thread_local]
static mut TOKENS: *mut c_char = core::ptr::null_mut();

#[unsafe(no_mangle)]
pub unsafe extern "C" fn strtok(s: *mut c_char, delimiters: *const c_char) -> *mut c_char {
    unsafe { strtok_r(s, delimiters, &raw mut TOKENS) }
}

fn folded(b: u8) -> c_int {
    c_int::from(b.to_ascii_lowercase())
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn strncasecmp(a: *const c_char, b: *const c_char, limit: usize) -> c_int {
    for i in 0..limit {
        let (x, y) = unsafe { (folded(at(a, i)), folded(at(b, i))) };
        if x != y || x == 0 {
            return x - y;
        }
    }
    0
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn strcasecmp(a: *const c_char, b: *const c_char) -> c_int {
    unsafe { strncasecmp(a, b, usize::MAX) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn strcoll(a: *const c_char, b: *const c_char) -> c_int {
    unsafe { strcmp(a, b) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn strxfrm(dst: *mut c_char, src: *const c_char, size: usize) -> usize {
    let n = unsafe { length(src) };
    if n < size {
        unsafe { core::ptr::copy_nonoverlapping(src, dst, n + 1) };
    }
    n
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn memrchr(s: *const c_void, c: c_int, n: usize) -> *mut c_void {
    position(s.cast(), unsafe {
        hxmem::find_last_byte::<Native>(s.cast(), c as u8, n)
    })
    .cast()
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn memmem(
    hay: *const c_void,
    hay_len: usize,
    needle: *const c_void,
    needle_len: usize,
) -> *mut c_void {
    if needle_len == 0 {
        return hay.cast_mut();
    }
    if needle_len > hay_len {
        return core::ptr::null_mut();
    }
    let hay_bytes = unsafe { core::slice::from_raw_parts(hay.cast::<u8>(), hay_len) };
    let needle = unsafe { core::slice::from_raw_parts(needle.cast::<u8>(), needle_len) };
    position(hay.cast(), find(hay_bytes, needle)).cast()
}

#[unsafe(no_mangle)]
pub extern "C" fn strerror_l(e: c_int, _locale: *mut c_void) -> *mut c_char {
    strerror(e)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rawmemchr(s: *const c_void, c: c_int) -> *mut c_void {
    unsafe { memchr(s, c, usize::MAX - s as usize) }
}
