use core::ffi::{CStr, c_char, c_int, c_void};
use core::ptr;

use alloc::boxed::Box;
use alloc::ffi::CString;
use alloc::format;
use alloc::vec::Vec;

use super::InAddr;
use super::address::parse_legacy_ipv4;
use super::interfaces::interface_names;
use super::netdb::{HostEnt, h_errno, resolve_host};
use crate::errno::{self, ENOBUFS, ENOTSOCK, Errno};
use crate::path::c_bytes;

const INADDR_NONE: u32 = u32::MAX;
const ETHER_BYTES: usize = 6;
const ETHER_TEXT: usize = 18;
const TRY_AGAIN: c_int = 2;
const NO_RECOVERY: c_int = 3;
const NO_DATA: c_int = 4;

#[unsafe(no_mangle)]
pub extern "C" fn hstrerror(error: c_int) -> *const c_char {
    match error {
        0 => c"Resolver Error 0 (no error)",
        super::netdb::HOST_NOT_FOUND => c"Unknown host",
        TRY_AGAIN => c"Host name lookup failure",
        NO_RECOVERY => c"Unknown server error",
        NO_DATA => c"No address associated with name",
        _ => c"Unknown resolver error",
    }
    .as_ptr()
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn herror(prefix: *const c_char) {
    let reason = unsafe { CStr::from_ptr(hstrerror(h_errno)) }.to_bytes();
    let line = match c_bytes(prefix) {
        Ok(text) if !text.is_empty() => [text, b": ", reason, b"\n"].concat(),
        _ => [reason, b"\n"].concat(),
    };
    unsafe { crate::unistd::write(crate::unistd::STDERR_FILENO, line.as_ptr().cast(), line.len()) };
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn gethostbyname2(name: *const c_char, family: c_int) -> *mut HostEnt {
    resolve_host(name, family)
}

fn class_shift(address: u32) -> u32 {
    match address >> 24 {
        0..128 => 24,
        128..192 => 16,
        _ => 8,
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn inet_network(text: *const c_char) -> u32 {
    let Ok(text) = c_bytes(text) else {
        return INADDR_NONE;
    };
    let parts = text.split(|&b| b == b'.').count();
    if parts > ETHER_BYTES - 2 {
        return INADDR_NONE;
    }
    let mut value = 0u32;
    for part in text.split(|&b| b == b'.') {
        match parse_legacy_ipv4(part).map(u32::from_be_bytes) {
            Some(byte @ 0..=255) => value = value << 8 | byte,
            _ => return INADDR_NONE,
        }
    }
    value
}

#[unsafe(no_mangle)]
pub extern "C" fn inet_makeaddr(network: u32, local: u32) -> InAddr {
    let shift = match network {
        0..128 => 24,
        128..0x1_0000 => 16,
        0x1_0000..0x100_0000 => 8,
        _ => 0,
    };
    let host = local & ((1u32 << shift) - 1);
    InAddr {
        s_addr: (network << shift | host).to_be(),
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn inet_lnaof(address: InAddr) -> u32 {
    let address = u32::from_be(address.s_addr);
    address & ((1 << class_shift(address)) - 1)
}

#[unsafe(no_mangle)]
pub extern "C" fn inet_netof(address: InAddr) -> u32 {
    let address = u32::from_be(address.s_addr);
    address >> class_shift(address)
}

#[repr(C)]
pub struct EtherAddr {
    octet: [u8; ETHER_BYTES],
}

#[thread_local]
static mut ETHER_ADDRESS: EtherAddr = EtherAddr {
    octet: [0; ETHER_BYTES],
};
#[thread_local]
static mut ETHER_NAME: [c_char; ETHER_TEXT] = [0; ETHER_TEXT];

fn parse_ether(text: &[u8]) -> Option<[u8; ETHER_BYTES]> {
    let mut octets = [0; ETHER_BYTES];
    let mut parts = text.trim_ascii_end().split(|&b| b == b':');
    for octet in &mut octets {
        let part = parts.next().filter(|p| (1..=2).contains(&p.len()))?;
        *octet = u8::from_str_radix(core::str::from_utf8(part).ok()?, 16).ok()?;
    }
    parts.next().is_none().then_some(octets)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ether_aton_r(text: *const c_char, out: *mut EtherAddr) -> *mut EtherAddr {
    match c_bytes(text).ok().and_then(parse_ether) {
        Some(octet) => {
            unsafe { out.write(EtherAddr { octet }) };
            out
        }
        None => ptr::null_mut(),
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ether_aton(text: *const c_char) -> *mut EtherAddr {
    unsafe { ether_aton_r(text, &raw mut ETHER_ADDRESS) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ether_ntoa_r(address: *const EtherAddr, out: *mut c_char) -> *mut c_char {
    let [a, b, c, d, e, f] = unsafe { (*address).octet };
    let text = format!("{a:02x}:{b:02x}:{c:02x}:{d:02x}:{e:02x}:{f:02x}");
    super::copy_text(&text, out, ETHER_TEXT);
    out
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ether_ntoa(address: *const EtherAddr) -> *mut c_char {
    unsafe { ether_ntoa_r(address, (&raw mut ETHER_NAME).cast()) }
}

#[repr(C)]
pub struct IfNameIndex {
    if_index: u32,
    if_name: *mut c_char,
}

#[unsafe(no_mangle)]
pub extern "C" fn if_nameindex() -> *mut IfNameIndex {
    let named = interface_names().into_iter().zip(1u32..);
    let mut list: Vec<IfNameIndex> = named
        .filter_map(|(name, if_index)| {
            let if_name = CString::new(name).ok()?.into_raw();
            Some(IfNameIndex { if_index, if_name })
        })
        .collect();
    if list.try_reserve_exact(1).is_err() {
        errno::set(Errno(ENOBUFS));
        return ptr::null_mut();
    }
    list.push(IfNameIndex {
        if_index: 0,
        if_name: ptr::null_mut(),
    });
    Box::into_raw(list.into_boxed_slice()).cast()
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn if_freenameindex(list: *mut IfNameIndex) {
    if list.is_null() {
        return;
    }
    let mut count = 1;
    unsafe {
        while !(*list.add(count - 1)).if_name.is_null() {
            drop(CString::from_raw((*list.add(count - 1)).if_name));
            count += 1;
        }
        drop(Box::from_raw(ptr::slice_from_raw_parts_mut(list, count)));
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn sockatmark(fd: c_int) -> c_int {
    errno::status(crate::stat::of_fd(fd).and_then(|status| match status.kind {
        hxproto::vfs::KIND_SOCKET => Ok(0),
        _ => Err(Errno(ENOTSOCK)),
    }))
}

const SENDFILE_CHUNK: usize = 16384;

#[repr(C)]
pub struct SendfileHeaders {
    headers: *mut crate::uio::Iovec,
    header_count: c_int,
    trailers: *mut crate::uio::Iovec,
    trailer_count: c_int,
}

fn send_whole(socket: c_int, mut data: &[u8], sent: &mut i64) -> Result<(), Errno> {
    while !data.is_empty() {
        match unsafe { crate::unistd::write(socket, data.as_ptr().cast(), data.len()) } {
            n if n < 0 => return Err(Errno(errno::get())),
            n => {
                *sent += n as i64;
                data = &data[n as usize..];
            }
        }
    }
    Ok(())
}

fn send_vectors(socket: c_int, vectors: *mut crate::uio::Iovec, count: c_int, sent: &mut i64) -> Result<(), Errno> {
    let data = crate::uio::gather(crate::uio::vectors(vectors, count)?)?;
    send_whole(socket, &data, sent)
}

fn send_file(
    file: c_int,
    socket: c_int,
    mut offset: i64,
    length: usize,
    extra: Option<&SendfileHeaders>,
    sent: &mut i64,
) -> Result<c_int, Errno> {
    if crate::stat::of_fd(socket)?.kind != hxproto::vfs::KIND_SOCKET {
        return Err(Errno(ENOTSOCK));
    }
    if let Some(extra) = extra.filter(|e| !e.headers.is_null()) {
        send_vectors(socket, extra.headers, extra.header_count, sent)?;
    }
    let mut left = if length == 0 { usize::MAX } else { length };
    let mut chunk = alloc::vec![0u8; SENDFILE_CHUNK];
    while left > 0 {
        let wanted = left.min(chunk.len());
        let read = unsafe { crate::unistd::pread(file, chunk.as_mut_ptr().cast::<c_void>(), wanted, offset) };
        let read = usize::try_from(read).map_err(|_| Errno(errno::get()))?;
        if read == 0 {
            break;
        }
        send_whole(socket, &chunk[..read], sent)?;
        offset += read as i64;
        left -= read;
    }
    if let Some(extra) = extra.filter(|e| !e.trailers.is_null()) {
        send_vectors(socket, extra.trailers, extra.trailer_count, sent)?;
    }
    Ok(0)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn sendfile(
    file: c_int,
    socket: c_int,
    offset: i64,
    length: usize,
    extra: *const SendfileHeaders,
    sent: *mut i64,
    _flags: c_int,
) -> c_int {
    let mut total = 0;
    let done = send_file(file, socket, offset, length, unsafe { extra.as_ref() }, &mut total);
    if !sent.is_null() {
        unsafe { sent.write(total) };
    }
    errno::status(done)
}
