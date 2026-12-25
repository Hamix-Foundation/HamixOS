use std::ffi::{CStr, c_int, c_uint, c_void};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::os::fd::{FromRawFd, OwnedFd};

use crate::{Errno, Result, check, ffi};

const AF_INET: u8 = 2;
const AF_LINK: u8 = 18;
const AF_INET6: u8 = 28;
const SOCK_STREAM: c_int = 1;
const SOCK_DGRAM: c_int = 2;
const IPPROTO_IP: c_int = 0;
const IPPROTO_ICMP: c_int = 1;
const IPPROTO_IPV6: c_int = 41;
const IPPROTO_ICMPV6: c_int = 58;
const IP_TTL: c_int = 4;
const IPV6_UNICAST_HOPS: c_int = 4;
const IFF_UP: u32 = 0x1;
const IFF_LOOPBACK: u32 = 0x8;
const IFF_RUNNING: u32 = 0x40;
const NAME_BYTES: usize = 16;
const SIOCSIFFLAGS: std::ffi::c_ulong = 0x8020_6910;
const SIOCGIFFLAGS: std::ffi::c_ulong = 0xc020_6911;
const LINK_HEADER_BYTES: usize = 8;

#[derive(Clone, Copy)]
pub struct Network {
    pub address: IpAddr,
    pub prefix: u32,
}

pub struct Interface {
    pub name: String,
    pub up: bool,
    pub running: bool,
    pub loopback: bool,
    pub mtu: u32,
    pub hardware: Vec<u8>,
    pub networks: Vec<Network>,
    pub received: u64,
    pub sent: u64,
}

fn bytes<const N: usize>(address: *const c_void, offset: usize) -> [u8; N] {
    unsafe { address.cast::<u8>().add(offset).cast::<[u8; N]>().read_unaligned() }
}

fn family(address: *const c_void) -> Option<u8> {
    (!address.is_null()).then(|| bytes::<2>(address, 0)[1])
}

fn ip(address: *const c_void) -> Option<IpAddr> {
    match family(address)? {
        AF_INET => Some(Ipv4Addr::from(bytes::<4>(address, 4)).into()),
        AF_INET6 => Some(Ipv6Addr::from(bytes::<16>(address, 8)).into()),
        _ => None,
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Transport {
    Stream,
    Datagram,
    Echo,
}

pub struct Conversation {
    pub transport: Transport,
    pub state: c_int,
    pub received: u32,
    pub unsent: u32,
    pub local: SocketAddr,
    pub remote: SocketAddr,
}

impl Conversation {
    pub fn is_listening(&self) -> bool {
        self.state == ffi::KS_LISTEN
    }
}

fn endpoint(storage: &ffi::SockaddrStorage) -> Option<SocketAddr> {
    let address = (&raw const *storage).cast::<c_void>();
    let port = u16::from_be_bytes(bytes::<2>(address, 2));
    ip(address).map(|ip| SocketAddr::new(ip, port))
}

pub fn conversations() -> Result<Vec<Conversation>> {
    let raw = crate::system::sysctl("net.sockets")?;
    let entries = raw.as_chunks::<{ size_of::<ffi::KinfoSocket>() }>().0.iter();
    Ok(entries
        .filter_map(|raw| {
            let found = unsafe { raw.as_ptr().cast::<ffi::KinfoSocket>().read_unaligned() };
            Some(Conversation {
                transport: match found.kind {
                    SOCK_STREAM => Transport::Stream,
                    SOCK_DGRAM => Transport::Datagram,
                    _ => Transport::Echo,
                },
                state: found.state,
                received: found.received,
                unsent: found.unsent,
                local: endpoint(&found.local)?,
                remote: endpoint(&found.remote)?,
            })
        })
        .collect())
}

fn hardware(address: *const c_void) -> Vec<u8> {
    match family(address) {
        Some(AF_LINK) => {
            let [_, _, _, _, _, name, length, _] = bytes::<LINK_HEADER_BYTES>(address, 0);
            let start = LINK_HEADER_BYTES + usize::from(name);
            (start..start + usize::from(length))
                .map(|at| bytes::<1>(address, at)[0])
                .collect()
        }
        _ => Vec::new(),
    }
}

fn prefix(mask: IpAddr) -> u32 {
    match mask {
        IpAddr::V4(mask) => u32::from(mask).leading_ones(),
        IpAddr::V6(mask) => u128::from(mask).leading_ones(),
    }
}

pub fn interfaces() -> Result<Vec<Interface>> {
    let mut head = std::ptr::null_mut();
    check(unsafe { ffi::getifaddrs(&mut head) })?;
    let mut found: Vec<Interface> = Vec::new();
    let mut at = head;
    while let Some(entry) = unsafe { at.as_ref() } {
        let name = unsafe { CStr::from_ptr(entry.name) }.to_string_lossy().into_owned();
        if let Some(data) = unsafe { entry.data.as_ref() } {
            let is = |flag: u32| entry.flags & flag != 0;
            found.push(Interface {
                name,
                up: is(IFF_UP),
                running: is(IFF_RUNNING),
                loopback: is(IFF_LOOPBACK),
                mtu: data.mtu,
                hardware: hardware(entry.address),
                networks: Vec::new(),
                received: data.received,
                sent: data.sent,
            });
        } else if let (Some(address), Some(interface)) =
            (ip(entry.address), found.iter_mut().find(|known| known.name == name))
        {
            interface.networks.push(Network {
                address,
                prefix: ip(entry.netmask).map_or(0, prefix),
            });
        }
        at = entry.next;
    }
    unsafe { ffi::freeifaddrs(head) };
    Ok(found)
}

#[repr(C)]
struct FlagsRequest {
    name: [u8; NAME_BYTES],
    flags: [u16; 8],
}

pub fn set_up(name: &str, up: bool) -> Result<()> {
    if name.is_empty() || name.len() >= NAME_BYTES {
        return Err(crate::EINVAL);
    }
    let mut request = FlagsRequest {
        name: [0; NAME_BYTES],
        flags: [0; 8],
    };
    request.name[..name.len()].copy_from_slice(name.as_bytes());
    let fd = check(unsafe { ffi::socket(c_int::from(AF_INET), SOCK_DGRAM, 0) })?;
    let socket = unsafe { OwnedFd::from_raw_fd(fd) };
    check(unsafe { ffi::ioctl(fd, SIOCGIFFLAGS, &raw mut request) })?;
    let wanted = IFF_UP as u16;
    request.flags[0] = match up {
        true => request.flags[0] | wanted,
        false => request.flags[0] & !wanted,
    };
    let changed = check(unsafe { ffi::ioctl(fd, SIOCSIFFLAGS, &raw mut request) });
    drop(socket);
    changed.map(drop)
}

pub struct EchoSocket {
    socket: OwnedFd,
    request: u8,
    reply: u8,
}

fn socket_address(to: IpAddr) -> Vec<u8> {
    match to {
        IpAddr::V4(to) => [&[16, AF_INET, 0, 0][..], &to.octets(), &[0; 8]].concat(),
        IpAddr::V6(to) => [&[28, AF_INET6, 0, 0, 0, 0, 0, 0][..], &to.octets(), &[0; 4]].concat(),
    }
}

const ECHO_HEADER_BYTES: usize = 8;

impl EchoSocket {
    pub fn connect(to: IpAddr, hops: Option<u8>) -> Result<Self> {
        let (family, protocol, level, option, request, reply) = match to {
            IpAddr::V4(_) => (AF_INET, IPPROTO_ICMP, IPPROTO_IP, IP_TTL, 8, 0),
            IpAddr::V6(_) => (AF_INET6, IPPROTO_ICMPV6, IPPROTO_IPV6, IPV6_UNICAST_HOPS, 128, 129),
        };
        let fd = check(unsafe { ffi::socket(c_int::from(family), SOCK_DGRAM, protocol) })?;
        let socket = unsafe { OwnedFd::from_raw_fd(fd) };
        if let Some(hops) = hops.map(c_int::from) {
            let size = size_of::<c_int>() as c_uint;
            check(unsafe { ffi::setsockopt(fd, level, option, (&raw const hops).cast(), size) })?;
        }
        let address = socket_address(to);
        check(unsafe { ffi::connect(fd, address.as_ptr().cast(), address.len() as c_uint) })?;
        Ok(Self { socket, request, reply })
    }

    fn fd(&self) -> crate::fd::Fd {
        use std::os::fd::AsRawFd;
        self.socket.as_raw_fd()
    }

    pub fn send(&self, sequence: u16, payload: &[u8]) -> Result<()> {
        let [high, low] = sequence.to_be_bytes();
        let packet = [&[self.request, 0, 0, 0, 0, 0, high, low][..], payload].concat();
        crate::fd::write_all(self.fd(), &packet)
    }

    pub fn receive(&self, timeout_ms: i32) -> Result<Option<(u16, Vec<u8>)>> {
        if !crate::fd::readable_within(self.fd(), timeout_ms)? {
            return Ok(None);
        }
        let mut packet = vec![0; u16::MAX.into()];
        let length = crate::fd::read(self.fd(), &mut packet)?;
        packet.truncate(length);
        match length >= ECHO_HEADER_BYTES && packet[0] == self.reply {
            true => {
                let sequence = u16::from_be_bytes([packet[6], packet[7]]);
                Ok(Some((sequence, packet.split_off(ECHO_HEADER_BYTES))))
            }
            false => Err(Errno(5)),
        }
    }
}
