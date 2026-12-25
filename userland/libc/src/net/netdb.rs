use alloc::boxed::Box;
use alloc::vec::Vec;
use core::ffi::{CStr, c_char, c_int};
use core::ptr;
use core::sync::atomic::{AtomicUsize, Ordering};

use super::interfaces::links;
use super::{AF_INET, AF_INET6, AF_UNSPEC, InAddr, SockaddrIn, SockaddrIn6, copy_text, format_ipv4, format_ipv6};
use super::{parse_ipv4, parse_ipv6};
use crate::accounts::{Packer, checked, reentrant};
use crate::errno::Errno;

pub const AI_PASSIVE: c_int = 0x1;
pub const AI_CANONNAME: c_int = 0x2;
pub const AI_NUMERICHOST: c_int = 0x4;
pub const AI_NUMERICSERV: c_int = 0x8;

pub const EAI_AGAIN: c_int = 2;
pub const EAI_BADFLAGS: c_int = 3;
pub const EAI_FAIL: c_int = 4;
pub const EAI_FAMILY: c_int = 5;
pub const EAI_MEMORY: c_int = 6;
pub const EAI_NONAME: c_int = 8;
pub const EAI_SERVICE: c_int = 9;
pub const EAI_SOCKTYPE: c_int = 10;
pub const EAI_SYSTEM: c_int = 11;
pub const EAI_OVERFLOW: c_int = 14;

pub const NI_NUMERICHOST: c_int = 0x2;
pub const NI_NAMEREQD: c_int = 0x4;
pub const NI_NUMERICSERV: c_int = 0x8;
pub const NI_DGRAM: c_int = 0x10;

const SOCK_STREAM: c_int = 1;
const SOCK_DGRAM: c_int = 2;
const IPPROTO_TCP: c_int = 6;
const IPPROTO_UDP: c_int = 17;
const KNOWN_FLAGS: c_int = 0x1 | 0x2 | 0x4 | 0x8 | 0x100 | 0x400 | 0x800;
const HOSTS: &CStr = c"/etc/hosts";
const SERVICES: &CStr = c"/etc/services";
const PROTOCOLS: &CStr = c"/etc/protocols";

#[repr(C)]
pub struct AddrInfo {
    ai_flags: c_int,
    ai_family: c_int,
    ai_socktype: c_int,
    ai_protocol: c_int,
    ai_addrlen: u32,
    ai_canonname: *mut c_char,
    ai_addr: *mut u8,
    ai_next: *mut AddrInfo,
}

#[repr(C)]
struct Node {
    info: AddrInfo,
    address: [u8; size_of::<SockaddrIn6>()],
    canonical: Vec<u8>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Ip {
    V4([u8; 4]),
    V6([u8; 16]),
}

impl Ip {
    pub(super) fn family(self) -> c_int {
        match self {
            Self::V4(_) => AF_INET,
            Self::V6(_) => AF_INET6,
        }
    }

    pub(super) fn parse(text: &[u8]) -> Option<Self> {
        parse_ipv4(text)
            .map(Self::V4)
            .or_else(|| parse_ipv6(text).map(Self::V6))
    }
}

pub(super) fn fields(line: &[u8]) -> impl Iterator<Item = &[u8]> {
    let line = line.split(|&b| b == b'#').next().unwrap_or(line);
    line.split(|b| b.is_ascii_whitespace()).filter(|f| !f.is_empty())
}

pub(super) fn table(path: &CStr) -> Vec<u8> {
    crate::accounts::read_file(path).unwrap_or_default()
}

fn hosts_by_name(name: &[u8]) -> (Vec<Ip>, Option<Vec<u8>>) {
    let text = table(HOSTS);
    let mut found = Vec::new();
    let mut canonical = None;
    for line in text.split(|&b| b == b'\n') {
        let mut f = fields(line);
        let (Some(address), Some(first)) = (f.next(), f.next()) else {
            continue;
        };
        let names = core::iter::once(first).chain(f);
        if names.into_iter().any(|n| n.eq_ignore_ascii_case(name))
            && let Some(ip) = Ip::parse(address)
        {
            canonical.get_or_insert_with(|| first.to_vec());
            found.push(ip);
        }
    }
    (found, canonical)
}

pub(super) fn host_by_address(ip: Ip) -> Option<Vec<u8>> {
    let text = table(HOSTS);
    text.split(|&b| b == b'\n').find_map(|line| {
        let mut f = fields(line);
        let (address, name) = (f.next()?, f.next()?);
        (Ip::parse(address)? == ip).then(|| name.to_vec())
    })
}

fn service_port(name: &[u8], protocol: &[u8]) -> Option<u16> {
    let text = table(SERVICES);
    text.split(|&b| b == b'\n').find_map(|line| {
        let mut f = fields(line);
        let (service, port_proto) = (f.next()?, f.next()?);
        let mut pp = port_proto.split(|&b| b == b'/');
        let (port, proto) = (pp.next()?, pp.next()?);
        let named = service == name || f.any(|alias| alias == name);
        (named && proto == protocol).then(|| core::str::from_utf8(port).ok()?.parse().ok())?
    })
}

fn service_name(port: u16, protocol: &[u8]) -> Option<Vec<u8>> {
    let text = table(SERVICES);
    let wanted = alloc::format!("{port}/");
    text.split(|&b| b == b'\n').find_map(|line| {
        let mut f = fields(line);
        let (service, port_proto) = (f.next()?, f.next()?);
        let rest = port_proto.strip_prefix(wanted.as_bytes())?;
        (rest == protocol).then(|| service.to_vec())
    })
}

fn kinds(socktype: c_int, protocol: c_int) -> Result<Vec<(c_int, c_int)>, c_int> {
    match (socktype, protocol) {
        (0, 0) => Ok(Vec::from([(SOCK_STREAM, IPPROTO_TCP), (SOCK_DGRAM, IPPROTO_UDP)])),
        (0, IPPROTO_TCP) | (SOCK_STREAM, 0 | IPPROTO_TCP) => Ok(Vec::from([(SOCK_STREAM, IPPROTO_TCP)])),
        (0, IPPROTO_UDP) | (SOCK_DGRAM, 0 | IPPROTO_UDP) => Ok(Vec::from([(SOCK_DGRAM, IPPROTO_UDP)])),
        (SOCK_STREAM | SOCK_DGRAM, _) => Err(EAI_SERVICE),
        _ => Err(EAI_SOCKTYPE),
    }
}

fn protocol_name(protocol: c_int) -> &'static [u8] {
    match protocol {
        IPPROTO_UDP => b"udp",
        _ => b"tcp",
    }
}

fn port_of(service: Option<&[u8]>, protocol: c_int, numeric_only: bool) -> Result<u16, c_int> {
    let Some(service) = service else {
        return Ok(0);
    };
    if let Some(port) = core::str::from_utf8(service).ok().and_then(|s| s.parse::<u16>().ok()) {
        return Ok(port);
    }
    if numeric_only {
        return Err(EAI_NONAME);
    }
    service_port(service, protocol_name(protocol)).ok_or(EAI_SERVICE)
}

pub(super) fn addresses(node: Option<&[u8]>, flags: c_int) -> Result<(Vec<Ip>, Option<Vec<u8>>), c_int> {
    let Some(node) = node else {
        return Ok(match flags & AI_PASSIVE != 0 {
            true => (Vec::from([Ip::V6([0; 16]), Ip::V4([0; 4])]), None),
            false => (Vec::from([Ip::V6(loopback6()), Ip::V4([127, 0, 0, 1])]), None),
        });
    };
    if let Some(ip) = Ip::parse(node) {
        return Ok((Vec::from([ip]), Some(node.to_vec())));
    }
    if flags & AI_NUMERICHOST != 0 {
        return Err(EAI_NONAME);
    }
    let (mut found, canonical) = hosts_by_name(node);
    if found.is_empty() && node.eq_ignore_ascii_case(b"localhost") {
        found = Vec::from([Ip::V6(loopback6()), Ip::V4([127, 0, 0, 1])]);
    }
    if found.is_empty() {
        found = resolve(node);
    }
    match found.is_empty() {
        true => Err(EAI_NONAME),
        false => Ok((found, canonical.or_else(|| Some(node.to_vec())))),
    }
}

fn resolve(node: &[u8]) -> Vec<Ip> {
    let Some(host) = hxproto::Bytes::from_slice(node) else {
        return Vec::new();
    };
    let Ok(resolved) = super::inet::service().and_then(|net| net.resolve(host).map_err(Errno::from)) else {
        return Vec::new();
    };
    resolved
        .addresses()
        .map(|a| match a.family {
            hxproto::net::FAMILY_V6 => Ip::V6(a.v6_octets()),
            _ => Ip::V4(a.v4_octets()),
        })
        .collect()
}

fn loopback6() -> [u8; 16] {
    let mut a = [0; 16];
    a[15] = 1;
    a
}

fn encode(ip: Ip, port: u16, out: &mut [u8; size_of::<SockaddrIn6>()]) -> u32 {
    match ip {
        Ip::V4(a) => {
            let sa = SockaddrIn {
                sin_len: size_of::<SockaddrIn>() as u8,
                sin_family: AF_INET as u8,
                sin_port: port.to_be(),
                sin_addr: InAddr {
                    s_addr: u32::from_ne_bytes(a),
                },
                sin_zero: [0; 8],
            };
            unsafe { out.as_mut_ptr().cast::<SockaddrIn>().write_unaligned(sa) };
            size_of::<SockaddrIn>() as u32
        }
        Ip::V6(a) => {
            let sa = SockaddrIn6 {
                sin6_len: size_of::<SockaddrIn6>() as u8,
                sin6_family: AF_INET6 as u8,
                sin6_port: port.to_be(),
                sin6_flowinfo: 0,
                sin6_addr: a,
                sin6_scope_id: 0,
            };
            unsafe { out.as_mut_ptr().cast::<SockaddrIn6>().write_unaligned(sa) };
            size_of::<SockaddrIn6>() as u32
        }
    }
}

fn optional(text: *const c_char) -> Option<&'static [u8]> {
    (!text.is_null()).then(|| unsafe { CStr::from_ptr(text) }.to_bytes())
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn getaddrinfo(
    node: *const c_char,
    service: *const c_char,
    hints: *const AddrInfo,
    out: *mut *mut AddrInfo,
) -> c_int {
    let (node, service) = (optional(node), optional(service));
    let (flags, family, socktype, protocol) = match unsafe { hints.as_ref() } {
        Some(h) => (h.ai_flags, h.ai_family, h.ai_socktype, h.ai_protocol),
        None => (0, AF_UNSPEC, 0, 0),
    };
    if out.is_null() || flags & !KNOWN_FLAGS != 0 {
        return EAI_BADFLAGS;
    }
    if !matches!(family, AF_UNSPEC | AF_INET | AF_INET6) {
        return EAI_FAMILY;
    }
    if node.is_none() && service.is_none() {
        return EAI_NONAME;
    }
    let kinds = match kinds(socktype, protocol) {
        Ok(k) => k,
        Err(e) => return e,
    };
    let (ips, canonical) = match addresses(node, flags) {
        Ok(found) => found,
        Err(e) => return e,
    };
    let mut nodes: Vec<Box<Node>> = Vec::new();
    for ip in ips
        .into_iter()
        .filter(|ip| family == AF_UNSPEC || ip.family() == family)
    {
        for &(kind, proto) in &kinds {
            let port = match port_of(service, proto, flags & AI_NUMERICSERV != 0) {
                Ok(p) => p,
                Err(e) => return e,
            };
            let mut node = Box::new(Node {
                info: AddrInfo {
                    ai_flags: flags,
                    ai_family: ip.family(),
                    ai_socktype: kind,
                    ai_protocol: proto,
                    ai_addrlen: 0,
                    ai_canonname: ptr::null_mut(),
                    ai_addr: ptr::null_mut(),
                    ai_next: ptr::null_mut(),
                },
                address: [0; size_of::<SockaddrIn6>()],
                canonical: Vec::new(),
            });
            node.info.ai_addrlen = encode(ip, port, &mut node.address);
            node.info.ai_addr = node.address.as_mut_ptr();
            if nodes.is_empty()
                && flags & AI_CANONNAME != 0
                && let Some(name) = &canonical
            {
                node.canonical = name.clone();
                node.canonical.push(0);
                node.info.ai_canonname = node.canonical.as_mut_ptr().cast();
            }
            nodes.push(node);
        }
    }
    if nodes.is_empty() {
        return EAI_NONAME;
    }
    let mut next: *mut AddrInfo = ptr::null_mut();
    for mut node in nodes.into_iter().rev() {
        node.info.ai_next = next;
        next = Box::into_raw(node).cast();
    }
    unsafe { out.write(next) };
    0
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn freeaddrinfo(mut list: *mut AddrInfo) {
    while !list.is_null() {
        let node = unsafe { Box::from_raw(list.cast::<Node>()) };
        list = node.info.ai_next;
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn gai_strerror(error: c_int) -> *const c_char {
    let text: &CStr = match error {
        0 => c"Success",
        EAI_AGAIN => c"Temporary failure in name resolution",
        EAI_BADFLAGS => c"Invalid value for ai_flags",
        EAI_FAIL => c"Non-recoverable failure in name resolution",
        EAI_FAMILY => c"ai_family not supported",
        EAI_MEMORY => c"Memory allocation failure",
        EAI_NONAME => c"hostname nor servname provided, or not known",
        EAI_SERVICE => c"servname not supported for ai_socktype",
        EAI_SOCKTYPE => c"ai_socktype not supported",
        EAI_SYSTEM => c"System error returned in errno",
        EAI_OVERFLOW => c"Argument buffer overflow",
        _ => c"Unknown error",
    };
    text.as_ptr()
}

fn decode(address: *const u8, len: u32) -> Option<(Ip, u16)> {
    if address.is_null() || len < 2 {
        return None;
    }
    let family = c_int::from(unsafe { *address.add(1) });
    match family {
        AF_INET if len as usize >= size_of::<SockaddrIn>() => {
            let sa = unsafe { address.cast::<SockaddrIn>().read_unaligned() };
            Some((Ip::V4(sa.sin_addr.s_addr.to_ne_bytes()), u16::from_be(sa.sin_port)))
        }
        AF_INET6 if len as usize >= size_of::<SockaddrIn6>() => {
            let sa = unsafe { address.cast::<SockaddrIn6>().read_unaligned() };
            Some((Ip::V6(sa.sin6_addr), u16::from_be(sa.sin6_port)))
        }
        _ => None,
    }
}

fn numeric(ip: Ip) -> alloc::string::String {
    match ip {
        Ip::V4(a) => format_ipv4(a),
        Ip::V6(a) => format_ipv6(a),
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn getnameinfo(
    address: *const u8,
    len: u32,
    host: *mut c_char,
    host_len: u32,
    service: *mut c_char,
    service_len: u32,
    flags: c_int,
) -> c_int {
    let Some((ip, port)) = decode(address, len) else {
        return EAI_FAMILY;
    };
    if !host.is_null() && host_len > 0 {
        let named = (flags & NI_NUMERICHOST == 0).then(|| host_by_address(ip)).flatten();
        if named.is_none() && flags & NI_NAMEREQD != 0 {
            return EAI_NONAME;
        }
        let text = named
            .and_then(|n| alloc::string::String::from_utf8(n).ok())
            .unwrap_or_else(|| numeric(ip));
        if !copy_text(&text, host, host_len as usize) {
            return EAI_OVERFLOW;
        }
    }
    if !service.is_null() && service_len > 0 {
        let protocol: &[u8] = if flags & NI_DGRAM != 0 { b"udp" } else { b"tcp" };
        let named = (flags & NI_NUMERICSERV == 0)
            .then(|| service_name(port, protocol))
            .flatten();
        let text = named
            .and_then(|n| alloc::string::String::from_utf8(n).ok())
            .unwrap_or_else(|| alloc::format!("{port}"));
        if !copy_text(&text, service, service_len as usize) {
            return EAI_OVERFLOW;
        }
    }
    0
}

#[repr(C)]
pub struct HostEnt {
    pub(super) h_name: *mut c_char,
    pub(super) h_aliases: *mut *mut c_char,
    pub(super) h_addrtype: c_int,
    pub(super) h_length: c_int,
    pub(super) h_addr_list: *mut *mut c_char,
}

#[repr(C)]
pub struct ServEnt {
    s_name: *mut c_char,
    s_aliases: *mut *mut c_char,
    s_port: c_int,
    s_proto: *mut c_char,
}

#[repr(C)]
pub struct ProtoEnt {
    p_name: *mut c_char,
    p_aliases: *mut *mut c_char,
    p_proto: c_int,
}

pub const HOST_NOT_FOUND: c_int = 1;

#[unsafe(no_mangle)]
pub static mut h_errno: c_int = 0;

struct HostStore {
    name: Vec<u8>,
    address: [u8; 16],
    list: [*mut c_char; 2],
    aliases: [*mut c_char; 1],
    entry: HostEnt,
}

static mut HOST: HostStore = HostStore {
    name: Vec::new(),
    address: [0; 16],
    list: [ptr::null_mut(); 2],
    aliases: [ptr::null_mut(); 1],
    entry: HostEnt {
        h_name: ptr::null_mut(),
        h_aliases: ptr::null_mut(),
        h_addrtype: 0,
        h_length: 0,
        h_addr_list: ptr::null_mut(),
    },
};

pub fn resolve_host(name: *const c_char, family: c_int) -> *mut HostEnt {
    let Some(name) = optional(name) else {
        return host_not_found();
    };
    let found = addresses(Some(name), 0).ok().and_then(|(ips, canonical)| {
        let ip = ips.into_iter().find(|ip| ip.family() == family)?;
        Some((canonical.unwrap_or_else(|| name.to_vec()), ip))
    });
    found.map_or_else(host_not_found, |(name, ip)| fill_host(&name, ip))
}

pub(super) fn fill_host(name: &[u8], ip: Ip) -> *mut HostEnt {
    let store = unsafe { &mut *ptr::addr_of_mut!(HOST) };
    store.name = name.to_vec();
    store.name.push(0);
    let (family, length) = match ip {
        Ip::V4(a) => {
            store.address[..4].copy_from_slice(&a);
            (AF_INET, 4)
        }
        Ip::V6(a) => {
            store.address = a;
            (AF_INET6, 16)
        }
    };
    store.list = [store.address.as_mut_ptr().cast(), ptr::null_mut()];
    store.aliases = [ptr::null_mut()];
    store.entry = HostEnt {
        h_name: store.name.as_mut_ptr().cast(),
        h_aliases: store.aliases.as_mut_ptr(),
        h_addrtype: family,
        h_length: length,
        h_addr_list: store.list.as_mut_ptr(),
    };
    &raw mut store.entry
}

fn host_not_found() -> *mut HostEnt {
    unsafe { h_errno = HOST_NOT_FOUND };
    ptr::null_mut()
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn gethostbyname(name: *const c_char) -> *mut HostEnt {
    resolve_host(name, AF_INET)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn gethostbyaddr(address: *const u8, len: u32, family: c_int) -> *mut HostEnt {
    let ip = match (family, len) {
        (AF_INET, 4) => Ip::V4(unsafe { address.cast::<[u8; 4]>().read_unaligned() }),
        (AF_INET6, 16) => Ip::V6(unsafe { address.cast::<[u8; 16]>().read_unaligned() }),
        _ => return host_not_found(),
    };
    match host_by_address(ip) {
        Some(name) => fill_host(&name, ip),
        None => host_not_found(),
    }
}

struct ServiceStore {
    name: Vec<u8>,
    protocol: Vec<u8>,
    aliases: [*mut c_char; 1],
    entry: ServEnt,
}

static mut SERVICE: ServiceStore = ServiceStore {
    name: Vec::new(),
    protocol: Vec::new(),
    aliases: [ptr::null_mut(); 1],
    entry: ServEnt {
        s_name: ptr::null_mut(),
        s_aliases: ptr::null_mut(),
        s_port: 0,
        s_proto: ptr::null_mut(),
    },
};

fn fill_service(name: &[u8], port: u16, protocol: &[u8]) -> *mut ServEnt {
    let store = unsafe { &mut *ptr::addr_of_mut!(SERVICE) };
    store.name = name.to_vec();
    store.name.push(0);
    store.protocol = protocol.to_vec();
    store.protocol.push(0);
    store.aliases = [ptr::null_mut()];
    store.entry = ServEnt {
        s_name: store.name.as_mut_ptr().cast(),
        s_aliases: store.aliases.as_mut_ptr(),
        s_port: c_int::from(port.to_be()),
        s_proto: store.protocol.as_mut_ptr().cast(),
    };
    &raw mut store.entry
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn getservbyname(name: *const c_char, protocol: *const c_char) -> *mut ServEnt {
    let (Some(name), protocol) = (optional(name), optional(protocol).unwrap_or(b"tcp")) else {
        return ptr::null_mut();
    };
    match service_port(name, protocol) {
        Some(port) => fill_service(name, port, protocol),
        None => ptr::null_mut(),
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn getservbyport(port: c_int, protocol: *const c_char) -> *mut ServEnt {
    let protocol = optional(protocol).unwrap_or(b"tcp");
    let port = u16::from_be(port as u16);
    match service_name(port, protocol) {
        Some(name) => fill_service(&name, port, protocol),
        None => ptr::null_mut(),
    }
}

fn pack_service(
    name: &[u8],
    port: u16,
    protocol: &[u8],
    out: *mut ServEnt,
    buf: *mut c_char,
    size: usize,
) -> Result<bool, Errno> {
    let out = checked(out, buf)?;
    let mut packer = Packer { at: buf, left: size };
    let aliases = packer.pointers(0)?;
    unsafe { aliases.write(ptr::null_mut()) };
    *out = ServEnt {
        s_name: packer.text(name)?,
        s_aliases: aliases,
        s_port: c_int::from(port.to_be()),
        s_proto: packer.text(protocol)?,
    };
    Ok(true)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn getservbyname_r(
    name: *const c_char,
    protocol: *const c_char,
    out: *mut ServEnt,
    buf: *mut c_char,
    size: usize,
    result: *mut *mut ServEnt,
) -> c_int {
    let protocol = optional(protocol).unwrap_or(b"tcp");
    let found = optional(name).and_then(|name| service_port(name, protocol).map(|port| (name, port)));
    let packed = found.map_or(Ok(false), |(name, port)| {
        pack_service(name, port, protocol, out, buf, size)
    });
    reentrant(packed, out, result)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn getservbyport_r(
    port: c_int,
    protocol: *const c_char,
    out: *mut ServEnt,
    buf: *mut c_char,
    size: usize,
    result: *mut *mut ServEnt,
) -> c_int {
    let protocol = optional(protocol).unwrap_or(b"tcp");
    let port = u16::from_be(port as u16);
    let packed =
        service_name(port, protocol).map_or(Ok(false), |name| pack_service(&name, port, protocol, out, buf, size));
    reentrant(packed, out, result)
}

static NEXT_SERVICE: AtomicUsize = AtomicUsize::new(0);
static NEXT_PROTOCOL: AtomicUsize = AtomicUsize::new(0);

#[unsafe(no_mangle)]
pub extern "C" fn setservent(_stay_open: c_int) {
    NEXT_SERVICE.store(0, Ordering::Relaxed);
}

#[unsafe(no_mangle)]
pub extern "C" fn endservent() {
    NEXT_SERVICE.store(0, Ordering::Relaxed);
}

#[unsafe(no_mangle)]
pub extern "C" fn getservent() -> *mut ServEnt {
    let text = table(SERVICES);
    let entry = text
        .split(|&b| b == b'\n')
        .filter_map(|line| {
            let mut f = fields(line);
            let (name, port_proto) = (f.next()?, f.next()?);
            let slash = port_proto.iter().position(|&b| b == b'/')?;
            let port = core::str::from_utf8(&port_proto[..slash]).ok()?.parse().ok()?;
            Some((name, port, &port_proto[slash + 1..]))
        })
        .nth(NEXT_SERVICE.fetch_add(1, Ordering::Relaxed));
    match entry {
        Some((name, port, protocol)) => fill_service(name, port, protocol),
        None => ptr::null_mut(),
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn setprotoent(_stay_open: c_int) {
    NEXT_PROTOCOL.store(0, Ordering::Relaxed);
}

#[unsafe(no_mangle)]
pub extern "C" fn endprotoent() {
    NEXT_PROTOCOL.store(0, Ordering::Relaxed);
}

#[unsafe(no_mangle)]
pub extern "C" fn getprotoent() -> *mut ProtoEnt {
    let wanted = NEXT_PROTOCOL.fetch_add(1, Ordering::Relaxed);
    let seen = core::cell::Cell::new(0);
    find_protocol(|_, _| seen.replace(seen.get() + 1) == wanted)
}

struct ProtocolStore {
    name: Vec<u8>,
    aliases: [*mut c_char; 1],
    entry: ProtoEnt,
}

static mut PROTOCOL: ProtocolStore = ProtocolStore {
    name: Vec::new(),
    aliases: [ptr::null_mut(); 1],
    entry: ProtoEnt {
        p_name: ptr::null_mut(),
        p_aliases: ptr::null_mut(),
        p_proto: 0,
    },
};

fn protocol_where(matches: impl Fn(&[u8], c_int) -> bool) -> Option<(Vec<u8>, c_int)> {
    table(PROTOCOLS).split(|&b| b == b'\n').find_map(|line| {
        let mut f = fields(line);
        let (name, number) = (f.next()?, f.next()?);
        let number: c_int = core::str::from_utf8(number).ok()?.parse().ok()?;
        matches(name, number).then(|| (name.to_vec(), number))
    })
}

fn pack_protocol(
    matches: impl Fn(&[u8], c_int) -> bool,
    out: *mut ProtoEnt,
    buf: *mut c_char,
    size: usize,
) -> Result<bool, Errno> {
    let Some((name, number)) = protocol_where(matches) else {
        return Ok(false);
    };
    let out = checked(out, buf)?;
    let mut packer = Packer { at: buf, left: size };
    let aliases = packer.pointers(0)?;
    unsafe { aliases.write(ptr::null_mut()) };
    *out = ProtoEnt {
        p_name: packer.text(&name)?,
        p_aliases: aliases,
        p_proto: number,
    };
    Ok(true)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn getprotobyname_r(
    name: *const c_char,
    out: *mut ProtoEnt,
    buf: *mut c_char,
    size: usize,
    result: *mut *mut ProtoEnt,
) -> c_int {
    let wanted = optional(name);
    let packed = pack_protocol(|name, _| Some(name) == wanted, out, buf, size);
    reentrant(packed, out, result)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn getprotobynumber_r(
    number: c_int,
    out: *mut ProtoEnt,
    buf: *mut c_char,
    size: usize,
    result: *mut *mut ProtoEnt,
) -> c_int {
    reentrant(pack_protocol(|_, n| n == number, out, buf, size), out, result)
}

fn find_protocol(matches: impl Fn(&[u8], c_int) -> bool) -> *mut ProtoEnt {
    let Some((name, number)) = protocol_where(matches) else {
        return ptr::null_mut();
    };
    let store = unsafe { &mut *ptr::addr_of_mut!(PROTOCOL) };
    store.name = name;
    store.name.push(0);
    store.aliases = [ptr::null_mut()];
    store.entry = ProtoEnt {
        p_name: store.name.as_mut_ptr().cast(),
        p_aliases: store.aliases.as_mut_ptr(),
        p_proto: number,
    };
    &raw mut store.entry
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn getprotobyname(name: *const c_char) -> *mut ProtoEnt {
    let Some(wanted) = optional(name) else {
        return ptr::null_mut();
    };
    find_protocol(|name, _| name == wanted)
}

#[unsafe(no_mangle)]
pub extern "C" fn getprotobynumber(number: c_int) -> *mut ProtoEnt {
    find_protocol(|_, n| n == number)
}

pub(super) fn name_servers() -> Vec<[u8; 4]> {
    links()
        .iter()
        .filter(|link| link.enabled && !link.dns.is_unspecified())
        .map(|link| link.dns.v4_octets())
        .collect()
}
