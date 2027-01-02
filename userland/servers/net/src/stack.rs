use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use hxip::iface::{Config, Interface, SocketHandle, SocketSet};
use hxip::socket::{dhcpv4, dns, tcp};
use hxip::time::{Duration, Instant};
use hxip::wire::{
    DnsQueryType, EthernetAddress, HardwareAddress, IpAddress, IpCidr, IpEndpoint, IpListenEndpoint, IpVersion,
    Ipv4Address, Ipv4Cidr, Ipv6Address, Ipv6Cidr,
};
use hxnic::wireless::Wireless;
use hxproto::drafts::{Drafts, Refused};
use hxproto::holder::Holder;
use hxproto::net::{
    Address, Conversation, DATAGRAM, ECHO, Error, FAMILY_V4, FAMILY_V6, HOST_BYTES, LINK_ETHERNET, LINK_LOOPBACK,
    LINK_WIRELESS, Link, NET_DEVICE, OPTION_BROADCAST, OPTION_HOP_LIMIT, OPTION_KEEP_ALIVE, OPTION_KEEP_ALIVE_COUNT,
    OPTION_KEEP_ALIVE_INTERVAL, OPTION_LINGER, OPTION_LISTENING, OPTION_NO_DELAY, OPTION_RECEIVE_BUFFER,
    OPTION_REUSE_ADDRESS, OPTION_SEND_BUFFER, Resolved, STATE_CLOSE_WAIT, STATE_CLOSED, STATE_CLOSING,
    STATE_ESTABLISHED, STATE_FIN_WAIT_1, STATE_FIN_WAIT_2, STATE_LAST_ACK, STATE_LISTEN, STATE_NONE,
    STATE_SYN_RECEIVED, STATE_SYN_SENT, STATE_TIME_WAIT, STREAM, msg,
};
use hxproto::vfs::{
    IO_BYTES, KIND_SOCKET, READY_ERROR, READY_HANGUP, READY_READ, READY_WRITE, SHUT_READ, SHUT_WRITE, Stat,
};
use hxproto::waiters::{Waiters, Waiting};
use hxproto::watchers::{Watcher, Watchers};
use hxproto::{Bytes, Caller, Cap, Deferred};
use hxrt::ipc::Endpoint;
use hxrt::space;
use hxrt::sys::abi::{CPtr, Rights};

use crate::messages::{BUFFER_BYTES, Messages, datagram_socket, echo_socket, filled};
use crate::switch::Switch;
use crate::wire::Wire;

pub const HANDLE_BADGE: usize = 1 << 62;
const RESERVED_PORTS: core::ops::Range<u16> = 1..1024;
const INDEX_BITS: u32 = 24;
const INDEX_MASK: usize = (1 << INDEX_BITS) - 1;
const CLIENT_RIGHTS: Rights = Rights::WRITE.union(Rights::GRANT).union(Rights::GRANT_REPLY);
const MAX_SOCKETS: usize = 256;
const PRIVILEGED_SOCKETS: usize = 32;
const USER_SOCKETS: usize = 96;
const STREAM_RECEIVE_BYTES: usize = 32 * 1024;
const STREAM_SEND_BYTES: usize = 16 * 1024;
const UDP_HEADER_BYTES: usize = 8;
const IPV4_HEADER_BYTES: usize = 20;
const BACKLOG_MAX: usize = 8;
const CONNECT_TIMEOUT: Duration = Duration::from_secs(75);
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(15);
const DELIVERY_TIMEOUT: Duration = Duration::from_secs(300);
const ORPHAN_TIMEOUT: Duration = Duration::from_secs(60);
const LINGER_NONE: u32 = 1;
const PROBE_LIMIT: u32 = 32_767;
const DEFAULT_HOP_LIMIT: u32 = 64;
const EPHEMERAL_FIRST: u16 = 49152;
const TIDY_PERIOD: Duration = Duration::from_secs(1);
const DNS_QUERIES: usize = 4;
const LINK_PREFIX: &str = "net";
const LOOPBACK_NAME: &[u8] = b"lo0";
const LOOPBACK_PREFIX: u8 = 8;
const LOCAL_ROUNDS: usize = 64;
const LINK_LOCAL_PREFIX: u8 = 64;

pub fn now() -> Instant {
    Instant::from_micros((hxrt::time::monotonic_ns() / 1000) as i64)
}

fn discard(watcher: CPtr) {
    let _ = space::destroy(watcher);
}

pub fn drop_cap(cap: Cap) {
    if let Cap::Slot(slot) = cap {
        discard(slot);
    }
}

fn v4_target(address: &Address) -> [u8; 4] {
    match address.is_unspecified() {
        true => Ipv4Address::LOCALHOST.octets(),
        false => address.v4_octets(),
    }
}

fn v6_target(address: &Address) -> [u8; 16] {
    match address.is_unspecified() {
        true => Ipv6Address::LOCALHOST.octets(),
        false => address.v6_octets(),
    }
}

fn endpoint_of(address: &Address) -> Result<IpEndpoint, Error> {
    let ip = match address.family {
        FAMILY_V4 => IpAddress::Ipv4(Ipv4Address::from(v4_target(address))),
        FAMILY_V6 => IpAddress::Ipv6(Ipv6Address::from(v6_target(address))),
        _ => return Err(Error::Invalid),
    };
    Ok(IpEndpoint::new(ip, address.port))
}

fn listen_of(address: &Address) -> Result<IpListenEndpoint, Error> {
    let endpoint = endpoint_of(address)?;
    Ok(IpListenEndpoint {
        addr: (!address.is_unspecified()).then_some(endpoint.addr),
        port: address.port,
    })
}

fn address_of(endpoint: IpEndpoint) -> Address {
    match endpoint.addr {
        IpAddress::Ipv4(ip) => Address::v4(ip.octets(), endpoint.port),
        IpAddress::Ipv6(ip) => Address::v6(ip.octets(), endpoint.port),
    }
}

const UNBOUND: IpListenEndpoint = IpListenEndpoint { addr: None, port: 0 };

const fn state_code(state: tcp::State) -> u8 {
    match state {
        tcp::State::Closed => STATE_CLOSED,
        tcp::State::Listen => STATE_LISTEN,
        tcp::State::SynSent => STATE_SYN_SENT,
        tcp::State::SynReceived => STATE_SYN_RECEIVED,
        tcp::State::Established => STATE_ESTABLISHED,
        tcp::State::FinWait1 => STATE_FIN_WAIT_1,
        tcp::State::FinWait2 => STATE_FIN_WAIT_2,
        tcp::State::CloseWait => STATE_CLOSE_WAIT,
        tcp::State::Closing => STATE_CLOSING,
        tcp::State::LastAck => STATE_LAST_ACK,
        tcp::State::TimeWait => STATE_TIME_WAIT,
    }
}

fn listen_address(endpoint: IpListenEndpoint, family: u8) -> Address {
    match endpoint.addr {
        Some(addr) => address_of(IpEndpoint::new(addr, endpoint.port)),
        None if family == FAMILY_V6 => Address::v6([0; 16], endpoint.port),
        None => Address::v4([0; 4], endpoint.port),
    }
}

const fn longest_datagram(to: &IpEndpoint) -> usize {
    let header = match to.addr {
        IpAddress::Ipv4(_) => IPV4_HEADER_BYTES,
        IpAddress::Ipv6(_) => 0,
    };
    u16::MAX as usize - header - UDP_HEADER_BYTES
}

fn bytes_of(data: &[u8]) -> Bytes<IO_BYTES> {
    Bytes::from_slice(&data[..data.len().min(IO_BYTES)]).unwrap_or_default()
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Stream,
    Datagram,
    Echo,
}

enum Reader {
    Read(Deferred, u32),
    From(Deferred, u32),
}

enum Writer {
    Write(Deferred, Vec<u8>),
    To(Deferred, Vec<u8>, IpEndpoint),
}

impl Waiting for Reader {
    fn is_awaited(&self) -> bool {
        match self {
            Self::Read(reply, _) | Self::From(reply, _) => reply.is_awaited(),
        }
    }
}

impl Waiting for Writer {
    fn is_awaited(&self) -> bool {
        match self {
            Self::Write(reply, _) | Self::To(reply, _, _) => reply.is_awaited(),
        }
    }
}

struct Socket {
    kind: Kind,
    family: u8,
    handle: SocketHandle,
    backlog: Vec<SocketHandle>,
    listening: bool,
    bound: Option<IpListenEndpoint>,
    peer: Option<IpEndpoint>,
    refs: usize,
    readers: Waiters<Reader>,
    writers: Waiters<Writer>,
    connector: Option<Deferred>,
    connecting: Option<Instant>,
    connected: bool,
    acceptors: Waiters<Deferred>,
    watchers: Watchers,
    error: Option<Error>,
    read_shut: bool,
    reuse_address: bool,
    may_bind_reserved: bool,
    user: Option<u32>,
    broadcast: bool,
    linger: u32,
}

impl Socket {
    fn new(kind: Kind, family: u8, handle: SocketHandle) -> Self {
        Self {
            kind,
            family,
            handle,
            backlog: Vec::new(),
            listening: false,
            bound: None,
            peer: None,
            refs: 0,
            readers: Waiters::new(),
            writers: Waiters::new(),
            connector: None,
            connecting: None,
            connected: false,
            acceptors: Waiters::new(),
            watchers: Watchers::new(),
            error: None,
            read_shut: false,
            reuse_address: false,
            may_bind_reserved: false,
            user: None,
            broadcast: false,
            linger: 0,
        }
    }

    fn fail_waiters(&mut self, error: Error) {
        for reader in self.readers.drain() {
            match reader {
                Reader::Read(d, _) => d.reply::<msg::read>(Err(error)),
                Reader::From(d, _) => d.reply::<msg::receive_from>(Err(error)),
            }
        }
        for writer in self.writers.drain() {
            match writer {
                Writer::Write(d, _) => d.reply::<msg::write>(Err(error)),
                Writer::To(d, _, _) => d.reply::<msg::send_to>(Err(error)),
            }
        }
        if let Some(d) = self.connector.take() {
            d.reply::<msg::connect_to>(Err(error));
        }
        for d in self.acceptors.drain() {
            d.reply::<msg::accept>(Err(error));
        }
        self.watchers.wake_all();
    }
}

struct Handle {
    socket: usize,
    holder: Holder,
}

struct Query {
    query: dns::QueryHandle,
    reply: Deferred,
}

#[derive(Clone, Copy)]
struct Lease {
    address: Ipv4Cidr,
    router: Option<Ipv4Address>,
    dns: Option<Ipv4Address>,
}

pub struct Net {
    device: Switch,
    iface: Interface,
    set: SocketSet<'static>,
    dhcp: SocketHandle,
    dns: SocketHandle,
    sockets: Vec<Option<Socket>>,
    handles: Vec<Option<Handle>>,
    generations: Vec<u32>,
    closing: Vec<(SocketHandle, Instant)>,
    queries: Vec<Query>,
    drafts: Drafts,
    lease: Option<Lease>,
    link_watchers: Watchers,
    next_tidy: Instant,
    had_carrier: bool,
    is_lease_stale: bool,
    endpoint: Endpoint,
}

fn copied(data: &[u8]) -> Result<Vec<u8>, Error> {
    let mut copy = Vec::new();
    copy.try_reserve_exact(data.len()).map_err(|_| Error::NoMemory)?;
    copy.extend_from_slice(data);
    Ok(copy)
}

fn stream_socket(family: u8) -> Result<tcp::Socket<'static>, Error> {
    let mut socket = tcp::Socket::new(
        tcp::SocketBuffer::new(filled(0, STREAM_RECEIVE_BYTES)?),
        tcp::SocketBuffer::new(filled(0, STREAM_SEND_BYTES)?),
    );
    socket.set_version(version_of(family));
    Ok(socket)
}

const fn version_of(family: u8) -> IpVersion {
    match family {
        FAMILY_V6 => IpVersion::Ipv6,
        _ => IpVersion::Ipv4,
    }
}

fn listening_socket(family: u8) -> Result<tcp::Socket<'static>, Error> {
    let mut socket = stream_socket(family)?;
    socket.set_timeout(Some(HANDSHAKE_TIMEOUT));
    Ok(socket)
}

fn link_name(index: usize) -> String {
    format!("{LINK_PREFIX}{index}")
}

fn link_local(mac: [u8; 6]) -> Ipv6Cidr {
    let mut octets = [0u8; 16];
    octets[0] = 0xfe;
    octets[1] = 0x80;
    octets[8] = mac[0] ^ 0x02;
    octets[9] = mac[1];
    octets[10] = mac[2];
    octets[11] = 0xff;
    octets[12] = 0xfe;
    octets[13] = mac[3];
    octets[14] = mac[4];
    octets[15] = mac[5];
    Ipv6Cidr::new(Ipv6Address::from(octets), LINK_LOCAL_PREFIX)
}

impl Net {
    pub fn new(mut device: Switch, endpoint: Endpoint) -> Self {
        if let Some(radio) = device
            .active()
            .and_then(|active| device.wire_mut(active)?.wireless_mut())
        {
            radio.resume();
        }
        let mac = device.mac();
        let config = Config::new(HardwareAddress::Ethernet(EthernetAddress(mac)), hxrt::random::u64);
        let mut iface = Interface::new(config, &mut device, now());
        iface.update_ip_addrs(|addrs| {
            let _ = addrs.push(IpCidr::Ipv6(link_local(mac)));
        });
        let mut set = SocketSet::new(Vec::new());
        let dhcp = set.add(dhcpv4::Socket::new());
        let queries: Vec<Option<dns::DnsQuery>> = (0..DNS_QUERIES).map(|_| None).collect();
        let dns = set.add(dns::Socket::new(&[], queries));
        Self {
            device,
            iface,
            set,
            dhcp,
            dns,
            sockets: Vec::new(),
            handles: Vec::new(),
            generations: Vec::new(),
            closing: Vec::new(),
            queries: Vec::new(),
            drafts: Drafts::new(hxproto::net::DATAGRAM_BYTES),
            lease: None,
            link_watchers: Watchers::new(),
            next_tidy: now(),
            had_carrier: false,
            is_lease_stale: false,
            endpoint,
        }
    }

    pub fn acknowledge(&mut self) {
        self.device.acknowledge();
    }

    pub fn poll(&mut self) -> Option<Duration> {
        for _ in 0..LOCAL_ROUNDS {
            self.iface.poll(now(), &mut self.device, &mut self.set);
            self.configure();
            self.pump();
            self.iface.poll(now(), &mut self.device, &mut self.set);
            if !self.device.has_local() {
                break;
            }
        }
        self.reap_closing();
        self.tidy();
        let radio = self.follow_radio();
        match self.device.has_local() {
            true => Some(Duration::ZERO),
            false => [radio, self.iface.poll_delay(now(), &self.set)]
                .into_iter()
                .flatten()
                .min(),
        }
    }

    fn follow_radio(&mut self) -> Option<Duration> {
        let now_ms = now().total_millis() as u64;
        let (next, has_changed) = self.device.tick(now_ms);
        if has_changed {
            self.follow_carrier();
            self.link_changed();
        }
        next.map(|next| Duration::from_millis(next.saturating_sub(now_ms)))
    }

    fn tidy(&mut self) {
        let now = now();
        if now >= self.next_tidy {
            self.next_tidy = now + TIDY_PERIOD;
            self.reap_abandoned();
            self.renew_listeners();
            self.follow_carrier();
        }
    }

    fn renew_listeners(&mut self) {
        for socket in self.sockets.iter().flatten().filter(|s| s.listening) {
            let Some(local) = socket.bound else {
                continue;
            };
            for &handle in core::iter::once(&socket.handle).chain(&socket.backlog) {
                let tcp = self.set.get_mut::<tcp::Socket>(handle);
                if tcp.state() == tcp::State::Closed {
                    let _ = tcp.listen(local);
                }
            }
        }
    }

    fn note_failure(&mut self, id: usize) {
        let socket = self.sockets[id].as_mut().expect("live socket");
        if socket.kind == Kind::Stream
            && socket.connected
            && let Some(failure) = self.set.get_mut::<tcp::Socket>(socket.handle).take_failure()
        {
            socket.error = Some(match failure {
                tcp::Failure::Reset => Error::ConnectionReset,
                tcp::Failure::TimedOut => Error::TimedOut,
            });
        }
    }

    fn configure(&mut self) {
        let event = match self.set.get_mut::<dhcpv4::Socket>(self.dhcp).poll() {
            None => return,
            Some(dhcpv4::Event::Configured(config)) => Some(Lease {
                address: config.address,
                router: config.router,
                dns: config.dns_servers.first().copied(),
            }),
            Some(dhcpv4::Event::Deconfigured) if self.lease.is_none() => return,
            Some(dhcpv4::Event::Deconfigured) => None,
        };
        self.apply(event);
    }

    fn apply(&mut self, lease: Option<Lease>) {
        self.iface.update_ip_addrs(|addrs| {
            addrs.retain(|cidr| !matches!(cidr, IpCidr::Ipv4(_)));
            if let Some(lease) = lease {
                let _ = addrs.push(IpCidr::Ipv4(lease.address));
            }
        });
        match lease.and_then(|l| l.router) {
            Some(router) => {
                let _ = self.iface.routes_mut().add_default_ipv4_route(router);
            }
            None => {
                self.iface.routes_mut().remove_default_ipv4_route();
            }
        }
        let servers: Vec<IpAddress> = lease.and_then(|l| l.dns).map(IpAddress::Ipv4).into_iter().collect();
        self.set.get_mut::<dns::Socket>(self.dns).update_servers(&servers);
        match lease {
            Some(l) => hxrt::println!(
                "hxnet: {} {} gateway {} dns {}",
                self.active_name(),
                l.address,
                l.router.unwrap_or(Ipv4Address::UNSPECIFIED),
                l.dns.unwrap_or(Ipv4Address::UNSPECIFIED)
            ),
            None => hxrt::println!("hxnet: {} lost its address", self.active_name()),
        }
        self.lease = lease;
        self.link_changed();
    }

    fn follow_carrier(&mut self) {
        let has_carrier = self.device.active_wire().is_some_and(Wire::carrier);
        if has_carrier == self.had_carrier {
            return;
        }
        self.had_carrier = has_carrier;
        if !has_carrier {
            self.is_lease_stale = self.lease.is_some();
        } else if self.lease.is_none() || core::mem::take(&mut self.is_lease_stale) {
            self.set.get_mut::<dhcpv4::Socket>(self.dhcp).reset();
        }
        self.link_changed();
    }

    fn link_changed(&mut self) {
        self.link_watchers.signal_all();
    }

    pub fn watch_link(&mut self, owner: usize, signal: Cap) -> Result<(), Error> {
        let Cap::Slot(cap) = signal else {
            return Err(Error::Invalid);
        };
        self.link_watchers.add(Watcher { owner, cap });
        Ok(())
    }

    fn active_name(&self) -> String {
        link_name(self.device.active().unwrap_or_default())
    }

    pub fn radio(&mut self, index: u32) -> Result<&mut dyn Wireless, Error> {
        let wire = self.device.wire_mut(index as usize).ok_or(Error::NotFound)?;
        wire.wireless_mut().ok_or(Error::Unsupported)
    }

    pub fn link(&self, index: u32) -> Option<Link> {
        let index = index as usize;
        match self.device.wires().get(index) {
            Some(wire) => Some(self.wire_link(index, wire)),
            None => (index == self.device.wires().len()).then(|| self.loopback_link()),
        }
    }

    fn loopback_link(&self) -> Link {
        let unknown = Address::v4([0; 4], 0);
        Link {
            name: Bytes::from_slice(LOOPBACK_NAME).unwrap_or_default(),
            kind: LINK_LOOPBACK,
            enabled: true,
            carrier: true,
            configured: true,
            hardware: 0,
            address: Address::v4(Ipv4Address::LOCALHOST.octets(), 0),
            prefix: LOOPBACK_PREFIX,
            gateway: unknown,
            dns: unknown,
            received: self.device.local_bytes,
            sent: self.device.local_bytes,
        }
    }

    fn wire_link(&self, index: usize, wire: &Wire) -> Link {
        let mut hardware = [0u8; 8];
        hardware[2..].copy_from_slice(&wire.station());
        let unknown = Address::v4([0; 4], 0);
        let is_active = self.device.active() == Some(index);
        let lease = self.lease.filter(|_| is_active);
        let shown = |address: Option<Ipv4Address>| address.map_or(unknown, |a| Address::v4(a.octets(), 0));
        Link {
            name: Bytes::from_slice(link_name(index).as_bytes()).unwrap_or_default(),
            kind: match wire.wireless() {
                Some(_) => LINK_WIRELESS,
                None => LINK_ETHERNET,
            },
            enabled: is_active,
            carrier: wire.carrier(),
            configured: lease.is_some(),
            hardware: u64::from_be_bytes(hardware),
            address: shown(lease.map(|l| l.address.address())),
            prefix: lease.map_or(0, |l| l.address.prefix_len()),
            gateway: shown(lease.and_then(|l| l.router)),
            dns: shown(lease.and_then(|l| l.dns)),
            received: wire.received,
            sent: wire.sent,
        }
    }

    fn take_wire(&mut self, index: usize) {
        self.device.activate(Some(index));
        let mac = self.device.mac();
        self.iface
            .set_hardware_addr(HardwareAddress::Ethernet(EthernetAddress(mac)));
        self.iface.update_ip_addrs(|addrs| {
            addrs.retain(|cidr| !matches!(cidr, IpCidr::Ipv6(v6) if v6.address().is_unicast_link_local()));
            let _ = addrs.push(IpCidr::Ipv6(link_local(mac)));
        });
        self.set.get_mut::<dhcpv4::Socket>(self.dhcp).reset();
        self.had_carrier = self.device.active_wire().is_some_and(Wire::carrier);
        self.is_lease_stale = false;
    }

    pub fn set_enabled(&mut self, index: u32, enabled: bool) -> Result<(), Error> {
        let index = index as usize;
        if index >= self.device.wires().len() {
            return Err(self.link(index as u32).map_or(Error::NotFound, |_| Error::Unsupported));
        }
        if (self.device.active() == Some(index)) == enabled {
            return Ok(());
        }
        hxrt::println!(
            "hxnet: {} {}",
            link_name(index),
            if enabled { "enabled" } else { "disabled" }
        );
        if let Some(active) = self.device.active() {
            self.disconnect_all();
            self.device.activate(None);
            if let Ok(radio) = self.radio(active as u32) {
                radio.leave();
            }
        }
        if enabled {
            if let Ok(radio) = self.radio(index as u32) {
                radio.resume();
            }
            self.take_wire(index);
        }
        self.link_changed();
        Ok(())
    }

    fn disconnect_all(&mut self) {
        for index in 0..self.sockets.len() {
            if let Some(socket) = self.sockets[index].as_mut() {
                let stream = (socket.kind == Kind::Stream).then(|| self.set.get::<tcp::Socket>(socket.handle));
                let remote = stream.and_then(tcp::Socket::remote_endpoint).or(socket.peer);
                if remote.is_none_or(|remote| self.iface.has_ip_addr(remote.addr)) {
                    continue;
                }
                if socket.kind == Kind::Stream && socket.connected {
                    self.set.get_mut::<tcp::Socket>(socket.handle).abort();
                }
                socket.fail_waiters(Error::NetworkDown);
            }
        }
        self.apply(None);
    }

    fn socket_of(&mut self, badge: usize) -> Result<usize, Error> {
        if badge & HANDLE_BADGE == 0 {
            return Err(Error::NotSocket);
        }
        let index = badge & INDEX_MASK;
        let generation = (badge & !HANDLE_BADGE) >> INDEX_BITS;
        match (self.handles.get(index), self.generations.get(index)) {
            (Some(Some(handle)), Some(&g)) if g as usize == generation => Ok(handle.socket),
            _ => Err(Error::BadHandle),
        }
    }

    fn mint(&mut self, socket: usize) -> Result<Cap, Error> {
        let index = match self.handles.iter().position(Option::is_none) {
            Some(i) => i,
            None => {
                self.handles.push(None);
                self.generations.push(0);
                self.handles.len() - 1
            }
        };
        if index > INDEX_MASK {
            return Err(Error::TooManyHandles);
        }
        let badge = self.badge_of(index);
        let cap = self.endpoint.mint(CLIENT_RIGHTS, badge).map_err(|_| Error::NoMemory)?.0;
        self.handles[index] = Some(Handle {
            socket,
            holder: Holder::new(cap),
        });
        if let Some(s) = self.sockets[socket].as_mut() {
            s.refs += 1;
        }
        Ok(Cap::Slot(cap))
    }

    fn has_room_for(&self, socket: &Socket) -> bool {
        let live = self.sockets.iter().flatten();
        let owned = live.clone().filter(|s| s.user == socket.user).count();
        socket.may_bind_reserved || (owned < USER_SOCKETS && live.count() < MAX_SOCKETS - PRIVILEGED_SOCKETS)
    }

    fn insert(&mut self, socket: Socket) -> Result<usize, Error> {
        if !self.has_room_for(&socket) {
            self.reap_abandoned();
            if !self.has_room_for(&socket) {
                self.set.remove(socket.handle);
                return Err(Error::TooManyHandles);
            }
        }
        if let Some(index) = self.sockets.iter().position(Option::is_none) {
            self.sockets[index] = Some(socket);
            return Ok(index);
        }
        if self.sockets.len() == MAX_SOCKETS {
            self.reap_abandoned();
            if let Some(index) = self.sockets.iter().position(Option::is_none) {
                self.sockets[index] = Some(socket);
                return Ok(index);
            }
            self.set.remove(socket.handle);
            return Err(Error::TooManyHandles);
        }
        self.sockets.push(Some(socket));
        Ok(self.sockets.len() - 1)
    }

    pub fn open(&mut self, kind: u8, family: u8, may_bind_reserved: bool, user: Option<u32>) -> Result<Cap, Error> {
        if family != FAMILY_V4 && family != FAMILY_V6 {
            return Err(Error::Unsupported);
        }
        let (kind, handle) = match kind {
            STREAM => (Kind::Stream, self.set.add(stream_socket(family)?)),
            DATAGRAM => (Kind::Datagram, self.set.add(datagram_socket(version_of(family))?)),
            ECHO => (Kind::Echo, self.set.add(echo_socket()?)),
            _ => return Err(Error::Unsupported),
        };
        let socket = Socket {
            may_bind_reserved,
            user,
            ..Socket::new(kind, family, handle)
        };
        let id = self.insert(socket)?;
        self.mint(id).inspect_err(|_| self.release(id))
    }

    pub fn duplicate(&mut self, badge: usize) -> Result<Cap, Error> {
        let id = self.socket_of(badge)?;
        self.mint(id)
    }

    pub fn close(&mut self, badge: usize) -> Result<(), Error> {
        let id = self.socket_of(badge)?;
        self.close_handle(badge & INDEX_MASK, id);
        if self.sockets[id].is_some() {
            self.reap_abandoned();
        }
        Ok(())
    }

    fn badge_of(&self, index: usize) -> usize {
        HANDLE_BADGE | (self.generations[index] as usize) << INDEX_BITS | index
    }

    fn reap_abandoned(&mut self) {
        for index in 0..self.handles.len() {
            if let Some(handle) = self.handles[index].as_mut()
                && handle.holder.is_gone()
            {
                let id = handle.socket;
                self.close_handle(index, id);
            }
        }
    }

    fn close_handle(&mut self, index: usize, id: usize) {
        self.drafts.forget(self.badge_of(index));
        if let Some(handle) = self.handles[index].take() {
            self.generations[index] = self.generations[index].wrapping_add(1);
            handle.holder.revoke();
        }
        let last = self.sockets[id].as_mut().is_some_and(|s| {
            s.refs -= 1;
            s.refs == 0
        });
        if last {
            self.release(id);
        }
    }

    fn release(&mut self, id: usize) {
        let Some(mut socket) = self.sockets[id].take() else {
            return;
        };
        socket.fail_waiters(Error::BadHandle);
        for handle in socket.backlog.drain(..) {
            self.set.get_mut::<tcp::Socket>(handle).abort();
            self.closing.push((handle, now()));
        }
        match socket.kind {
            Kind::Stream => {
                let tcp = self.set.get_mut::<tcp::Socket>(socket.handle);
                if tcp.state() == tcp::State::Listen || socket.linger == LINGER_NONE {
                    tcp.abort();
                } else {
                    tcp.close();
                }
                self.closing.push((socket.handle, now()));
            }
            Kind::Datagram | Kind::Echo => {
                self.set.remove(socket.handle);
            }
        }
    }

    fn reap_closing(&mut self) {
        let set = &mut self.set;
        let now = now();
        self.closing.retain(|&(handle, since)| {
            let tcp = set.get_mut::<tcp::Socket>(handle);
            if tcp.state() == tcp::State::FinWait2 && now >= since + ORPHAN_TIMEOUT {
                tcp.abort();
            }
            let done = tcp.state() == tcp::State::Closed;
            if done {
                set.remove(handle);
            }
            !done
        });
    }

    pub fn stat(&mut self, badge: usize) -> Result<Stat, Error> {
        let id = self.socket_of(badge)?;
        Ok(Stat {
            device: NET_DEVICE,
            inode: id as u64 + 1,
            kind: KIND_SOCKET,
            mode: 0o777,
            links: 1,
            size: 0,
            blocks: 0,
        })
    }

    fn socket(&mut self, id: usize) -> &mut Socket {
        self.sockets[id].as_mut().expect("live socket")
    }

    fn reaches(&self, address: IpAddress) -> bool {
        self.device.active().is_some() || self.iface.has_ip_addr(address)
    }

    fn taken(&self, id: usize, wanted: IpListenEndpoint) -> bool {
        let Some(asking) = self.sockets[id].as_ref() else {
            return false;
        };
        let overlaps = |b: IpListenEndpoint| {
            b.port == wanted.port && (b.addr.is_none() || wanted.addr.is_none() || b.addr == wanted.addr)
        };
        self.sockets
            .iter()
            .flatten()
            .filter(|s| s.kind == asking.kind && s.family == asking.family)
            .any(|s| s.bound.is_some_and(overlaps))
    }

    fn still_taken(&mut self, id: usize, wanted: IpListenEndpoint) -> bool {
        self.reap_abandoned();
        self.taken(id, wanted)
    }

    fn ephemeral(&self, id: usize) -> Result<u16, Error> {
        let span = u16::MAX - EPHEMERAL_FIRST;
        let first = hxrt::random::below(u64::from(span) + 1) as u16;
        for step in 0..=span {
            let port = EPHEMERAL_FIRST + (first + step) % (span + 1);
            if !self.taken(id, IpListenEndpoint { addr: None, port }) {
                return Ok(port);
            }
        }
        Err(Error::AddressInUse)
    }

    pub fn bind(&mut self, badge: usize, address: Address) -> Result<(), Error> {
        let id = self.socket_of(badge)?;
        let mut endpoint = listen_of(&address)?;
        if self.socket(id).bound.is_some() {
            return Err(Error::Invalid);
        }
        if address.family != self.socket(id).family {
            return Err(Error::Invalid);
        }
        if let Some(addr) = endpoint.addr
            && !addr.is_unspecified()
            && !self.iface.has_ip_addr(addr)
        {
            return Err(Error::AddressNotAvailable);
        }
        let socket = self.socket(id);
        if socket.kind != Kind::Echo && RESERVED_PORTS.contains(&endpoint.port) && !socket.may_bind_reserved {
            return Err(Error::NotPermitted);
        }
        if endpoint.port == 0 {
            endpoint.port = self.ephemeral(id)?;
        } else if self.taken(id, endpoint) && self.still_taken(id, endpoint) {
            return Err(Error::AddressInUse);
        }
        let socket = self.socket(id);
        socket.bound = Some(endpoint);
        if socket.kind != Kind::Stream {
            self.messages(id).bind(endpoint)?;
        }
        Ok(())
    }

    fn correspondent(&mut self, id: usize, endpoint: IpEndpoint) -> IpEndpoint {
        match self.socket(id).kind {
            Kind::Echo => IpEndpoint::new(endpoint.addr, 0),
            Kind::Stream | Kind::Datagram => endpoint,
        }
    }

    fn messages(&mut self, id: usize) -> Messages<'_> {
        let socket = self.sockets[id].as_ref().expect("live socket");
        let identifier = socket.bound.map_or(0, |bound| bound.port);
        match socket.kind {
            Kind::Echo => Messages::echoes(&mut self.set, socket.handle, identifier),
            Kind::Stream | Kind::Datagram => Messages::datagrams(&mut self.set, socket.handle),
        }
    }

    fn ensure_bound(&mut self, id: usize) -> Result<IpListenEndpoint, Error> {
        if let Some(bound) = self.socket(id).bound {
            return Ok(bound);
        }
        let endpoint = IpListenEndpoint {
            addr: None,
            port: self.ephemeral(id)?,
        };
        let socket = self.socket(id);
        socket.bound = Some(endpoint);
        if socket.kind != Kind::Stream {
            self.messages(id).bind(endpoint)?;
        }
        Ok(endpoint)
    }

    pub fn connect(&mut self, caller: &Caller, address: Address, wait: bool) -> Result<(), Error> {
        let id = self.socket_of(caller.badge)?;
        let remote = endpoint_of(&address)?;
        if !self.reaches(remote.addr) {
            return Err(Error::NetworkDown);
        }
        if self.socket(id).kind != Kind::Stream {
            self.ensure_bound(id)?;
            self.socket(id).peer = Some(self.correspondent(id, remote));
            return Ok(());
        }
        let socket = self.socket(id);
        if socket.connected || socket.listening {
            return Err(Error::AlreadyConnected);
        }
        if socket.connecting.is_some() {
            return Err(Error::Busy);
        }
        let local = self.ensure_bound(id)?;
        let handle = self.socket(id).handle;
        let tcp = self.set.get_mut::<tcp::Socket>(handle);
        tcp.set_timeout(Some(CONNECT_TIMEOUT));
        tcp.connect(self.iface.context(), remote, local).map_err(|e| match e {
            tcp::ConnectError::InvalidState => Error::AlreadyConnected,
            tcp::ConnectError::Unaddressable => Error::NetworkUnreachable,
        })?;
        let socket = self.socket(id);
        socket.connecting = Some(now());
        match wait {
            true => {
                socket.connector = Some(caller.defer().ok_or(Error::NoMemory)?);
                Ok(())
            }
            false => Err(Error::InProgress),
        }
    }

    pub fn listen(&mut self, badge: usize, backlog: u32) -> Result<(), Error> {
        let id = self.socket_of(badge)?;
        let socket = self.socket(id);
        if socket.kind != Kind::Stream {
            return Err(Error::Unsupported);
        }
        if socket.connected || socket.connecting.is_some() {
            return Err(Error::AlreadyConnected);
        }
        if socket.listening {
            return Ok(());
        }
        let local = self.ensure_bound(id)?;
        let (handle, family) = (self.socket(id).handle, self.socket(id).family);
        let tcp = self.set.get_mut::<tcp::Socket>(handle);
        tcp.set_timeout(Some(HANDSHAKE_TIMEOUT));
        tcp.listen(local).map_err(|_| Error::Invalid)?;
        let extra = (backlog as usize).clamp(1, BACKLOG_MAX) - 1;
        let mut backlog = Vec::new();
        for _ in 0..extra {
            let Ok(mut listener) = listening_socket(family) else {
                break;
            };
            if listener.listen(local).is_ok() {
                backlog.push(self.set.add(listener));
            }
        }
        let socket = self.socket(id);
        socket.backlog = backlog;
        socket.listening = true;
        Ok(())
    }

    fn established(&self, handle: SocketHandle) -> bool {
        !matches!(
            self.set.get::<tcp::Socket>(handle).state(),
            tcp::State::Listen | tcp::State::SynReceived | tcp::State::Closed
        )
    }

    fn take_connection(&mut self, id: usize) -> Result<Option<(Cap, Address)>, Error> {
        let socket = self.socket(id);
        let listeners: Vec<SocketHandle> = core::iter::once(socket.handle)
            .chain(socket.backlog.iter().copied())
            .collect();
        let (family, local) = (socket.family, socket.bound);
        let Some(position) = listeners.iter().position(|&h| self.established(h)) else {
            return Ok(None);
        };
        let accepted = listeners[position];
        let mut fresh = listening_socket(family)?;
        if let Some(local) = local {
            fresh.listen(local).map_err(|_| Error::Invalid)?;
        }
        let fresh = self.set.add(fresh);
        let socket = self.socket(id);
        match position {
            0 => socket.handle = fresh,
            n => socket.backlog[n - 1] = fresh,
        }
        let tcp = self.set.get_mut::<tcp::Socket>(accepted);
        tcp.set_timeout(Some(DELIVERY_TIMEOUT));
        let remote = tcp.remote_endpoint();
        let mut connection = Socket::new(Kind::Stream, family, accepted);
        connection.connected = true;
        connection.may_bind_reserved = self.socket(id).may_bind_reserved;
        connection.user = self.socket(id).user;
        let child = self.insert(connection)?;
        let cap = self.mint(child).inspect_err(|_| self.release(child))?;
        let peer = remote.map_or(Address::v4([0; 4], 0), address_of);
        Ok(Some((cap, peer)))
    }

    pub fn accept(&mut self, caller: &Caller, wait: bool) -> Result<(Cap, Address), Error> {
        let id = self.socket_of(caller.badge)?;
        if !self.socket(id).listening {
            return Err(Error::Invalid);
        }
        if self.socket(id).acceptors.is_empty()
            && let Some(connection) = self.take_connection(id)?
        {
            return Ok(connection);
        }
        match wait {
            true => {
                let deferred = caller.defer().ok_or(Error::NoMemory)?;
                self.socket(id).acceptors.push_back(deferred);
                Ok((Cap::Badge(0), Address::default()))
            }
            false => Err(Error::WouldBlock),
        }
    }

    pub fn local(&mut self, badge: usize) -> Result<Address, Error> {
        let id = self.socket_of(badge)?;
        let socket = self.socket(id);
        let (kind, handle, family, bound) = (socket.kind, socket.handle, socket.family, socket.bound);
        if kind == Kind::Stream
            && let Some(local) = self.set.get::<tcp::Socket>(handle).local_endpoint()
        {
            return Ok(address_of(local));
        }
        Ok(listen_address(bound.unwrap_or(UNBOUND), family))
    }

    pub fn peer(&mut self, badge: usize) -> Result<Address, Error> {
        let id = self.socket_of(badge)?;
        let socket = self.socket(id);
        let (kind, peer, connected, handle) = (socket.kind, socket.peer, socket.connected, socket.handle);
        let remote = match kind {
            Kind::Datagram | Kind::Echo => peer,
            Kind::Stream if connected => self.set.get::<tcp::Socket>(handle).remote_endpoint(),
            Kind::Stream => None,
        };
        remote.map(address_of).ok_or(Error::NotConnected)
    }

    pub fn conversation(&mut self, position: usize) -> Option<Conversation> {
        let open = self.sockets.iter().enumerate().skip(position);
        if let Some((id, socket)) = open.filter_map(|(id, s)| Some((id, s.as_ref()?))).next() {
            let (kind, family, handle, bound, peer) =
                (socket.kind, socket.family, socket.handle, socket.bound, socket.peer);
            let next = id as u32 + 1;
            if kind == Kind::Stream {
                return Some(self.describe_stream(handle, family, bound, next));
            }
            let received = self.messages(id).first().map_or(0, |(data, _)| data.len()) as u32;
            return Some(Conversation {
                next,
                kind: if kind == Kind::Echo { ECHO } else { DATAGRAM },
                family,
                state: STATE_NONE,
                received,
                unsent: 0,
                local: listen_address(bound.unwrap_or(UNBOUND), family),
                peer: peer.map_or(listen_address(UNBOUND, family), address_of),
            });
        }
        let passed = position.saturating_sub(self.sockets.len());
        let mut closing = self.closing.iter().enumerate().skip(passed);
        let (index, handle, family) = closing.find_map(|(index, &(handle, _))| {
            let family = match self.set.get::<tcp::Socket>(handle).local_endpoint()?.addr {
                IpAddress::Ipv4(_) => FAMILY_V4,
                IpAddress::Ipv6(_) => FAMILY_V6,
            };
            Some((index, handle, family))
        })?;
        let next = self.sockets.len() + index + 1;
        Some(self.describe_stream(handle, family, None, next as u32))
    }

    fn describe_stream(
        &self,
        handle: SocketHandle,
        family: u8,
        bound: Option<IpListenEndpoint>,
        next: u32,
    ) -> Conversation {
        let tcp = self.set.get::<tcp::Socket>(handle);
        let unbound = listen_address(UNBOUND, family);
        Conversation {
            next,
            kind: STREAM,
            family,
            state: state_code(tcp.state()),
            received: tcp.recv_queue() as u32,
            unsent: tcp.send_queue() as u32,
            local: tcp
                .local_endpoint()
                .map_or(listen_address(bound.unwrap_or(UNBOUND), family), address_of),
            peer: tcp.remote_endpoint().map_or(unbound, address_of),
        }
    }

    pub fn kind(&mut self, badge: usize) -> Result<u8, Error> {
        let id = self.socket_of(badge)?;
        Ok(match self.socket(id).kind {
            Kind::Stream => STREAM,
            Kind::Datagram => DATAGRAM,
            Kind::Echo => ECHO,
        })
    }

    fn stream_of(&mut self, badge: usize) -> Result<&mut tcp::Socket<'static>, Error> {
        let id = self.socket_of(badge)?;
        let socket = self.socket(id);
        let (kind, handle) = (socket.kind, socket.handle);
        match kind {
            Kind::Stream => Ok(self.set.get_mut::<tcp::Socket>(handle)),
            Kind::Datagram | Kind::Echo => Err(Error::Unsupported),
        }
    }

    pub fn option(&mut self, badge: usize, name: u8) -> Result<u32, Error> {
        let id = self.socket_of(badge)?;
        let socket = self.socket(id);
        match name {
            OPTION_LINGER => return Ok(socket.linger),
            OPTION_REUSE_ADDRESS => return Ok(socket.reuse_address.into()),
            OPTION_BROADCAST => return Ok(socket.broadcast.into()),
            OPTION_LISTENING => return Ok(socket.listening.into()),
            _ => {}
        }
        let handle = socket.handle;
        if socket.kind != Kind::Stream {
            return match name {
                OPTION_HOP_LIMIT => Ok(self.messages(id).hop_limit().map_or(DEFAULT_HOP_LIMIT, u32::from)),
                OPTION_SEND_BUFFER | OPTION_RECEIVE_BUFFER => Ok(BUFFER_BYTES as u32),
                _ => Err(Error::Unsupported),
            };
        }
        let tcp = self.set.get::<tcp::Socket>(handle);
        match name {
            OPTION_NO_DELAY => Ok(u32::from(!tcp.nagle_enabled())),
            OPTION_KEEP_ALIVE => Ok(tcp.keep_alive().map_or(0, |interval| interval.secs() as u32)),
            OPTION_KEEP_ALIVE_INTERVAL => Ok(tcp.probe_interval().secs() as u32),
            OPTION_KEEP_ALIVE_COUNT => Ok(tcp.probe_count()),
            OPTION_HOP_LIMIT => Ok(tcp.hop_limit().map_or(DEFAULT_HOP_LIMIT, u32::from)),
            OPTION_SEND_BUFFER => Ok(STREAM_SEND_BYTES as u32),
            OPTION_RECEIVE_BUFFER => Ok(STREAM_RECEIVE_BYTES as u32),
            _ => Err(Error::Unsupported),
        }
    }

    pub fn set_option(&mut self, badge: usize, name: u8, value: u32) -> Result<(), Error> {
        let id = self.socket_of(badge)?;
        let socket = self.socket(id);
        match name {
            OPTION_LINGER => {
                socket.linger = value;
                return Ok(());
            }
            OPTION_REUSE_ADDRESS => {
                socket.reuse_address = value != 0;
                return Ok(());
            }
            OPTION_BROADCAST => {
                socket.broadcast = value != 0;
                return Ok(());
            }
            _ => {}
        }
        if name == OPTION_HOP_LIMIT {
            let limit = u8::try_from(value).ok().filter(|&l| l != 0).ok_or(Error::Invalid)?;
            let (kind, handle) = (socket.kind, socket.handle);
            match kind {
                Kind::Stream => self.set.get_mut::<tcp::Socket>(handle).set_hop_limit(Some(limit)),
                Kind::Datagram | Kind::Echo => self.messages(id).set_hop_limit(limit),
            }
            return Ok(());
        }
        let tcp = self.stream_of(badge)?;
        let positive = (1..=PROBE_LIMIT).contains(&value);
        match name {
            OPTION_NO_DELAY => tcp.set_nagle_enabled(value == 0),
            OPTION_KEEP_ALIVE => tcp.set_keep_alive((value != 0).then(|| Duration::from_secs(u64::from(value)))),
            OPTION_KEEP_ALIVE_INTERVAL if positive => tcp.set_probe_interval(Duration::from_secs(u64::from(value))),
            OPTION_KEEP_ALIVE_COUNT if positive => tcp.set_probe_count(value),
            OPTION_KEEP_ALIVE_INTERVAL | OPTION_KEEP_ALIVE_COUNT => return Err(Error::Invalid),
            _ => return Err(Error::Unsupported),
        }
        Ok(())
    }

    pub fn take_error(&mut self, badge: usize) -> Result<u32, Error> {
        let id = self.socket_of(badge)?;
        self.note_failure(id);
        Ok(self.socket(id).error.take().map_or(0, |e| {
            use hxproto::Status;
            e.status() as u32
        }))
    }

    pub fn shutdown(&mut self, badge: usize, how: u8) -> Result<(), Error> {
        let id = self.socket_of(badge)?;
        let socket = self.socket(id);
        if socket.kind == Kind::Stream && !socket.connected {
            return Err(Error::NotConnected);
        }
        if how & SHUT_READ != 0 {
            socket.read_shut = true;
        }
        if how & SHUT_WRITE != 0 && socket.kind == Kind::Stream {
            let handle = socket.handle;
            self.set.get_mut::<tcp::Socket>(handle).close();
        }
        Ok(())
    }

    fn read_stream(&mut self, id: usize, count: u32) -> Option<Result<Bytes<IO_BYTES>, Error>> {
        self.note_failure(id);
        let socket = self.socket(id);
        if !socket.connected
            && let Some(error) = socket.error.take()
        {
            return Some(Err(error));
        }
        if socket.read_shut {
            return Some(Ok(Bytes::new()));
        }
        if !socket.connected {
            return Some(Err(Error::NotConnected));
        }
        let handle = socket.handle;
        let tcp = self.set.get_mut::<tcp::Socket>(handle);
        if tcp.can_recv() {
            let mut buffer = [0u8; IO_BYTES];
            let wanted = (count as usize).min(IO_BYTES);
            let n = tcp.recv_slice(&mut buffer[..wanted]).unwrap_or(0);
            return Some(Ok(bytes_of(&buffer[..n])));
        }
        if let Some(error) = self.socket(id).error.take() {
            return Some(Err(error));
        }
        match self.set.get::<tcp::Socket>(handle).may_recv() {
            true => None,
            false => Some(Ok(Bytes::new())),
        }
    }

    fn read_datagram(&mut self, id: usize, count: u32) -> Option<Result<(Bytes<IO_BYTES>, Address), Error>> {
        let socket = self.socket(id);
        if socket.read_shut {
            return Some(Ok((Bytes::new(), Address::default())));
        }
        let peer = socket.peer;
        loop {
            let (data, from) = self.messages(id).receive()?;
            if peer.is_some_and(|p| p != from) {
                continue;
            }
            let wanted = (count as usize).min(IO_BYTES).min(data.len());
            return Some(Ok((bytes_of(&data[..wanted]), address_of(from))));
        }
    }

    fn write_stream(&mut self, id: usize, data: &[u8]) -> Option<Result<u32, Error>> {
        self.note_failure(id);
        let socket = self.socket(id);
        if let Some(error) = socket.error.take() {
            return Some(Err(error));
        }
        if !socket.connected {
            return Some(Err(Error::NotConnected));
        }
        let handle = socket.handle;
        let tcp = self.set.get_mut::<tcp::Socket>(handle);
        if !tcp.may_send() {
            return Some(Err(Error::BrokenPipe));
        }
        if !tcp.can_send() {
            return None;
        }
        Some(tcp.send_slice(data).map(|n| n as u32).map_err(|_| Error::BrokenPipe))
    }

    fn write_datagram(&mut self, id: usize, data: &[u8], to: IpEndpoint) -> Option<Result<u32, Error>> {
        if !self.reaches(to.addr) {
            return Some(Err(Error::NetworkDown));
        }
        if let Err(e) = self.ensure_bound(id) {
            return Some(Err(e));
        }
        if data.len() > longest_datagram(&to) {
            return Some(Err(Error::MessageTooLong));
        }
        self.messages(id).send(data, to)
    }

    fn defer_or_block(caller: &Caller, wait: bool) -> Result<Deferred, Error> {
        match wait {
            true => caller.defer().ok_or(Error::NoMemory),
            false => Err(Error::WouldBlock),
        }
    }

    pub fn read(&mut self, caller: &Caller, count: u32, wait: bool) -> Result<Bytes<IO_BYTES>, Error> {
        let id = self.socket_of(caller.badge)?;
        let socket = self.socket(id);
        let (kind, idle) = (socket.kind, socket.readers.is_empty());
        let ready = match kind {
            Kind::Stream if idle => self.read_stream(id, count),
            Kind::Datagram | Kind::Echo if idle => self.read_datagram(id, count).map(|r| r.map(|(data, _)| data)),
            _ => None,
        };
        if let Some(result) = ready {
            return result;
        }
        let deferred = Self::defer_or_block(caller, wait)?;
        self.socket(id).readers.push_back(Reader::Read(deferred, count));
        Ok(Bytes::new())
    }

    pub fn receive_from(
        &mut self,
        caller: &Caller,
        count: u32,
        wait: bool,
    ) -> Result<(Bytes<IO_BYTES>, Address), Error> {
        let id = self.socket_of(caller.badge)?;
        if self.socket(id).kind == Kind::Stream {
            let data = self.read(caller, count, wait)?;
            return Ok((data, Address::default()));
        }
        if self.socket(id).readers.is_empty()
            && let Some(result) = self.read_datagram(id, count)
        {
            return result;
        }
        let deferred = Self::defer_or_block(caller, wait)?;
        self.socket(id).readers.push_back(Reader::From(deferred, count));
        Ok((Bytes::new(), Address::default()))
    }

    pub fn write(&mut self, caller: &Caller, data: Bytes<IO_BYTES>, wait: bool) -> Result<u32, Error> {
        let id = self.socket_of(caller.badge)?;
        let socket = self.socket(id);
        let (kind, idle, peer) = (socket.kind, socket.writers.is_empty(), socket.peer);
        let ready = match kind {
            Kind::Stream if idle => self.write_stream(id, data.as_slice()),
            Kind::Datagram | Kind::Echo => match peer {
                None => Some(Err(Error::NotConnected)),
                Some(_) if !idle => None,
                Some(peer) => self.write_datagram(id, data.as_slice(), peer),
            },
            Kind::Stream => None,
        };
        if let Some(result) = ready {
            return result;
        }
        let copy = copied(data.as_slice())?;
        let deferred = Self::defer_or_block(caller, wait)?;
        self.socket(id).writers.push_back(Writer::Write(deferred, copy));
        Ok(0)
    }

    pub fn send_to(&mut self, caller: &Caller, data: Bytes<IO_BYTES>, to: Address, wait: bool) -> Result<u32, Error> {
        let id = self.socket_of(caller.badge)?;
        if self.socket(id).kind == Kind::Stream {
            return self.write(caller, data, wait);
        }
        let to = endpoint_of(&to)?;
        if self.socket(id).writers.is_empty()
            && let Some(result) = self.write_datagram(id, data.as_slice(), to)
        {
            return result;
        }
        let copy = copied(data.as_slice())?;
        let deferred = Self::defer_or_block(caller, wait)?;
        self.socket(id).writers.push_back(Writer::To(deferred, copy, to));
        Ok(0)
    }

    pub fn stage(&mut self, badge: usize, part: &[u8], first: bool) -> Result<(), Error> {
        self.socket_of(badge)?;
        self.drafts.stage(badge, part, first).map_err(refused)
    }

    pub fn rest(&mut self, badge: usize) -> Bytes<IO_BYTES> {
        self.drafts.rest(badge)
    }

    pub fn send_message(
        &mut self,
        caller: &Caller,
        last: &[u8],
        staged: bool,
        to: Option<Address>,
        wait: bool,
    ) -> Result<u32, Error> {
        let id = self.socket_of(caller.badge)?;
        let message = self.drafts.finish(caller.badge, last, staged).map_err(refused)?;
        if self.socket(id).kind == Kind::Stream {
            return Err(Error::Unsupported);
        }
        let to = match to {
            Some(address) => endpoint_of(&address)?,
            None => self.socket(id).peer.ok_or(Error::NotConnected)?,
        };
        if self.socket(id).writers.is_empty()
            && let Some(result) = self.write_datagram(id, &message, to)
        {
            return result;
        }
        let deferred = Self::defer_or_block(caller, wait)?;
        self.socket(id).writers.push_back(Writer::To(deferred, message, to));
        Ok(0)
    }

    pub fn receive_message(
        &mut self,
        badge: usize,
        count: usize,
        keep: bool,
    ) -> Result<(Bytes<IO_BYTES>, u32, Address), Error> {
        let id = self.socket_of(badge)?;
        let socket = self.socket(id);
        if socket.kind == Kind::Stream {
            return Err(Error::Unsupported);
        }
        if socket.read_shut {
            return Ok((Bytes::new(), 0, Address::default()));
        }
        if !socket.readers.is_empty() {
            return Err(Error::WouldBlock);
        }
        let peer = socket.peer;
        while let Some((_, from)) = self.messages(id).first()
            && peer.is_some_and(|p| p != from)
        {
            self.messages(id).receive();
        }
        let next = self.messages(id);
        let (data, from) = match keep {
            true => next.first(),
            false => next.receive(),
        }
        .ok_or(Error::WouldBlock)?;
        let data = data.to_vec();
        let data = data.as_slice();
        let first = self.drafts.hand_out(badge, data, count);
        Ok((first, data.len() as u32, address_of(from)))
    }

    pub fn peek(&mut self, badge: usize, offset: usize, count: usize) -> Result<Bytes<IO_BYTES>, Error> {
        let id = self.socket_of(badge)?;
        let socket = self.socket(id);
        if socket.kind != Kind::Stream {
            return Err(Error::Unsupported);
        }
        if let Some(error) = socket.error {
            return Err(error);
        }
        if !socket.connected {
            return Err(Error::NotConnected);
        }
        if socket.read_shut {
            return Ok(Bytes::new());
        }
        let handle = socket.handle;
        let tcp = self.set.get_mut::<tcp::Socket>(handle);
        if !tcp.can_recv() {
            return if tcp.may_recv() {
                Err(Error::WouldBlock)
            } else {
                Ok(Bytes::new())
            };
        }
        let mut seen = filled(0, offset.saturating_add(count.min(IO_BYTES)).min(STREAM_RECEIVE_BYTES))?;
        let n = tcp.peek_slice(&mut seen).map_err(|_| Error::BrokenPipe)?;
        Ok(bytes_of(seen[..n].get(offset..).unwrap_or_default()))
    }

    pub fn waiting(&mut self, badge: usize) -> Result<(u32, u32), Error> {
        let id = self.socket_of(badge)?;
        let socket = self.socket(id);
        let (kind, handle) = (socket.kind, socket.handle);
        if socket.listening {
            let ready = socket.backlog.clone().into_iter().chain([handle]).filter(|&h| {
                let state = self.set.get::<tcp::Socket>(h).state();
                matches!(state, tcp::State::Established | tcp::State::CloseWait)
            });
            return Ok((ready.count() as u32, 0));
        }
        let (readable, writable) = match kind {
            Kind::Datagram | Kind::Echo => {
                let first = self.messages(id).first().map_or(0, |(data, _)| data.len());
                (first, BUFFER_BYTES)
            }
            Kind::Stream => {
                let tcp = self.set.get::<tcp::Socket>(handle);
                (tcp.recv_queue(), tcp.send_capacity() - tcp.send_queue())
            }
        };
        Ok((readable as u32, writable as u32))
    }

    fn readiness(&mut self, id: usize) -> u16 {
        self.note_failure(id);
        let socket = self.socket(id);
        let (kind, handle, listening, connected, error) = (
            socket.kind,
            socket.handle,
            socket.listening,
            socket.connected,
            socket.error.is_some(),
        );
        let backlog: Vec<SocketHandle> = socket.backlog.clone();
        let failed = if error { READY_ERROR } else { 0 };
        match kind {
            Kind::Datagram | Kind::Echo => {
                let messages = self.messages(id);
                let read = if messages.can_receive() { READY_READ } else { 0 };
                let write = if messages.can_send() { READY_WRITE } else { 0 };
                read | write | failed
            }
            Kind::Stream if listening => {
                let pending = core::iter::once(handle).chain(backlog).any(|h| self.established(h));
                if pending { READY_READ } else { 0 }
            }
            Kind::Stream if !connected => failed | if error { READY_HANGUP } else { 0 },
            Kind::Stream => {
                let tcp = self.set.get::<tcp::Socket>(handle);
                let read = if tcp.can_recv() || !tcp.may_recv() {
                    READY_READ
                } else {
                    0
                };
                let write = if tcp.can_send() { READY_WRITE } else { 0 };
                let hangup = if !tcp.may_send() && !tcp.may_recv() {
                    READY_HANGUP
                } else {
                    0
                };
                read | write | hangup | failed
            }
        }
    }

    pub fn poll_socket(&mut self, badge: usize, events: u16, signal: Option<Cap>) -> Result<u16, Error> {
        let id = match self.socket_of(badge) {
            Ok(id) => id,
            Err(e) => {
                if let Some(cap) = signal {
                    drop_cap(cap);
                }
                return Err(e);
            }
        };
        let ready = self.readiness(id) & (events | READY_ERROR | READY_HANGUP);
        match signal {
            Some(Cap::Slot(cap)) if ready == 0 => self.socket(id).watchers.add(Watcher { owner: badge, cap }),
            Some(cap) => drop_cap(cap),
            None => {}
        }
        Ok(ready)
    }

    fn finish_connect(&mut self, id: usize) {
        let socket = self.socket(id);
        let Some(started) = socket.connecting else {
            return;
        };
        let handle = socket.handle;
        let tcp = self.set.get_mut::<tcp::Socket>(handle);
        let outcome = match tcp.state() {
            tcp::State::SynSent | tcp::State::SynReceived => return,
            tcp::State::Closed if now() - started >= CONNECT_TIMEOUT => Err(Error::TimedOut),
            tcp::State::Closed => Err(Error::ConnectionRefused),
            _ => Ok(()),
        };
        tcp.set_timeout(Some(DELIVERY_TIMEOUT));
        let socket = self.socket(id);
        socket.connecting = None;
        socket.connected = outcome.is_ok();
        match socket.connector.take() {
            Some(d) => d.reply::<msg::connect_to>(outcome),
            None => socket.error = outcome.err(),
        }
    }

    fn serve_readers(&mut self, id: usize) {
        while let Some(reader) = self.socket(id).readers.pop_front() {
            let (count, from) = match &reader {
                Reader::Read(_, c) => (*c, false),
                Reader::From(_, c) => (*c, true),
            };
            let result = match self.socket(id).kind {
                Kind::Stream => self.read_stream(id, count).map(|r| r.map(|d| (d, Address::default()))),
                Kind::Datagram | Kind::Echo => self.read_datagram(id, count),
            };
            let Some(result) = result else {
                self.socket(id).readers.push_front(reader);
                return;
            };
            match (reader, from) {
                (Reader::Read(d, _), _) => d.reply::<msg::read>(result.map(|(data, _)| data)),
                (Reader::From(d, _), _) => d.reply::<msg::receive_from>(result),
            }
        }
    }

    fn serve_writers(&mut self, id: usize) {
        while let Some(writer) = self.socket(id).writers.pop_front() {
            let (kind, peer) = (self.socket(id).kind, self.socket(id).peer);
            let result = match (&writer, kind) {
                (Writer::Write(_, data), Kind::Stream) => self.write_stream(id, data),
                (Writer::Write(_, data), Kind::Datagram | Kind::Echo) => match peer {
                    Some(p) => self.write_datagram(id, data, p),
                    None => Some(Err(Error::NotConnected)),
                },
                (Writer::To(_, data, to), _) => self.write_datagram(id, data, *to),
            };
            let Some(result) = result else {
                self.socket(id).writers.push_front(writer);
                return;
            };
            match writer {
                Writer::Write(d, _) => d.reply::<msg::write>(result),
                Writer::To(d, _, _) => d.reply::<msg::send_to>(result),
            }
        }
    }

    fn serve_acceptors(&mut self, id: usize) {
        while self.socket(id).acceptors.front().is_some() {
            match self.take_connection(id) {
                Ok(None) => return,
                Ok(Some(connection)) => {
                    if let Some(d) = self.socket(id).acceptors.pop_front() {
                        d.reply::<msg::accept>(Ok(connection));
                    }
                }
                Err(e) => {
                    if let Some(d) = self.socket(id).acceptors.pop_front() {
                        d.reply::<msg::accept>(Err(e));
                    }
                }
            }
        }
    }

    fn pump(&mut self) {
        for id in 0..self.sockets.len() {
            if self.sockets[id].is_none() {
                continue;
            }
            if self.socket(id).kind == Kind::Stream {
                self.finish_connect(id);
                self.serve_acceptors(id);
            }
            self.serve_readers(id);
            self.serve_writers(id);
            if !self.socket(id).watchers.is_empty() && self.readiness(id) != 0 {
                self.socket(id).watchers.wake_all();
            }
        }
        self.serve_queries();
    }

    pub fn resolve(&mut self, caller: &Caller, host: Bytes<HOST_BYTES>) -> Result<Resolved, Error> {
        let name = core::str::from_utf8(host.as_slice()).map_err(|_| Error::Invalid)?;
        if self.lease.and_then(|l| l.dns).is_none() {
            return Err(Error::NotFound);
        }
        let dns = self.set.get_mut::<dns::Socket>(self.dns);
        let query = dns
            .start_query(self.iface.context(), name, DnsQueryType::A)
            .map_err(|e| match e {
                dns::StartQueryError::NoFreeSlot => Error::Busy,
                _ => Error::Invalid,
            })?;
        let reply = caller.defer().ok_or(Error::NoMemory)?;
        self.queries.push(Query { query, reply });
        Ok(Resolved::default())
    }

    fn serve_queries(&mut self) {
        let dns = self.set.get_mut::<dns::Socket>(self.dns);
        let mut index = 0;
        while index < self.queries.len() {
            let result = match dns.get_query_result(self.queries[index].query) {
                Err(dns::GetQueryResultError::Pending) => {
                    index += 1;
                    continue;
                }
                Err(dns::GetQueryResultError::Failed) => Err(Error::NotFound),
                Ok(addresses) => {
                    let mut resolved = Resolved::default();
                    for address in addresses.iter() {
                        resolved.push(address_of(IpEndpoint::new(*address, 0)));
                    }
                    Ok(resolved)
                }
            };
            let query = self.queries.swap_remove(index);
            query.reply.reply::<msg::resolve>(result);
        }
    }
}

fn refused(why: Refused) -> Error {
    match why {
        Refused::Oversized => Error::MessageTooLong,
        Refused::NoMemory => Error::NoMemory,
    }
}
