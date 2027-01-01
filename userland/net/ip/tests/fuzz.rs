use std::cell::RefCell;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicU64, Ordering};

use hxip::fragments::Reassembler;
use hxip::iface::{Config, Interface, SocketSet};
use hxip::phy::{ChecksumCapabilities, Device, DeviceCapabilities, Medium, RxToken, TxToken};
use hxip::socket::{dhcpv4, dns, icmp, tcp, udp};
use hxip::time::Instant;
use hxip::wire::{DnsQueryType, EthernetAddress, IpAddress, IpCidr, Ipv4Address, Ipv6Address};

const SEQUENCES: &[&[u8]] = include!("seeds.in");
const MTU: usize = 1514;

#[derive(Default)]
struct Wire {
    incoming: VecDeque<Vec<u8>>,
    sent: RefCell<Vec<u8>>,
}

struct Frame(Vec<u8>);

struct Sink<'a>(&'a RefCell<Vec<u8>>);

impl RxToken for Frame {
    fn consume<R, F: FnOnce(&[u8]) -> R>(self, f: F) -> R {
        f(&self.0)
    }
}

impl TxToken for Sink<'_> {
    fn consume<R, F: FnOnce(&mut [u8]) -> R>(self, len: usize, f: F) -> R {
        let mut frame = vec![0; len];
        let result = f(&mut frame);
        if is_datagram(&frame) && frame[36..38] == DNS_PORT {
            *self.0.borrow_mut() = frame;
        }
        result
    }
}

const DNS_PORT: [u8; 2] = [0, 53];

fn is_datagram(frame: &[u8]) -> bool {
    frame.len() > 44 && frame[12..14] == [8, 0] && frame[23] == 17
}

fn aim_at_query(frame: &mut [u8], query: &[u8]) {
    if is_datagram(frame) && is_datagram(query) && frame[34..36] == DNS_PORT {
        frame[36..38].copy_from_slice(&query[34..36]);
        frame[42..44].copy_from_slice(&query[42..44]);
    }
}

impl Device for Wire {
    type RxToken<'a> = Frame;
    type TxToken<'a> = Sink<'a>;

    fn receive(&mut self, _: Instant) -> Option<(Frame, Sink<'_>)> {
        let frame = self.incoming.pop_front()?;
        Some((Frame(frame), Sink(&self.sent)))
    }

    fn transmit(&mut self, _: Instant) -> Option<Sink<'_>> {
        Some(Sink(&self.sent))
    }

    fn capabilities(&self) -> DeviceCapabilities {
        let mut capabilities = DeviceCapabilities::default();
        capabilities.medium = Medium::Ethernet;
        capabilities.max_transmission_unit = MTU;
        capabilities.checksum = ChecksumCapabilities::ignored();
        capabilities
    }
}

fn counter() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    NEXT.fetch_add(0x1234_5678_9abc_def1, Ordering::Relaxed)
}

fn frames(mut input: &[u8]) -> Vec<Vec<u8>> {
    let mut frames = Vec::new();
    while let Some((length, rest)) = input.split_at_checked(2) {
        let length = usize::from(u16::from_be_bytes([length[0], length[1]]));
        let (frame, rest) = rest.split_at(length.min(rest.len()).min(MTU));
        frames.push(frame.to_vec());
        input = rest;
    }
    frames
}

fn packets<'a, M: Clone>() -> hxip::storage::PacketBuffer<'a, M> {
    hxip::storage::PacketBuffer::new(vec![hxip::storage::PacketMetadata::EMPTY; 8], vec![0; 4096])
}

fn receive(input: &[u8]) {
    let mut wire = Wire::default();
    let hardware = EthernetAddress([2, 0, 0, 0, 0, 2]);
    let mut interface = Interface::new(
        Config::new(hardware.into(), counter),
        &mut wire,
        Instant::from_millis(0),
    );
    interface.update_ip_addrs(|addresses| {
        let _ = addresses.push(IpCidr::new(IpAddress::Ipv4(Ipv4Address::new(10, 0, 0, 2)), 24));
        let _ = addresses.push(IpCidr::new(
            IpAddress::Ipv6(Ipv6Address::new(0xfe80, 0, 0, 0, 0, 0, 0, 2)),
            64,
        ));
    });
    let mut sockets = SocketSet::new(Vec::new());
    let datagrams = sockets.add(udp::Socket::new(packets(), packets()));
    let stream = sockets.add(tcp::Socket::new(
        tcp::SocketBuffer::new(vec![0; 4096]),
        tcp::SocketBuffer::new(vec![0; 4096]),
    ));
    let echoes = sockets.add(icmp::Socket::new(packets(), packets()));
    let dhcp = sockets.add(dhcpv4::Socket::new());
    let server = IpAddress::Ipv4(Ipv4Address::new(10, 0, 0, 1));
    let names = sockets.add(dns::Socket::new(&[server], vec![]));
    let query = sockets
        .get_mut::<dns::Socket>(names)
        .start_query(interface.context(), "example.com", DnsQueryType::A)
        .ok();
    let _ = sockets.get_mut::<udp::Socket>(datagrams).bind(53);
    let _ = sockets.get_mut::<tcp::Socket>(stream).listen(80);
    let _ = sockets.get_mut::<icmp::Socket>(echoes).bind(icmp::Endpoint::Ident(7));
    let mut reassembler = Reassembler::new();
    for (step, frame) in frames(input).into_iter().enumerate().take(64) {
        let now = Instant::from_millis(step as i64 * 700);
        if let Some(mut frame) = reassembler.accept(frame, now) {
            aim_at_query(&mut frame, &wire.sent.borrow());
            wire.incoming.push_back(frame);
        }
        let _ = interface.poll(now, &mut wire, &mut sockets);
        let mut scratch = [0; 512];
        let _ = sockets.get_mut::<udp::Socket>(datagrams).recv_slice(&mut scratch);
        let _ = sockets.get_mut::<tcp::Socket>(stream).recv_slice(&mut scratch);
        let _ = sockets.get_mut::<tcp::Socket>(stream).send_slice(b"answer");
        let _ = sockets.get_mut::<icmp::Socket>(echoes).recv_slice(&mut scratch);
        let _ = sockets.get_mut::<dhcpv4::Socket>(dhcp).poll();
        if let Some(handle) = query
            && step > 0
            && sockets.get_mut::<dns::Socket>(names).get_query_result(handle) != Err(dns::GetQueryResultError::Pending)
        {
            break;
        }
    }
}

#[test]
fn hostile_frames_do_not_crash_the_stack() {
    hxfuzz::run("network", SEQUENCES, receive);
}
