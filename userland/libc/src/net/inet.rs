use core::ffi::{c_int, c_void};
use core::mem::size_of;
use core::ptr;
use core::sync::atomic::{AtomicUsize, Ordering};

use hxproto::Cap;
use hxproto::net::{
    self, Address, DATAGRAM, ECHO, FAMILY_V4, FAMILY_V6, NET_DEVICE, OPTION_BROADCAST, OPTION_HOP_LIMIT,
    OPTION_KEEP_ALIVE, OPTION_KEEP_ALIVE_COUNT, OPTION_KEEP_ALIVE_INTERVAL, OPTION_LISTENING, OPTION_NO_DELAY,
    OPTION_RECEIVE_BUFFER, OPTION_REUSE_ADDRESS, OPTION_SEND_BUFFER, STREAM,
};
use hxproto::vfs::Stat;
use hxrt::ipc::Endpoint;
use hxrt::sys::abi::CPtr;

use crate::errno::{EAFNOSUPPORT, EFAULT, EINVAL, ENETDOWN, ENOPROTOOPT, EPROTONOSUPPORT, Errno};

use super::{AF_INET, AF_INET6, SockaddrIn, SockaddrIn6};

pub const SOCK_STREAM: c_int = 1;
pub const SOCK_DGRAM: c_int = 2;
const IPPROTO_TCP: c_int = 6;
const IPPROTO_UDP: c_int = 17;
const TCP_NODELAY: c_int = 1;
const TCP_KEEPIDLE: c_int = 0x100;
const TCP_KEEPINTVL: c_int = 0x200;
const TCP_KEEPCNT: c_int = 0x400;
const IPPROTO_IP: c_int = 0;
const IPPROTO_IPV6: c_int = 41;
const IPPROTO_ICMP: c_int = 1;
const IPPROTO_ICMPV6: c_int = 58;
const IP_TTL: c_int = 4;
const IPV6_UNICAST_HOPS: c_int = 4;
const IPV6_V6ONLY: c_int = 27;
const KEEPALIVE_SECONDS: u32 = 7200;
const NO_SERVICE: usize = usize::MAX;

static SERVICE: AtomicUsize = AtomicUsize::new(0);

pub fn service() -> Result<net::Client, Errno> {
    match SERVICE.load(Ordering::Acquire) {
        NO_SERVICE => Err(Errno(ENETDOWN)),
        0 => {
            let Some(cap) = hxrt::lookup(net::SERVICE) else {
                SERVICE.store(NO_SERVICE, Ordering::Release);
                return Err(Errno(ENETDOWN));
            };
            let client = net::Client::connect(Endpoint(cap)).map_err(Errno::from)?;
            SERVICE.store(cap, Ordering::Release);
            Ok(client)
        }
        cap => Ok(net::Client::adopt(Endpoint(cap))),
    }
}

pub fn forget_service() {
    SERVICE.store(NO_SERVICE, Ordering::Release);
}

pub fn socket(cap: CPtr) -> net::Client {
    net::Client::adopt(Endpoint(cap))
}

pub fn is_inet(stat: &Stat) -> bool {
    stat.device == NET_DEVICE
}

pub fn open(family: c_int, kind: c_int, protocol: c_int) -> Result<CPtr, Errno> {
    let family = match family {
        AF_INET => FAMILY_V4,
        AF_INET6 => FAMILY_V6,
        _ => return Err(Errno(EAFNOSUPPORT)),
    };
    let kind = match (kind, protocol) {
        (SOCK_STREAM, 0 | IPPROTO_TCP) => STREAM,
        (SOCK_DGRAM, 0 | IPPROTO_UDP) => DATAGRAM,
        (SOCK_DGRAM, IPPROTO_ICMP) if family == FAMILY_V4 => ECHO,
        (SOCK_DGRAM, IPPROTO_ICMPV6) if family == FAMILY_V6 => ECHO,
        _ => return Err(Errno(EPROTONOSUPPORT)),
    };
    match service()?.socket(kind, family)? {
        Cap::Slot(cap) => Ok(cap),
        Cap::Badge(_) => Err(Errno(EINVAL)),
    }
}

pub fn is_datagram(cap: CPtr) -> Result<bool, Errno> {
    Ok(socket(cap).kind()? != STREAM)
}

pub fn read_address(address: *const c_void, length: u32) -> Result<Address, Errno> {
    if address.is_null() {
        return Err(Errno(EFAULT));
    }
    let length = length as usize;
    if length < 2 {
        return Err(Errno(EINVAL));
    }
    let family = c_int::from(unsafe { address.cast::<u8>().add(1).read() });
    match family {
        AF_INET if length >= size_of::<SockaddrIn>() => {
            let a = unsafe { address.cast::<SockaddrIn>().read_unaligned() };
            Ok(Address::v4(a.sin_addr.s_addr.to_ne_bytes(), u16::from_be(a.sin_port)))
        }
        AF_INET6 if length >= size_of::<SockaddrIn6>() => {
            let a = unsafe { address.cast::<SockaddrIn6>().read_unaligned() };
            Ok(Address::v6(a.sin6_addr, u16::from_be(a.sin6_port)))
        }
        AF_INET | AF_INET6 => Err(Errno(EINVAL)),
        _ => Err(Errno(EAFNOSUPPORT)),
    }
}

pub fn write_address(address: &Address, out: *mut c_void, length: *mut u32) {
    if out.is_null() || length.is_null() {
        return;
    }
    let room = unsafe { length.read() } as usize;
    let (bytes, full) = match address.family {
        FAMILY_V6 => {
            let a = SockaddrIn6 {
                sin6_len: size_of::<SockaddrIn6>() as u8,
                sin6_family: AF_INET6 as u8,
                sin6_port: address.port.to_be(),
                sin6_addr: address.v6_octets(),
                ..SockaddrIn6::default()
            };
            (as_bytes(&a), size_of::<SockaddrIn6>())
        }
        _ => {
            let mut a = SockaddrIn {
                sin_len: size_of::<SockaddrIn>() as u8,
                sin_family: AF_INET as u8,
                sin_port: address.port.to_be(),
                ..SockaddrIn::default()
            };
            a.sin_addr.s_addr = u32::from_ne_bytes(address.v4_octets());
            (as_bytes(&a), size_of::<SockaddrIn>())
        }
    };
    unsafe {
        ptr::copy_nonoverlapping(bytes.as_ptr(), out.cast::<u8>(), room.min(full));
        length.write(full as u32);
    }
}

fn as_bytes<T: Copy>(value: &T) -> alloc::vec::Vec<u8> {
    let raw = unsafe { core::slice::from_raw_parts((value as *const T).cast::<u8>(), size_of::<T>()) };
    raw.to_vec()
}

pub fn connect(cap: CPtr, address: Address, wait: bool) -> Result<(), Errno> {
    Ok(socket(cap).connect_to(address, wait)?)
}

pub fn bind(cap: CPtr, address: Address) -> Result<(), Errno> {
    Ok(socket(cap).bind_to(address)?)
}

pub fn accept(cap: CPtr, wait: bool) -> Result<(CPtr, Address), Errno> {
    match socket(cap).accept(wait)? {
        (Cap::Slot(accepted), peer) => Ok((accepted, peer)),
        (Cap::Badge(_), _) => Err(Errno(EINVAL)),
    }
}

fn plain_option(level: c_int, name: c_int) -> Option<u8> {
    use super::socket::{SO_ACCEPTCONN, SO_BROADCAST, SO_RCVBUF, SO_REUSEADDR, SO_SNDBUF, SOL_SOCKET};
    Some(match (level, name) {
        (IPPROTO_TCP, TCP_NODELAY) => OPTION_NO_DELAY,
        (IPPROTO_TCP, TCP_KEEPIDLE) => OPTION_KEEP_ALIVE,
        (IPPROTO_TCP, TCP_KEEPINTVL) => OPTION_KEEP_ALIVE_INTERVAL,
        (IPPROTO_TCP, TCP_KEEPCNT) => OPTION_KEEP_ALIVE_COUNT,
        (IPPROTO_IP, IP_TTL) | (IPPROTO_IPV6, IPV6_UNICAST_HOPS) => OPTION_HOP_LIMIT,
        (SOL_SOCKET, SO_REUSEADDR) => OPTION_REUSE_ADDRESS,
        (SOL_SOCKET, SO_BROADCAST) => OPTION_BROADCAST,
        (SOL_SOCKET, SO_ACCEPTCONN) => OPTION_LISTENING,
        (SOL_SOCKET, SO_SNDBUF) => OPTION_SEND_BUFFER,
        (SOL_SOCKET, SO_RCVBUF) => OPTION_RECEIVE_BUFFER,
        _ => return None,
    })
}

pub fn option_value(cap: CPtr, level: c_int, name: c_int) -> Result<c_int, Errno> {
    let read = |wire| socket(cap).option(wire).map(|v| v as c_int).map_err(Errno::from);
    match (level, name) {
        (super::socket::SOL_SOCKET, super::socket::SO_KEEPALIVE) => {
            read(OPTION_KEEP_ALIVE).map(|seconds| c_int::from(seconds != 0))
        }
        (IPPROTO_IPV6, IPV6_V6ONLY) => Ok(1),
        _ => plain_option(level, name).ok_or(Errno(ENOPROTOOPT)).and_then(read),
    }
}

pub fn option(cap: CPtr, level: c_int, name: c_int, value: c_int) -> Result<(), Errno> {
    use super::socket::{SO_ACCEPTCONN, SO_KEEPALIVE, SO_RCVBUF, SO_SNDBUF, SOL_SOCKET};
    let (wire, value) = match (level, name) {
        (SOL_SOCKET, SO_KEEPALIVE) => (OPTION_KEEP_ALIVE, if value != 0 { KEEPALIVE_SECONDS } else { 0 }),
        (SOL_SOCKET, SO_SNDBUF | SO_RCVBUF) => return Ok(()),
        (SOL_SOCKET, SO_ACCEPTCONN) => return Err(Errno(ENOPROTOOPT)),
        (IPPROTO_IPV6, IPV6_V6ONLY) if value != 0 => return Ok(()),
        (IPPROTO_IPV6, IPV6_V6ONLY) => return Err(Errno(EINVAL)),
        _ => (
            plain_option(level, name).ok_or(Errno(ENOPROTOOPT))?,
            u32::try_from(value).map_err(|_| Errno(EINVAL))?,
        ),
    };
    Ok(socket(cap).set_option(wire, value)?)
}
