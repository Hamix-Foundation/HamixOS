use alloc::vec::Vec;
use core::ffi::{CStr, c_char, c_int, c_void};
use core::ptr;

use super::netdb::{HOST_NOT_FOUND, HostEnt, Ip, addresses, fields, fill_host, host_by_address, table};
use super::{AF_INET, AF_INET6};
use crate::errno::ERANGE;
use crate::spin::Spin;

const HOSTS: &CStr = c"/etc/hosts";
const NETWORKS: &CStr = c"/etc/networks";
const NO_RECOVERY: c_int = 3;

struct Room {
    at: *mut u8,
    left: usize,
}

impl Room {
    fn take<T>(&mut self, count: usize) -> Option<*mut T> {
        let skip = self.at.align_offset(align_of::<T>());
        let needed = count.checked_mul(size_of::<T>())?.checked_add(skip)?;
        self.left = self.left.checked_sub(needed)?;
        let start = unsafe { self.at.add(skip) };
        self.at = unsafe { self.at.add(needed) };
        Some(start.cast())
    }

    fn bytes(&mut self, bytes: &[u8]) -> Option<*mut c_char> {
        let start = self.take::<u8>(bytes.len())?;
        unsafe { ptr::copy_nonoverlapping(bytes.as_ptr(), start, bytes.len()) };
        Some(start.cast())
    }

    fn text(&mut self, text: &[u8]) -> Option<*mut c_char> {
        let start = self.bytes(text)?;
        unsafe { self.take::<u8>(1)?.write(0) };
        Some(start)
    }
}

fn pack(name: &[u8], ips: &[Ip], room: &mut Room) -> Option<HostEnt> {
    let family = ips.first()?.family();
    let list = room.take::<*mut c_char>(ips.len() + 1)?;
    let aliases = room.take::<*mut c_char>(1)?;
    for (i, ip) in ips.iter().enumerate() {
        let address = match ip {
            Ip::V4(a) => room.bytes(a),
            Ip::V6(a) => room.bytes(a),
        }?;
        unsafe { list.add(i).write(address) };
    }
    unsafe {
        list.add(ips.len()).write(ptr::null_mut());
        aliases.write(ptr::null_mut());
    }
    Some(HostEnt {
        h_name: room.text(name)?,
        h_aliases: aliases,
        h_addrtype: family,
        h_length: if family == AF_INET { 4 } else { 16 },
        h_addr_list: list,
    })
}

#[repr(C)]
struct Answer {
    out: *mut HostEnt,
    result: *mut *mut HostEnt,
    problem: *mut c_int,
}

impl Answer {
    fn give(self, found: Option<(Vec<u8>, Vec<Ip>)>, buffer: *mut c_char, room: usize) -> c_int {
        let mut room = Room {
            at: buffer.cast(),
            left: room,
        };
        let packed = found.map(|(name, ips)| pack(&name, &ips, &mut room));
        let (result, problem, code) = match packed {
            None => (ptr::null_mut(), HOST_NOT_FOUND, 0),
            Some(None) => (ptr::null_mut(), NO_RECOVERY, ERANGE),
            Some(Some(entry)) => {
                unsafe { self.out.write(entry) };
                (self.out, 0, 0)
            }
        };
        unsafe {
            if !self.result.is_null() {
                self.result.write(result);
            }
            if !self.problem.is_null() {
                self.problem.write(problem);
            }
        }
        code
    }
}

fn named(name: *const c_char, family: c_int) -> Option<(Vec<u8>, Vec<Ip>)> {
    if name.is_null() {
        return None;
    }
    let name = unsafe { CStr::from_ptr(name) }.to_bytes();
    let (ips, canonical) = addresses(Some(name), 0).ok()?;
    let ips: Vec<Ip> = ips.into_iter().filter(|ip| ip.family() == family).collect();
    (!ips.is_empty()).then(|| (canonical.unwrap_or_else(|| name.to_vec()), ips))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn gethostbyname2_r(
    name: *const c_char,
    family: c_int,
    out: *mut HostEnt,
    buffer: *mut c_char,
    room: usize,
    result: *mut *mut HostEnt,
    problem: *mut c_int,
) -> c_int {
    Answer { out, result, problem }.give(named(name, family), buffer, room)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn gethostbyname_r(
    name: *const c_char,
    out: *mut HostEnt,
    buffer: *mut c_char,
    room: usize,
    result: *mut *mut HostEnt,
    problem: *mut c_int,
) -> c_int {
    unsafe { gethostbyname2_r(name, AF_INET, out, buffer, room, result, problem) }
}

fn address_of(address: *const c_void, length: u32, family: c_int) -> Option<Ip> {
    match (family, length, address.is_null()) {
        (AF_INET, 4, false) => Some(Ip::V4(unsafe { address.cast::<[u8; 4]>().read_unaligned() })),
        (AF_INET6, 16, false) => Some(Ip::V6(unsafe { address.cast::<[u8; 16]>().read_unaligned() })),
        _ => None,
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn gethostbyaddr_r(
    address: *const c_void,
    length: u32,
    family: c_int,
    out: *mut HostEnt,
    buffer: *mut c_char,
    room: usize,
    result: *mut *mut HostEnt,
    problem: *mut c_int,
) -> c_int {
    let found = address_of(address, length, family).and_then(|ip| Some((host_by_address(ip)?, Vec::from([ip]))));
    Answer { out, result, problem }.give(found, buffer, room)
}

static NEXT_HOST: Spin<usize> = Spin::new(0);
static NEXT_NETWORK: Spin<usize> = Spin::new(0);

fn advance(position: &Spin<usize>) -> usize {
    position.with(|next| {
        *next += 1;
        *next - 1
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn sethostent(_stay_open: c_int) {
    NEXT_HOST.with(|next| *next = 0);
}

#[unsafe(no_mangle)]
pub extern "C" fn endhostent() {
    sethostent(0);
}

#[unsafe(no_mangle)]
pub extern "C" fn gethostent() -> *mut HostEnt {
    let text = table(HOSTS);
    let entry = text
        .split(|&b| b == b'\n')
        .filter_map(|line| {
            let mut f = fields(line);
            Some((Ip::parse(f.next()?)?, f.next()?))
        })
        .nth(advance(&NEXT_HOST));
    entry.map_or(ptr::null_mut(), |(ip, name)| fill_host(name, ip))
}

#[repr(C)]
pub struct NetEnt {
    n_name: *mut c_char,
    n_aliases: *mut *mut c_char,
    n_addrtype: c_int,
    n_net: u32,
}

struct NetworkStore {
    name: Vec<u8>,
    aliases: [*mut c_char; 1],
    entry: NetEnt,
}

unsafe impl Send for NetworkStore {}

static NETWORK: Spin<NetworkStore> = Spin::new(NetworkStore {
    name: Vec::new(),
    aliases: [ptr::null_mut()],
    entry: NetEnt {
        n_name: ptr::null_mut(),
        n_aliases: ptr::null_mut(),
        n_addrtype: AF_INET,
        n_net: 0,
    },
});

fn network_number(text: &[u8]) -> Option<u32> {
    let parts = text.split(|&b| b == b'.');
    let mut number = 0;
    for (i, part) in parts.enumerate() {
        let part: u8 = core::str::from_utf8(part).ok()?.parse().ok()?;
        number = (i < 4).then(|| number << 8 | u32::from(part))?;
    }
    Some(number)
}

fn network(wanted: impl Fn(&[u8], u32) -> bool, skip: usize) -> *mut NetEnt {
    let text = table(NETWORKS);
    let found = text
        .split(|&b| b == b'\n')
        .filter_map(|line| {
            let mut f = fields(line);
            Some((f.next()?, network_number(f.next()?)?))
        })
        .filter(|&(name, number)| wanted(name, number))
        .nth(skip);
    let Some((name, number)) = found else {
        return ptr::null_mut();
    };
    NETWORK.with(|store| {
        store.name = name.to_vec();
        store.name.push(0);
        store.entry = NetEnt {
            n_name: store.name.as_mut_ptr().cast(),
            n_aliases: store.aliases.as_mut_ptr(),
            n_addrtype: AF_INET,
            n_net: number,
        };
        &raw mut store.entry
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn setnetent(_stay_open: c_int) {
    NEXT_NETWORK.with(|next| *next = 0);
}

#[unsafe(no_mangle)]
pub extern "C" fn endnetent() {
    setnetent(0);
}

#[unsafe(no_mangle)]
pub extern "C" fn getnetent() -> *mut NetEnt {
    network(|_, _| true, advance(&NEXT_NETWORK))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn getnetbyname(name: *const c_char) -> *mut NetEnt {
    if name.is_null() {
        return ptr::null_mut();
    }
    let wanted = unsafe { CStr::from_ptr(name) }.to_bytes();
    network(|name, _| name == wanted, 0)
}

#[unsafe(no_mangle)]
pub extern "C" fn getnetbyaddr(wanted: u32, family: c_int) -> *mut NetEnt {
    match family {
        AF_INET => network(|_, number| number == wanted, 0),
        _ => ptr::null_mut(),
    }
}
