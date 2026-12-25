mod address;
mod conversations;
pub mod extras;
mod hosts;
mod inet;
pub mod interfaces;
pub mod message;
pub mod names;
mod netdb;
pub mod numeric;
pub mod resolver;
mod socket;
pub(crate) use inet::forget_service;

use core::ffi::{CStr, c_char, c_int};
use core::ptr;

use crate::errno::{EAFNOSUPPORT, ENOSPC, Errno};

pub use conversations::conversations;
pub use socket::{read_socket, write_socket};

pub use address::{format_ipv4, format_ipv6, parse_ipv4, parse_ipv6};

pub const AF_UNSPEC: c_int = 0;
pub const AF_UNIX: c_int = 1;
pub const AF_INET: c_int = 2;
pub const AF_INET6: c_int = 28;

pub const IPV4_TEXT: usize = 16;
pub const IPV6_TEXT: usize = 46;

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct InAddr {
    pub s_addr: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct SockaddrIn {
    pub sin_len: u8,
    pub sin_family: u8,
    pub sin_port: u16,
    pub sin_addr: InAddr,
    pub sin_zero: [u8; 8],
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct SockaddrIn6 {
    pub sin6_len: u8,
    pub sin6_family: u8,
    pub sin6_port: u16,
    pub sin6_flowinfo: u32,
    pub sin6_addr: [u8; 16],
    pub sin6_scope_id: u32,
}

#[unsafe(no_mangle)]
pub extern "C" fn htonl(v: u32) -> u32 {
    v.to_be()
}

#[unsafe(no_mangle)]
pub extern "C" fn htons(v: u16) -> u16 {
    v.to_be()
}

#[unsafe(no_mangle)]
pub extern "C" fn ntohl(v: u32) -> u32 {
    u32::from_be(v)
}

#[unsafe(no_mangle)]
pub extern "C" fn ntohs(v: u16) -> u16 {
    u16::from_be(v)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn inet_pton(family: c_int, text: *const c_char, out: *mut u8) -> c_int {
    let text = unsafe { CStr::from_ptr(text) }.to_bytes();
    let write = |bytes: &[u8]| unsafe { ptr::copy_nonoverlapping(bytes.as_ptr(), out, bytes.len()) };
    match family {
        AF_INET => parse_ipv4(text).map(|a| write(&a)).is_some() as c_int,
        AF_INET6 => parse_ipv6(text).map(|a| write(&a)).is_some() as c_int,
        _ => {
            crate::errno::set(Errno(EAFNOSUPPORT));
            -1
        }
    }
}

pub(crate) fn copy_text(text: &str, out: *mut c_char, size: usize) -> bool {
    if out.is_null() || text.len() >= size {
        return false;
    }
    unsafe {
        ptr::copy_nonoverlapping(text.as_ptr(), out.cast::<u8>(), text.len());
        *out.add(text.len()) = 0;
    }
    true
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn inet_ntop(family: c_int, source: *const u8, out: *mut c_char, size: u32) -> *const c_char {
    let text = match family {
        AF_INET => format_ipv4(unsafe { source.cast::<[u8; 4]>().read_unaligned() }),
        AF_INET6 => format_ipv6(unsafe { source.cast::<[u8; 16]>().read_unaligned() }),
        _ => {
            crate::errno::set(Errno(EAFNOSUPPORT));
            return ptr::null();
        }
    };
    match copy_text(&text, out, size as usize) {
        true => out,
        false => {
            crate::errno::set(Errno(ENOSPC));
            ptr::null()
        }
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn inet_aton(text: *const c_char, out: *mut InAddr) -> c_int {
    match address::parse_legacy_ipv4(unsafe { CStr::from_ptr(text) }.to_bytes()) {
        Some(a) => {
            if !out.is_null() {
                unsafe {
                    out.write(InAddr {
                        s_addr: u32::from_ne_bytes(a),
                    })
                };
            }
            1
        }
        None => 0,
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn inet_addr(text: *const c_char) -> u32 {
    address::parse_legacy_ipv4(unsafe { CStr::from_ptr(text) }.to_bytes()).map_or(u32::MAX, u32::from_ne_bytes)
}

static mut NTOA: [u8; IPV4_TEXT] = [0; IPV4_TEXT];

#[unsafe(no_mangle)]
pub extern "C" fn inet_ntoa(address: InAddr) -> *mut c_char {
    let text = format_ipv4(address.s_addr.to_ne_bytes());
    let buffer = &raw mut NTOA;
    copy_text(&text, buffer.cast(), IPV4_TEXT);
    buffer.cast()
}

#[unsafe(no_mangle)]
pub static in6addr_any: [u8; 16] = [0; 16];

#[unsafe(no_mangle)]
pub static in6addr_loopback: [u8; 16] = [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1];

#[unsafe(no_mangle)]
pub unsafe extern "C" fn inet_ntoa_r(address: InAddr, out: *mut c_char, room: u32) -> *mut c_char {
    let text = format_ipv4(address.s_addr.to_ne_bytes());
    if out.is_null() || text.len() >= room as usize {
        crate::errno::set(Errno(crate::errno::ERANGE));
        return core::ptr::null_mut();
    }
    copy_text(&text, out, room as usize);
    out
}
