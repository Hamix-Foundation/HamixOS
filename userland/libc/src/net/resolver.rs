use core::ffi::{CStr, c_char, c_int, c_uint, c_ulong, c_void};
use core::ptr;
use core::slice;

use alloc::vec::Vec;

use super::names::{dn_comp, dn_expand, skip_name};
use super::netdb::{HOST_NOT_FOUND, fields, h_errno, name_servers, table};
use super::socket::{connect, recv, send, socket};
use super::{AF_INET, InAddr, SockaddrIn, parse_ipv4};
use crate::errno::{self, ECONNREFUSED, EINVAL, EMSGSIZE, ETIMEDOUT, Errno};
use crate::path::c_bytes;
use crate::poll::{PollFd, poll};
use crate::unistd::close;

const TRY_AGAIN: c_int = 2;
const NO_RECOVERY: c_int = 3;
const NO_DATA: c_int = 4;

const RESOLV_CONF: &CStr = c"/etc/resolv.conf";
const DNS_PORT: u16 = 53;
const SERVERS_MAX: usize = 3;
const DOMAINS_MAX: usize = 6;
const DOMAIN_BYTES: usize = 256;
const RETRY_SECONDS: c_int = 3;
const TRIES: c_int = 2;
const HEADER_BYTES: usize = 12;
const QUESTION_TAIL: usize = 4;
const RECORD_TAIL: usize = 10;
const SECTIONS: usize = 4;
const QUERY_ROOM: usize = 512;
const NAME_ROOM: usize = 1025;
const TRUNCATED: u8 = 0x02;
const RECURSION_DESIRED: u8 = 0x01;
const RESPONSE: u8 = 0x80;
const RCODE: u8 = 0x0f;
const RCODE_OK: u8 = 0;
const RCODE_SERVER_FAILURE: u8 = 2;
const RCODE_NO_NAME: u8 = 3;
const RES_INIT: c_ulong = 0x1;
const RES_USEVC: c_ulong = 0x8;
const RES_RECURSE: c_ulong = 0x40;
const RES_DEFNAMES: c_ulong = 0x80;
const RES_DNSRCH: c_ulong = 0x200;
const QUERY_OPERATION: c_int = 0;
const SOCK_STREAM: c_int = 1;
const SOCK_DGRAM: c_int = 2;
const SOCK_CLOEXEC: c_int = 0x1000_0000;
const POLLIN: i16 = 0x1;

#[repr(C)]
pub struct ResState {
    retrans: c_int,
    retry: c_int,
    options: c_ulong,
    nscount: c_int,
    ndots: c_uint,
    id: u16,
    nsaddr_list: [SockaddrIn; SERVERS_MAX],
    dnsrch: [*mut c_char; DOMAINS_MAX + 1],
    defdname: [c_char; DOMAIN_BYTES],
}

const NO_ADDRESS: SockaddrIn = SockaddrIn {
    sin_len: 0,
    sin_family: 0,
    sin_port: 0,
    sin_addr: InAddr { s_addr: 0 },
    sin_zero: [0; 8],
};

const UNSET: ResState = ResState {
    retrans: 0,
    retry: 0,
    options: 0,
    nscount: 0,
    ndots: 0,
    id: 0,
    nsaddr_list: [NO_ADDRESS; SERVERS_MAX],
    dnsrch: [ptr::null_mut(); DOMAINS_MAX + 1],
    defdname: [0; DOMAIN_BYTES],
};

#[thread_local]
static mut OWN: ResState = UNSET;

fn server(octets: [u8; 4]) -> SockaddrIn {
    SockaddrIn {
        sin_len: size_of::<SockaddrIn>() as u8,
        sin_family: AF_INET as u8,
        sin_port: DNS_PORT.to_be(),
        sin_addr: InAddr {
            s_addr: u32::from_ne_bytes(octets),
        },
        sin_zero: [0; 8],
    }
}

impl ResState {
    fn configure(&mut self) {
        *self = ResState {
            retrans: RETRY_SECONDS,
            retry: TRIES,
            options: RES_INIT | RES_RECURSE | RES_DEFNAMES | RES_DNSRCH,
            ndots: 1,
            id: hxrt::random::u64() as u16,
            ..UNSET
        };
        let text = table(RESOLV_CONF);
        let mut servers: Vec<[u8; 4]> = Vec::new();
        for line in text.split(|&b| b == b'\n') {
            let line = line.split(|&b| b == b';').next().unwrap_or(line);
            let mut words = fields(line);
            match words.next() {
                Some(b"nameserver") => servers.extend(words.next().and_then(parse_ipv4)),
                Some(b"domain" | b"search") => self.search(words),
                Some(b"options") => words.for_each(|word| self.option(word)),
                _ => {}
            }
        }
        if servers.is_empty() {
            servers = name_servers();
        }
        for (slot, octets) in self.nsaddr_list.iter_mut().zip(servers) {
            *slot = server(octets);
            self.nscount += 1;
        }
    }

    fn search<'a>(&mut self, domains: impl Iterator<Item = &'a [u8]>) {
        self.dnsrch = UNSET.dnsrch;
        let mut used = 0;
        for (slot, domain) in self.dnsrch[..DOMAINS_MAX].iter_mut().zip(domains) {
            let Some(room) = self.defdname.get_mut(used..used + domain.len() + 1) else {
                return;
            };
            for (to, &from) in room.iter_mut().zip(domain.iter().chain(&[0])) {
                *to = c_char::from_ne_bytes([from]);
            }
            *slot = room.as_mut_ptr();
            used += domain.len() + 1;
        }
    }

    fn option(&mut self, word: &[u8]) {
        let number = |prefix: &[u8]| -> Option<c_int> {
            let digits = word.strip_prefix(prefix)?;
            core::str::from_utf8(digits).ok()?.parse().ok()
        };
        if let Some(dots) = number(b"ndots:") {
            self.ndots = dots.clamp(0, 15) as c_uint;
        }
        if let Some(seconds) = number(b"timeout:") {
            self.retrans = seconds.clamp(1, 30);
        }
        if let Some(tries) = number(b"attempts:") {
            self.retry = tries.clamp(1, 5);
        }
        if word == b"use-vc" {
            self.options |= RES_USEVC;
        }
    }

    fn ready(&mut self) -> &mut Self {
        if self.options & RES_INIT == 0 {
            self.configure();
        }
        self
    }

    fn servers(&self) -> &[SockaddrIn] {
        let count = usize::try_from(self.nscount).unwrap_or_default();
        &self.nsaddr_list[..count.min(SERVERS_MAX)]
    }

    fn domains(&self) -> impl Iterator<Item = &[u8]> {
        self.dnsrch[..DOMAINS_MAX]
            .iter()
            .take_while(|domain| !domain.is_null())
            .map(|&domain| unsafe { CStr::from_ptr(domain) }.to_bytes())
    }
}

fn own() -> &'static mut ResState {
    let state = __res_state();
    unsafe { &mut *state }
}

fn given<'a>(state: *mut ResState) -> Option<&'a mut ResState> {
    unsafe { state.as_mut() }.map(ResState::ready)
}

#[unsafe(no_mangle)]
pub extern "C" fn __res_state() -> *mut ResState {
    &raw mut OWN
}

#[unsafe(no_mangle)]
pub extern "C" fn res_init() -> c_int {
    own().configure();
    0
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn res_ninit(state: *mut ResState) -> c_int {
    match unsafe { state.as_mut() } {
        Some(state) => {
            state.configure();
            0
        }
        None => errno::status(Err(Errno(EINVAL))),
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn res_nclose(state: *mut ResState) {
    if let Some(state) = unsafe { state.as_mut() } {
        state.options &= !RES_INIT;
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn res_ndestroy(state: *mut ResState) {
    unsafe { res_nclose(state) }
}

fn build(state: &mut ResState, name: *const c_char, class: c_int, kind: c_int, out: &mut [u8]) -> Result<usize, Errno> {
    let class = u16::try_from(class).map_err(|_| Errno(EINVAL))?;
    let kind = u16::try_from(kind).map_err(|_| Errno(EINVAL))?;
    let room = out
        .len()
        .checked_sub(HEADER_BYTES + QUESTION_TAIL)
        .ok_or(Errno(EMSGSIZE))?;
    let recursion = match state.options & RES_RECURSE {
        0 => 0,
        _ => RECURSION_DESIRED,
    };
    state.id = hxrt::random::u64() as u16;
    out[..HEADER_BYTES].fill(0);
    out[..2].copy_from_slice(&state.id.to_be_bytes());
    out[2] = recursion;
    out[5] = 1;
    let room = c_int::try_from(room).unwrap_or(c_int::MAX);
    let written = unsafe {
        dn_comp(
            name,
            out[HEADER_BYTES..].as_mut_ptr(),
            room,
            ptr::null_mut(),
            ptr::null_mut(),
        )
    };
    let end = HEADER_BYTES + usize::try_from(written).map_err(|_| Errno(errno::get()))?;
    out[end..end + 2].copy_from_slice(&kind.to_be_bytes());
    out[end + 2..end + QUESTION_TAIL].copy_from_slice(&class.to_be_bytes());
    Ok(end + QUESTION_TAIL)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn res_nmkquery(
    state: *mut ResState,
    operation: c_int,
    name: *const c_char,
    class: c_int,
    kind: c_int,
    _data: *const u8,
    _length: c_int,
    _record: *const u8,
    out: *mut u8,
    room: c_int,
) -> c_int {
    let (Some(state), Ok(room)) = (given(state), usize::try_from(room)) else {
        return errno::status(Err(Errno(EINVAL)));
    };
    if operation != QUERY_OPERATION || out.is_null() || name.is_null() {
        return errno::status(Err(Errno(EINVAL)));
    }
    let out = unsafe { slice::from_raw_parts_mut(out, room) };
    errno::status(build(state, name, class, kind, out).map(|length| length as c_int))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn res_mkquery(
    operation: c_int,
    name: *const c_char,
    class: c_int,
    kind: c_int,
    data: *const u8,
    length: c_int,
    record: *const u8,
    out: *mut u8,
    room: c_int,
) -> c_int {
    unsafe { res_nmkquery(own(), operation, name, class, kind, data, length, record, out, room) }
}

struct Connection(c_int);

impl Drop for Connection {
    fn drop(&mut self) {
        close(self.0);
    }
}

fn failure() -> Errno {
    Errno(errno::get())
}

impl Connection {
    fn open(server: &SockaddrIn, kind: c_int) -> Result<Self, Errno> {
        let fd = socket(AF_INET, kind | SOCK_CLOEXEC, 0);
        if fd < 0 {
            return Err(failure());
        }
        let connection = Self(fd);
        match connect(fd, ptr::from_ref(server).cast(), size_of::<SockaddrIn>() as u32) {
            0 => Ok(connection),
            _ => Err(failure()),
        }
    }

    fn send(&self, mut data: &[u8]) -> Result<(), Errno> {
        while !data.is_empty() {
            let sent = send(self.0, data.as_ptr().cast(), data.len(), 0);
            data = &data[usize::try_from(sent).map_err(|_| failure())?..];
        }
        Ok(())
    }

    fn receive(&self, out: &mut [u8], until: u64) -> Result<usize, Errno> {
        let mut waiting = PollFd {
            fd: self.0,
            events: POLLIN,
            revents: 0,
        };
        let left = until.saturating_sub(now_ms()).min(c_int::MAX as u64) as c_int;
        match unsafe { poll(&raw mut waiting, 1, left) } {
            0 => return Err(Errno(ETIMEDOUT)),
            n if n < 0 => return Err(failure()),
            _ => {}
        }
        let received = recv(self.0, out.as_mut_ptr().cast::<c_void>(), out.len(), 0);
        usize::try_from(received).map_err(|_| failure())
    }

    fn receive_whole(&self, mut out: &mut [u8], until: u64) -> Result<(), Errno> {
        while !out.is_empty() {
            match self.receive(out, until)? {
                0 => return Err(Errno(ECONNREFUSED)),
                n => out = &mut out[n..],
            }
        }
        Ok(())
    }
}

fn now_ms() -> u64 {
    hxrt::time::monotonic_ns() / 1_000_000
}

fn question(message: &[u8]) -> Option<&[u8]> {
    let end = skip_name(message, HEADER_BYTES)? + QUESTION_TAIL;
    message.get(HEADER_BYTES..end)
}

fn answers(query: &[u8], reply: &[u8]) -> bool {
    reply.len() >= HEADER_BYTES
        && reply[..2] == query[..2]
        && reply[2] & RESPONSE != 0
        && match (question(query), question(reply)) {
            (Some(asked), Some(repeated)) => asked.eq_ignore_ascii_case(repeated),
            _ => false,
        }
}

fn ask_datagram(server: &SockaddrIn, query: &[u8], out: &mut [u8], until: u64) -> Result<usize, Errno> {
    let connection = Connection::open(server, SOCK_DGRAM)?;
    connection.send(query)?;
    loop {
        let length = connection.receive(out, until)?;
        if answers(query, &out[..length]) {
            return Ok(length);
        }
    }
}

fn ask_stream(server: &SockaddrIn, query: &[u8], out: &mut [u8], until: u64) -> Result<usize, Errno> {
    let connection = Connection::open(server, SOCK_STREAM)?;
    let length = u16::try_from(query.len()).map_err(|_| Errno(EMSGSIZE))?;
    connection.send(&[&length.to_be_bytes(), query].concat())?;
    let mut prefix = [0; 2];
    connection.receive_whole(&mut prefix, until)?;
    let mut reply = alloc::vec![0; usize::from(u16::from_be_bytes(prefix))];
    connection.receive_whole(&mut reply, until)?;
    if !answers(query, &reply) {
        return Err(Errno(ECONNREFUSED));
    }
    let kept = reply.len().min(out.len());
    out[..kept].copy_from_slice(&reply[..kept]);
    Ok(reply.len())
}

fn ask(state: &ResState, server: &SockaddrIn, query: &[u8], out: &mut [u8]) -> Result<usize, Errno> {
    let until = now_ms() + u64::try_from(state.retrans.max(1)).unwrap_or(1) * 1000;
    if state.options & RES_USEVC != 0 {
        return ask_stream(server, query, out, until);
    }
    let length = ask_datagram(server, query, out, until)?;
    match out[2] & TRUNCATED {
        0 => Ok(length),
        _ => ask_stream(server, query, out, until).or(Ok(length)),
    }
}

fn exchange(state: &ResState, query: &[u8], out: &mut [u8]) -> Result<usize, Errno> {
    if query.len() < HEADER_BYTES || out.len() < HEADER_BYTES || question(query).is_none() {
        return Err(Errno(EINVAL));
    }
    let mut last = Err(Errno(ECONNREFUSED));
    for _ in 0..state.retry.max(1) {
        for server in state.servers() {
            last = ask(state, server, query, out);
            if last.is_ok() && out[3] & RCODE != RCODE_SERVER_FAILURE {
                return last;
            }
        }
    }
    last
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn res_nsend(
    state: *mut ResState,
    query: *const u8,
    length: c_int,
    out: *mut u8,
    room: c_int,
) -> c_int {
    let (Some(state), Ok(length), Ok(room)) = (given(state), usize::try_from(length), usize::try_from(room)) else {
        return errno::status(Err(Errno(EINVAL)));
    };
    if query.is_null() || out.is_null() {
        return errno::status(Err(Errno(EINVAL)));
    }
    let (query, out) = unsafe {
        (
            slice::from_raw_parts(query, length),
            slice::from_raw_parts_mut(out, room),
        )
    };
    errno::status(exchange(state, query, out).map(|length| length as c_int))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn res_send(query: *const u8, length: c_int, out: *mut u8, room: c_int) -> c_int {
    unsafe { res_nsend(own(), query, length, out, room) }
}

fn lookup(state: &mut ResState, name: &CStr, class: c_int, kind: c_int, out: &mut [u8]) -> Result<usize, c_int> {
    let mut query = [0; QUERY_ROOM];
    let length = build(state, name.as_ptr(), class, kind, &mut query).map_err(|_| NO_RECOVERY)?;
    let answered = exchange(state, &query[..length], out).map_err(|_| TRY_AGAIN)?;
    let records = u16::from_be_bytes([out[6], out[7]]);
    match out[3] & RCODE {
        RCODE_OK if records > 0 => Ok(answered),
        RCODE_OK => Err(NO_DATA),
        RCODE_NO_NAME => Err(HOST_NOT_FOUND),
        RCODE_SERVER_FAILURE => Err(TRY_AGAIN),
        _ => Err(NO_RECOVERY),
    }
}

fn outcome(found: Result<usize, c_int>) -> c_int {
    match found {
        Ok(length) => length as c_int,
        Err(code) => {
            unsafe { h_errno = code };
            -1
        }
    }
}

type Request<'a> = (&'a mut ResState, &'a CStr, &'a mut [u8]);

fn request<'a>(state: *mut ResState, name: *const c_char, out: *mut u8, room: c_int) -> Option<Request<'a>> {
    let room = usize::try_from(room)
        .ok()
        .filter(|_| !out.is_null() && !name.is_null())?;
    let (name, out) = unsafe { (CStr::from_ptr(name), slice::from_raw_parts_mut(out, room)) };
    Some((given(state)?, name, out))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn res_nquery(
    state: *mut ResState,
    name: *const c_char,
    class: c_int,
    kind: c_int,
    out: *mut u8,
    room: c_int,
) -> c_int {
    outcome(match request(state, name, out, room) {
        Some((state, name, out)) => lookup(state, name, class, kind, out),
        None => Err(NO_RECOVERY),
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn res_query(name: *const c_char, class: c_int, kind: c_int, out: *mut u8, room: c_int) -> c_int {
    unsafe { res_nquery(own(), name, class, kind, out, room) }
}

fn candidates(state: &ResState, name: &CStr) -> Vec<Vec<u8>> {
    let bytes = name.to_bytes();
    let whole = name.to_bytes_with_nul().to_vec();
    let dots = bytes.iter().filter(|&&b| b == b'.').count();
    if bytes.ends_with(b".") {
        return alloc::vec![whole];
    }
    let mut names: Vec<Vec<u8>> = state
        .domains()
        .map(|domain| [bytes, b".", domain, b"\0"].concat())
        .collect();
    let first = if dots >= state.ndots as usize { 0 } else { names.len() };
    names.insert(first, whole);
    names
}

fn search(state: &mut ResState, name: &CStr, class: c_int, kind: c_int, out: &mut [u8]) -> Result<usize, c_int> {
    let mut failure = HOST_NOT_FOUND;
    for candidate in candidates(state, name) {
        let candidate = CStr::from_bytes_with_nul(&candidate).map_err(|_| NO_RECOVERY)?;
        match lookup(state, candidate, class, kind, out) {
            Err(HOST_NOT_FOUND) => {}
            Err(NO_DATA) => failure = NO_DATA,
            finished => return finished,
        }
    }
    Err(failure)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn res_nsearch(
    state: *mut ResState,
    name: *const c_char,
    class: c_int,
    kind: c_int,
    out: *mut u8,
    room: c_int,
) -> c_int {
    outcome(match request(state, name, out, room) {
        Some((state, name, out)) => search(state, name, class, kind, out),
        None => Err(NO_RECOVERY),
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn res_search(
    name: *const c_char,
    class: c_int,
    kind: c_int,
    out: *mut u8,
    room: c_int,
) -> c_int {
    unsafe { res_nsearch(own(), name, class, kind, out, room) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn res_querydomain(
    name: *const c_char,
    domain: *const c_char,
    class: c_int,
    kind: c_int,
    out: *mut u8,
    room: c_int,
) -> c_int {
    let (Ok(name), Ok(domain)) = (c_bytes(name), c_bytes(domain)) else {
        return outcome(Err(NO_RECOVERY));
    };
    let whole = [name, b".", domain, b"\0"].concat();
    unsafe { res_query(whole.as_ptr().cast(), class, kind, out, room) }
}

#[repr(C)]
pub struct Message {
    start: *const u8,
    end: *const u8,
    id: u16,
    flags: u16,
    counts: [u16; SECTIONS],
    sections: [*const u8; SECTIONS],
}

#[repr(C)]
pub struct Record {
    name: [c_char; NAME_ROOM],
    kind: u16,
    class: u16,
    ttl: u32,
    length: u16,
    data: *const u8,
}

struct Raw<'a> {
    kind: u16,
    class: u16,
    ttl: u32,
    data: &'a [u8],
    next: usize,
}

fn record_at(message: &[u8], at: usize, is_question: bool) -> Option<Raw<'_>> {
    let fixed = skip_name(message, at)?;
    let half = |from: usize| Some(u16::from_be_bytes(*message.get(from..)?.first_chunk()?));
    let (kind, class) = (half(fixed)?, half(fixed + 2)?);
    if is_question {
        return Some(Raw {
            kind,
            class,
            ttl: 0,
            data: &[],
            next: fixed + QUESTION_TAIL,
        });
    }
    let ttl = u32::from_be_bytes(*message.get(fixed + 4..)?.first_chunk()?);
    let start = fixed + RECORD_TAIL;
    let next = start + usize::from(half(fixed + 8)?);
    Some(Raw {
        kind,
        class,
        ttl,
        data: message.get(start..next)?,
        next,
    })
}

fn parse(bytes: &[u8]) -> Option<Message> {
    let header: &[u8; HEADER_BYTES] = bytes.first_chunk()?;
    let half = |i: usize| u16::from_be_bytes([header[2 * i], header[2 * i + 1]]);
    let counts = [half(2), half(3), half(4), half(5)];
    let mut sections = [ptr::null(); SECTIONS];
    let mut at = HEADER_BYTES;
    for (i, &count) in counts.iter().enumerate() {
        if count > 0 {
            sections[i] = bytes.get(at..)?.as_ptr();
        }
        for _ in 0..count {
            at = record_at(bytes, at, i == 0)?.next;
        }
    }
    (at == bytes.len()).then_some(Message {
        start: bytes.as_ptr(),
        end: bytes.as_ptr_range().end,
        id: half(0),
        flags: half(1),
        counts,
        sections,
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ns_initparse(message: *const u8, length: c_int, out: *mut Message) -> c_int {
    let parsed = usize::try_from(length)
        .ok()
        .filter(|_| !message.is_null() && !out.is_null())
        .and_then(|length| parse(unsafe { slice::from_raw_parts(message, length) }));
    match parsed {
        Some(parsed) => {
            unsafe { out.write(parsed) };
            0
        }
        None => errno::status(Err(Errno(EMSGSIZE))),
    }
}

fn nth_record(message: &Message, section: c_int, number: c_int) -> Option<(usize, Raw<'_>)> {
    let section = usize::try_from(section).ok()?;
    let number = u16::try_from(number).ok()?;
    if number >= *message.counts.get(section)? {
        return None;
    }
    let bytes = unsafe { slice::from_raw_parts(message.start, message.end.offset_from_unsigned(message.start)) };
    let mut at = unsafe { message.sections[section].offset_from_unsigned(message.start) };
    for _ in 0..number {
        at = record_at(bytes, at, section == 0)?.next;
    }
    Some((at, record_at(bytes, at, section == 0)?))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ns_parserr(message: *mut Message, section: c_int, number: c_int, out: *mut Record) -> c_int {
    let (Some(message), Some(out)) = (unsafe { message.as_ref() }, unsafe { out.as_mut() }) else {
        return errno::status(Err(Errno(EINVAL)));
    };
    let Some((at, found)) = nth_record(message, section, number) else {
        return errno::status(Err(Errno(EMSGSIZE)));
    };
    out.kind = found.kind;
    out.class = found.class;
    out.ttl = found.ttl;
    out.length = found.data.len() as u16;
    out.data = match found.data {
        [] => ptr::null(),
        data => data.as_ptr(),
    };
    let expanded = unsafe {
        dn_expand(
            message.start,
            message.end,
            message.start.add(at),
            out.name.as_mut_ptr(),
            NAME_ROOM as c_int,
        )
    };
    if expanded < 0 { -1 } else { 0 }
}

const FLAG_FIELDS: [(u16, u32); 10] = [
    (0x8000, 15),
    (0x7800, 11),
    (0x0400, 10),
    (0x0200, 9),
    (0x0100, 8),
    (0x0080, 7),
    (0x0040, 6),
    (0x0020, 5),
    (0x0010, 4),
    (0x000f, 0),
];

#[unsafe(no_mangle)]
pub extern "C" fn ns_msg_getflag(message: Message, flag: c_int) -> c_int {
    usize::try_from(flag)
        .ok()
        .and_then(|flag| FLAG_FIELDS.get(flag))
        .map_or(0, |&(mask, shift)| c_int::from((message.flags & mask) >> shift))
}
