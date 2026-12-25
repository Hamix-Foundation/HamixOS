use alloc::boxed::Box;
use alloc::vec::Vec;
use core::ffi::{CStr, c_char, c_int, c_ulong, c_void};
use core::ptr;

use hxproto::net::{LINK_LOOPBACK, Link};
use hxproto::vfs::KIND_SOCKET;

use super::{AF_INET, AF_INET6, InAddr, SockaddrIn, SockaddrIn6};
use crate::errno::{self, EADDRNOTAVAIL, EFAULT, EINVAL, ENOTTY, ENXIO, Errno};
use crate::state;

const IFF_UP: u32 = 0x1;
const IFF_BROADCAST: u32 = 0x2;
const IFF_LOOPBACK: u32 = 0x8;
const IFF_RUNNING: u32 = 0x40;
const IFF_MULTICAST: u32 = 0x8000;
const NAME_BYTES: usize = 16;
const AF_LINK: u8 = 18;
const HARDWARE_BYTES: usize = 6;
const LINK_DATA_BYTES: usize = 46;
const ETHERNET_TYPE: u8 = 6;
const LOOPBACK_TYPE: u8 = 24;
const MTU: u32 = 1500;
const LINK_STATE_DOWN: u8 = 2;
const LINK_STATE_UP: u8 = 4;
const LOOPBACK_V6: [u8; 16] = [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1];
const HOST_MASK_V6: [u8; 16] = [0xff; 16];

pub const SIOCSIFFLAGS: c_ulong = 0x8020_6910;
pub const SIOCGIFFLAGS: c_ulong = 0xc020_6911;
pub const SIOCGIFADDR: c_ulong = 0xc020_6921;
pub const SIOCGIFBRDADDR: c_ulong = 0xc020_6923;
pub const SIOCGIFNETMASK: c_ulong = 0xc020_6925;
pub const SIOCGIFMTU: c_ulong = 0xc020_6933;

#[repr(C)]
pub struct IfAddrs {
    ifa_next: *mut IfAddrs,
    ifa_name: *mut c_char,
    ifa_flags: u32,
    ifa_addr: *mut c_void,
    ifa_netmask: *mut c_void,
    ifa_dstaddr: *mut c_void,
    ifa_data: *mut c_void,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct SockaddrDl {
    sdl_len: u8,
    sdl_family: u8,
    sdl_index: u16,
    sdl_type: u8,
    sdl_nlen: u8,
    sdl_alen: u8,
    sdl_slen: u8,
    sdl_data: [u8; LINK_DATA_BYTES],
}

impl SockaddrDl {
    pub(super) fn parts(&self) -> (&[u8], &[u8]) {
        let name = usize::from(self.sdl_nlen).min(LINK_DATA_BYTES);
        let hardware = usize::from(self.sdl_alen).min(LINK_DATA_BYTES - name);
        (&self.sdl_data[..name], &self.sdl_data[name..name + hardware])
    }

    pub(super) fn set_parts(&mut self, name: &[u8], hardware: &[u8]) {
        let named = name.len().min(LINK_DATA_BYTES);
        let known = hardware.len().min(LINK_DATA_BYTES - named);
        self.sdl_family = AF_LINK;
        self.sdl_nlen = named as u8;
        self.sdl_alen = known as u8;
        self.sdl_data = [0; LINK_DATA_BYTES];
        self.sdl_data[..named].copy_from_slice(&name[..named]);
        self.sdl_data[named..named + known].copy_from_slice(&hardware[..known]);
    }
}

#[repr(C)]
#[derive(Clone, Copy)]
struct IfData {
    ifi_type: u8,
    ifi_link_state: u8,
    ifi_mtu: u32,
    ifi_ibytes: u64,
    ifi_obytes: u64,
}

#[repr(C)]
#[derive(Clone, Copy)]
union AnyAddress {
    link: SockaddrDl,
    four: SockaddrIn,
    six: SockaddrIn6,
}

#[repr(C)]
struct Entry {
    public: IfAddrs,
    name: [u8; NAME_BYTES],
    address: AnyAddress,
    netmask: AnyAddress,
    destination: AnyAddress,
    data: IfData,
}

#[repr(C)]
union Request {
    address: SockaddrIn,
    flags: [u16; 2],
    number: c_int,
}

#[repr(C)]
pub struct IfReq {
    name: [c_char; NAME_BYTES],
    value: Request,
}

pub(super) fn links() -> Vec<Link> {
    let Ok(net) = super::inet::service() else {
        return Vec::new();
    };
    (0..).map_while(|i| net.link(i).ok().flatten()).collect()
}

fn is_loopback(link: &Link) -> bool {
    link.kind == LINK_LOOPBACK
}

fn flags_of(link: &Link) -> u32 {
    let when = |on: bool, flag: u32| if on { flag } else { 0 };
    let kind = match is_loopback(link) {
        true => IFF_LOOPBACK,
        false => IFF_BROADCAST,
    };
    when(link.enabled, IFF_UP) | when(link.carrier, IFF_RUNNING) | kind | IFF_MULTICAST
}

fn four(octets: [u8; 4]) -> SockaddrIn {
    SockaddrIn {
        sin_len: size_of::<SockaddrIn>() as u8,
        sin_family: AF_INET as u8,
        sin_port: 0,
        sin_addr: InAddr {
            s_addr: u32::from_ne_bytes(octets),
        },
        sin_zero: [0; 8],
    }
}

fn six(octets: [u8; 16]) -> SockaddrIn6 {
    SockaddrIn6 {
        sin6_len: size_of::<SockaddrIn6>() as u8,
        sin6_family: AF_INET6 as u8,
        sin6_port: 0,
        sin6_flowinfo: 0,
        sin6_addr: octets,
        sin6_scope_id: 0,
    }
}

fn mask_of(link: &Link) -> [u8; 4] {
    let mask = u32::MAX.checked_shl(32 - u32::from(link.prefix.min(32))).unwrap_or(0);
    mask.to_be_bytes()
}

fn broadcast_of(link: &Link) -> [u8; 4] {
    let (address, mask) = (link.address.v4_octets(), mask_of(link));
    core::array::from_fn(|i| address[i] | !mask[i])
}

fn hardware_address(link: &Link, index: u16) -> SockaddrDl {
    let name = link.name.as_slice();
    let length = name.len().min(NAME_BYTES - 1);
    let mut data = [0; LINK_DATA_BYTES];
    data[..length].copy_from_slice(&name[..length]);
    let hardware = match is_loopback(link) {
        true => 0,
        false => HARDWARE_BYTES,
    };
    let octets = link.hardware.to_be_bytes();
    data[length..length + hardware].copy_from_slice(&octets[octets.len() - hardware..]);
    SockaddrDl {
        sdl_len: size_of::<SockaddrDl>() as u8,
        sdl_family: AF_LINK,
        sdl_index: index,
        sdl_type: type_of(link),
        sdl_nlen: length as u8,
        sdl_alen: hardware as u8,
        sdl_slen: 0,
        sdl_data: data,
    }
}

fn type_of(link: &Link) -> u8 {
    match is_loopback(link) {
        true => LOOPBACK_TYPE,
        false => ETHERNET_TYPE,
    }
}

struct Part {
    address: AnyAddress,
    netmask: Option<AnyAddress>,
    destination: Option<AnyAddress>,
}

fn parts(link: &Link, index: u16) -> Vec<Part> {
    let mut parts = Vec::with_capacity(3);
    parts.push(Part {
        address: AnyAddress {
            link: hardware_address(link, index),
        },
        netmask: None,
        destination: None,
    });
    if link.configured {
        parts.push(Part {
            address: AnyAddress {
                four: four(link.address.v4_octets()),
            },
            netmask: Some(AnyAddress {
                four: four(mask_of(link)),
            }),
            destination: (!is_loopback(link)).then(|| AnyAddress {
                four: four(broadcast_of(link)),
            }),
        });
    }
    if is_loopback(link) && link.enabled {
        parts.push(Part {
            address: AnyAddress { six: six(LOOPBACK_V6) },
            netmask: Some(AnyAddress { six: six(HOST_MASK_V6) }),
            destination: None,
        });
    }
    parts
}

fn entry(link: &Link, part: &Part, with_data: bool, next: *mut IfAddrs) -> *mut IfAddrs {
    let mut name = [0u8; NAME_BYTES];
    let source = link.name.as_slice();
    let length = source.len().min(NAME_BYTES - 1);
    name[..length].copy_from_slice(&source[..length]);
    let node = Box::into_raw(Box::new(Entry {
        public: IfAddrs {
            ifa_next: next,
            ifa_name: ptr::null_mut(),
            ifa_flags: flags_of(link),
            ifa_addr: ptr::null_mut(),
            ifa_netmask: ptr::null_mut(),
            ifa_dstaddr: ptr::null_mut(),
            ifa_data: ptr::null_mut(),
        },
        name,
        address: part.address,
        netmask: part.netmask.unwrap_or(part.address),
        destination: part.destination.unwrap_or(part.address),
        data: IfData {
            ifi_type: type_of(link),
            ifi_link_state: if link.carrier { LINK_STATE_UP } else { LINK_STATE_DOWN },
            ifi_mtu: MTU,
            ifi_ibytes: link.received,
            ifi_obytes: link.sent,
        },
    }));
    unsafe {
        (*node).public.ifa_name = (&raw mut (*node).name).cast();
        (*node).public.ifa_addr = (&raw mut (*node).address).cast();
        if part.netmask.is_some() {
            (*node).public.ifa_netmask = (&raw mut (*node).netmask).cast();
        }
        if part.destination.is_some() {
            (*node).public.ifa_dstaddr = (&raw mut (*node).destination).cast();
        }
        if with_data {
            (*node).public.ifa_data = (&raw mut (*node).data).cast();
        }
    }
    node.cast()
}

pub fn interface_names() -> Vec<Vec<u8>> {
    links().iter().map(|link| link.name.as_slice().to_vec()).collect()
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn getifaddrs(out: *mut *mut IfAddrs) -> c_int {
    if out.is_null() {
        return errno::status(Err(Errno(EINVAL)));
    }
    let mut head = ptr::null_mut();
    for (at, link) in links().iter().enumerate().rev() {
        for (at, part) in parts(link, at as u16 + 1).iter().enumerate().rev() {
            head = entry(link, part, at == 0, head);
        }
    }
    unsafe { out.write(head) };
    0
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn freeifaddrs(list: *mut IfAddrs) {
    let mut at = list;
    while !at.is_null() {
        let node = unsafe { Box::from_raw(at.cast::<Entry>()) };
        at = node.public.ifa_next;
    }
}

fn find(name: &[u8]) -> Option<(u32, Link)> {
    (1..).zip(links()).find(|(_, link)| link.name.as_slice() == name)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn if_nametoindex(name: *const c_char) -> u32 {
    let found = match name.is_null() {
        true => None,
        false => find(unsafe { CStr::from_ptr(name) }.to_bytes()),
    };
    match found {
        Some((index, _)) => index,
        None => {
            errno::set(Errno(ENXIO));
            0
        }
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn if_indextoname(index: u32, out: *mut c_char) -> *mut c_char {
    let found = index
        .checked_sub(1)
        .and_then(|i| links().into_iter().nth(i as usize))
        .and_then(|l| {
            core::str::from_utf8(l.name.as_slice())
                .ok()
                .map(alloc::string::String::from)
        });
    match found {
        Some(name) if super::copy_text(&name, out, NAME_BYTES) => out,
        _ => {
            errno::set(Errno(ENXIO));
            ptr::null_mut()
        }
    }
}

pub(crate) fn handles(request: c_ulong) -> bool {
    matches!(
        request,
        SIOCSIFFLAGS | SIOCGIFFLAGS | SIOCGIFADDR | SIOCGIFBRDADDR | SIOCGIFNETMASK | SIOCGIFMTU
    )
}

pub(crate) unsafe fn ioctl(fd: c_int, request: c_ulong, argument: *mut IfReq) -> Result<(), Errno> {
    let file = state::lock()?.fd(fd)?.file;
    if state::file(file).stat()?.kind != KIND_SOCKET {
        return Err(Errno(ENOTTY));
    }
    let argument = unsafe { argument.as_mut() }.ok_or(Errno(EFAULT))?;
    let name = argument.name.map(|c| c.to_ne_bytes()[0]);
    let length = name.iter().position(|&b| b == 0).unwrap_or(NAME_BYTES);
    let (index, link) = find(&name[..length]).ok_or(Errno(ENXIO))?;
    let configured = |octets: [u8; 4]| match link.configured {
        true => Ok(Request { address: four(octets) }),
        false => Err(Errno(EADDRNOTAVAIL)),
    };
    argument.value = match request {
        SIOCSIFFLAGS => {
            let wanted = u32::from(unsafe { argument.value.flags }[0]);
            super::inet::service()?.set_enabled(index - 1, wanted & IFF_UP != 0)?;
            return Ok(());
        }
        SIOCGIFFLAGS => Request {
            flags: [flags_of(&link) as u16, 0],
        },
        SIOCGIFADDR => configured(link.address.v4_octets())?,
        SIOCGIFNETMASK => configured(mask_of(&link))?,
        SIOCGIFBRDADDR if is_loopback(&link) => return Err(Errno(EINVAL)),
        SIOCGIFBRDADDR => configured(broadcast_of(&link))?,
        _ => Request { number: MTU as c_int },
    };
    Ok(())
}
