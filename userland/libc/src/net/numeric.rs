use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use core::ffi::{CStr, c_char, c_int};
use core::ptr;

use super::interfaces::SockaddrDl;
use super::{AF_INET, AF_INET6, InAddr, SockaddrIn, SockaddrIn6, copy_text, format_ipv4, format_ipv6, parse_ipv6};
use crate::errno::{self, EAFNOSUPPORT, EINVAL, EMSGSIZE, ENOENT, Errno};
use crate::path::c_bytes;

const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
const PAD: u8 = b'=';
const V4_BITS: c_int = 32;
const V6_BITS: c_int = 128;
const FIRST_RESERVED_PORT: u16 = 600;
const PORT_RESERVED: u16 = 1024;
const LINK_TEXT_BYTES: usize = 64;

fn encode(data: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(data.len().div_ceil(3) * 4);
    for group in data.chunks(3) {
        let bits = (0..3).fold(0u32, |all, i| all << 8 | u32::from(group.get(i).copied().unwrap_or(0)));
        for at in 0..4 {
            out.push(match at <= group.len() {
                true => ALPHABET[(bits >> (18 - 6 * at)) as usize & 0x3f],
                false => PAD,
            });
        }
    }
    out
}

fn decode(text: &[u8]) -> Option<Vec<u8>> {
    let mut significant = text.iter().copied().filter(|b| !b.is_ascii_whitespace()).peekable();
    let mut out = Vec::with_capacity(text.len() / 4 * 3);
    while significant.peek().is_some() {
        let group: Vec<u8> = significant.by_ref().take(4).collect();
        let used = group.iter().take_while(|&&b| b != PAD).count();
        if group.len() != 4 || used < 2 || group[used..].iter().any(|&b| b != PAD) {
            return None;
        }
        let mut bits = 0u32;
        for &b in &group[..used] {
            bits = bits << 6 | ALPHABET.iter().position(|&a| a == b)? as u32;
        }
        bits <<= 6 * (4 - used);
        let [_, octets @ ..] = bits.to_be_bytes();
        if octets[used - 1..].iter().any(|&b| b != 0) || (used < 4 && significant.peek().is_some()) {
            return None;
        }
        out.extend(&octets[..used - 1]);
    }
    Some(out)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn b64_ntop(data: *const u8, length: usize, out: *mut c_char, size: usize) -> c_int {
    let data = match length {
        0 => &[],
        _ => unsafe { core::slice::from_raw_parts(data, length) },
    };
    let text = encode(data);
    if text.len() >= size {
        return -1;
    }
    unsafe {
        ptr::copy_nonoverlapping(text.as_ptr(), out.cast(), text.len());
        out.add(text.len()).write(0);
    }
    text.len() as c_int
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn b64_pton(text: *const c_char, out: *mut u8, size: usize) -> c_int {
    let Some(data) = decode(unsafe { CStr::from_ptr(text) }.to_bytes()) else {
        return -1;
    };
    if !out.is_null() {
        if data.len() > size {
            return -1;
        }
        unsafe { ptr::copy_nonoverlapping(data.as_ptr(), out, data.len()) };
    }
    data.len() as c_int
}

fn trimmed_v4(octets: [u8; 4], bits: c_int) -> String {
    let shown = (bits as usize).div_ceil(8).max(1);
    let mut text = String::new();
    for (at, octet) in octets.iter().take(shown).enumerate() {
        if at > 0 {
            text.push('.');
        }
        text.push_str(&format!("{octet}"));
    }
    text
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn inet_net_ntop(
    family: c_int,
    network: *const u8,
    bits: c_int,
    out: *mut c_char,
    size: usize,
) -> *mut c_char {
    let octets = |count: usize| {
        let mut copy = [0; 16];
        let used = (bits as usize).div_ceil(8).min(count);
        unsafe { ptr::copy_nonoverlapping(network, copy.as_mut_ptr(), used) };
        copy
    };
    let text = match family {
        AF_INET if (0..=V4_BITS).contains(&bits) => {
            let [a, b, c, d, ..] = octets(4);
            Ok(format!("{}/{bits}", trimmed_v4([a, b, c, d], bits)))
        }
        AF_INET6 if (0..=V6_BITS).contains(&bits) => Ok(format!("{}/{bits}", format_ipv6(octets(16)))),
        AF_INET | AF_INET6 => Err(Errno(EINVAL)),
        _ => Err(Errno(EAFNOSUPPORT)),
    };
    match text {
        Ok(text) if copy_text(&text, out, size) => out,
        Ok(_) => {
            errno::set(Errno(EMSGSIZE));
            ptr::null_mut()
        }
        Err(e) => {
            errno::set(e);
            ptr::null_mut()
        }
    }
}

fn decimal(text: &[u8], most: c_int) -> Option<c_int> {
    let value: c_int = core::str::from_utf8(text).ok()?.parse().ok()?;
    let plain = text.iter().all(u8::is_ascii_digit);
    (plain && value <= most).then_some(value)
}

fn class_bits(first: u8) -> c_int {
    match first {
        0..=127 => 8,
        128..=191 => 16,
        192..=223 => 24,
        224..=239 => 4,
        _ => V4_BITS,
    }
}

fn parse_network(family: c_int, text: &[u8]) -> Result<(Vec<u8>, c_int), Errno> {
    let bad = Errno(ENOENT);
    let (address, bits) = match text.iter().position(|&b| b == b'/') {
        Some(at) => (&text[..at], Some(&text[at + 1..])),
        None => (text, None),
    };
    match family {
        AF_INET => {
            let octets = address
                .split(|&b| b == b'.')
                .map(|part| decimal(part, 255).map(|v| v as u8))
                .collect::<Option<Vec<u8>>>()
                .filter(|octets| octets.len() <= 4)
                .ok_or(bad)?;
            let bits = match bits {
                Some(bits) => decimal(bits, V4_BITS).ok_or(bad)?,
                None => class_bits(octets[0]).max(octets.len() as c_int * 8),
            };
            let mut octets = octets;
            octets.resize(octets.len().max((bits as usize).div_ceil(8)), 0);
            Ok((octets, bits))
        }
        AF_INET6 => {
            let bits = bits.map_or(Some(V6_BITS), |bits| decimal(bits, V6_BITS)).ok_or(bad)?;
            Ok((parse_ipv6(address).ok_or(bad)?.to_vec(), bits))
        }
        _ => Err(Errno(EAFNOSUPPORT)),
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn inet_net_pton(family: c_int, text: *const c_char, out: *mut u8, size: usize) -> c_int {
    let parsed = c_bytes(text).and_then(|text| parse_network(family, text));
    errno::status(parsed.and_then(|(octets, bits)| {
        let used = match family {
            AF_INET => octets.len(),
            _ => (bits as usize).div_ceil(8),
        };
        if used > size {
            return Err(Errno(EMSGSIZE));
        }
        unsafe { ptr::copy_nonoverlapping(octets.as_ptr(), out, used) };
        Ok(bits)
    }))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn inet_neta(network: u32, out: *mut c_char, size: usize) -> *mut c_char {
    let shown = network.to_be_bytes().into_iter().skip_while(|&b| b == 0);
    let parts: Vec<String> = shown.map(|b| format!("{b}")).collect();
    let text = match parts.is_empty() {
        true => format_ipv4([0; 4]),
        false => parts.join("."),
    };
    match copy_text(&text, out, size) {
        true => out,
        false => {
            errno::set(Errno(EMSGSIZE));
            ptr::null_mut()
        }
    }
}

static mut LINK_TEXT: [u8; LINK_TEXT_BYTES] = [0; LINK_TEXT_BYTES];

#[unsafe(no_mangle)]
pub unsafe extern "C" fn link_ntoa(address: *const SockaddrDl) -> *mut c_char {
    let (name, hardware) = unsafe { &*address }.parts();
    let octets: Vec<String> = hardware.iter().map(|b| format!("{b:x}")).collect();
    let separator = if name.is_empty() || octets.is_empty() { "" } else { ":" };
    let text = format!("{}{separator}{}", String::from_utf8_lossy(name), octets.join("."));
    let out = (&raw mut LINK_TEXT).cast::<c_char>();
    copy_text(&text, out, LINK_TEXT_BYTES);
    out
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn link_addr(text: *const c_char, out: *mut SockaddrDl) {
    let text = unsafe { CStr::from_ptr(text) }.to_bytes();
    let (name, hardware) = match text.iter().position(|&b| b == b':') {
        Some(at) => (&text[..at], &text[at + 1..]),
        None if text.contains(&b'.') => (&text[..0], text),
        None => (text, &text[..0]),
    };
    let octet = |part: &[u8]| {
        let digits = core::str::from_utf8(part).ok()?;
        u8::from_str_radix(digits, 16).ok()
    };
    let octets: Vec<u8> = hardware.split(|b| b".:-".contains(b)).filter_map(octet).collect();
    unsafe { &mut *out }.set_parts(name, &octets);
}

fn bind_reserved(fd: c_int, family: c_int, mut bind: impl FnMut(u16) -> c_int) -> c_int {
    if !matches!(family, AF_INET | AF_INET6) || fd < 0 {
        return errno::status(Err(Errno(EAFNOSUPPORT)));
    }
    let span = u32::from(PORT_RESERVED - FIRST_RESERVED_PORT);
    let start = crate::random::arc4random_uniform(span);
    for step in 0..span {
        let port = FIRST_RESERVED_PORT + ((start + step) % span) as u16;
        match bind(port) {
            0 => return 0,
            _ if errno::get() == errno::EADDRINUSE => {}
            failed => return failed,
        }
    }
    -1
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn bindresvport(fd: c_int, address: *mut SockaddrIn) -> c_int {
    let mut own = SockaddrIn::default();
    let chosen = unsafe { address.as_mut() }.unwrap_or(&mut own);
    chosen.sin_len = size_of::<SockaddrIn>() as u8;
    chosen.sin_family = AF_INET as u8;
    let length = size_of::<SockaddrIn>() as u32;
    if chosen.sin_port != 0 {
        return super::socket::bind(fd, ptr::from_mut(chosen).cast(), length);
    }
    bind_reserved(fd, AF_INET, |port| {
        chosen.sin_port = port.to_be();
        super::socket::bind(fd, ptr::from_mut(chosen).cast(), length)
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rresvport_af(port: *mut c_int, family: c_int) -> c_int {
    let fd = super::socket::socket(family, super::inet::SOCK_STREAM, 0);
    if fd < 0 {
        return fd;
    }
    let bound = bind_reserved(fd, family, |number| {
        unsafe { port.write(c_int::from(number)) };
        match family {
            AF_INET => {
                let address = SockaddrIn {
                    sin_len: size_of::<SockaddrIn>() as u8,
                    sin_family: AF_INET as u8,
                    sin_port: number.to_be(),
                    sin_addr: InAddr { s_addr: 0 },
                    ..SockaddrIn::default()
                };
                let length = size_of::<SockaddrIn>() as u32;
                super::socket::bind(fd, (&raw const address).cast(), length)
            }
            _ => {
                let address = SockaddrIn6 {
                    sin6_len: size_of::<SockaddrIn6>() as u8,
                    sin6_family: AF_INET6 as u8,
                    sin6_port: number.to_be(),
                    ..SockaddrIn6::default()
                };
                let length = size_of::<SockaddrIn6>() as u32;
                super::socket::bind(fd, (&raw const address).cast(), length)
            }
        }
    });
    match bound {
        0 => fd,
        failed => {
            crate::unistd::close(fd);
            failed
        }
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rresvport(port: *mut c_int) -> c_int {
    unsafe { rresvport_af(port, AF_INET) }
}
