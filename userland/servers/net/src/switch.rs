use alloc::collections::VecDeque;
use alloc::vec;
use alloc::vec::Vec;

use hxip::fragments::{self, Reassembler};
use hxip::phy::{self, DeviceCapabilities, Medium};
use hxip::time::Instant;
use hxip::wire::{ArpPacket, ArpRepr, EthernetAddress, EthernetFrame, EthernetProtocol, Ipv4Packet, Ipv6Packet};
use hxnic::{ETHERNET_MTU, IP_MTU};

use crate::wire::Wire;

const LOCAL_FRAMES: usize = 1024;
const BURST: usize = 16;
const LONGEST_FRAME: usize = ETHERNET_MTU - IP_MTU + u16::MAX as usize;

pub struct Switch {
    wire: Option<Wire>,
    mac: [u8; 6],
    enabled: bool,
    local: VecDeque<Vec<u8>>,
    reassembler: Reassembler,
    next_ident: u32,
    pub local_bytes: u64,
}

fn names_loopback(frame: &[u8]) -> bool {
    let Ok(frame) = EthernetFrame::new_checked(frame) else {
        return true;
    };
    match frame.ethertype() {
        EthernetProtocol::Ipv4 => Ipv4Packet::new_checked(frame.payload())
            .map_or(true, |p| p.src_addr().is_loopback() || p.dst_addr().is_loopback()),
        EthernetProtocol::Ipv6 => Ipv6Packet::new_checked(frame.payload())
            .map_or(true, |p| p.src_addr().is_loopback() || p.dst_addr().is_loopback()),
        EthernetProtocol::Arp => ArpPacket::new_checked(frame.payload())
            .and_then(|p| ArpRepr::parse(&p))
            .map_or(true, |arp| match arp {
                ArpRepr::EthernetIpv4 {
                    source_protocol_addr,
                    target_protocol_addr,
                    ..
                } => source_protocol_addr.is_loopback() || target_protocol_addr.is_loopback(),
                _ => true,
            }),
        EthernetProtocol::Unknown(_) => true,
    }
}

fn from_self(frame: &[u8], mac: [u8; 6]) -> bool {
    EthernetFrame::new_checked(frame).is_ok_and(|f| f.src_addr() == EthernetAddress(mac))
}

impl Switch {
    pub fn new(wire: Option<Wire>, fallback_mac: [u8; 6]) -> Self {
        let mac = wire.as_ref().map_or(fallback_mac, Wire::station);
        Self {
            enabled: wire.is_some(),
            wire,
            mac,
            local: VecDeque::new(),
            reassembler: Reassembler::new(),
            next_ident: hxrt::random::u64() as u32,
            local_bytes: 0,
        }
    }

    pub const fn mac(&self) -> [u8; 6] {
        self.mac
    }

    pub const fn wire(&self) -> Option<&Wire> {
        self.wire.as_ref()
    }

    pub fn acknowledge(&mut self) {
        if let Some(wire) = self.wire.as_mut() {
            wire.acknowledge();
        }
    }

    pub const fn enabled(&self) -> bool {
        self.enabled
    }

    pub const fn enable(&mut self, enabled: bool) {
        self.enabled = enabled;
    }

    pub fn has_local(&self) -> bool {
        !self.local.is_empty()
    }

    fn next_from_wire(&mut self, now: Instant) -> Option<Vec<u8>> {
        let wire = self.wire.as_mut()?;
        loop {
            let frame = wire.take_frame()?;
            if !self.enabled || names_loopback(&frame) || from_self(&frame, self.mac) {
                continue;
            }
            if let Some(whole) = self.reassembler.accept(frame, now) {
                return Some(whole);
            }
        }
    }

    fn send<R>(&mut self, length: usize, fill: impl FnOnce(&mut [u8]) -> R) -> R {
        let (local, local_bytes, mac, enabled) = (&mut self.local, &mut self.local_bytes, self.mac, self.enabled);
        let mut route = |frame: &[u8]| {
            let own = EthernetFrame::new_checked(frame).is_ok_and(|f| f.dst_addr() == EthernetAddress(mac));
            if own && local.len() < LOCAL_FRAMES {
                *local_bytes += frame.len() as u64;
                local.push_back(frame.to_vec());
            }
            enabled && !own && !names_loopback(frame)
        };
        if let Some(wire) = self.wire.as_mut().filter(|_| length <= ETHERNET_MTU) {
            return wire.send(length, fill, route);
        }
        let mut frame = vec![0u8; length];
        let result = fill(&mut frame);
        if route(&frame)
            && let Some(wire) = self.wire.as_mut()
        {
            self.next_ident = self.next_ident.wrapping_add(1);
            fragments::split(&frame, IP_MTU, self.next_ident, |piece| wire.send_frame(piece));
        }
        result
    }
}

pub struct Incoming(Vec<u8>);

impl phy::RxToken for Incoming {
    fn consume<R, F: FnOnce(&[u8]) -> R>(self, f: F) -> R {
        f(&self.0)
    }
}

pub struct Outgoing<'a>(&'a mut Switch);

impl phy::TxToken for Outgoing<'_> {
    fn consume<R, F: FnOnce(&mut [u8]) -> R>(self, length: usize, f: F) -> R {
        self.0.send(length, f)
    }
}

impl phy::Device for Switch {
    type RxToken<'a> = Incoming;
    type TxToken<'a> = Outgoing<'a>;

    fn receive(&mut self, now: Instant) -> Option<(Incoming, Outgoing<'_>)> {
        let local = self.local.pop_front();
        let frame = local.or_else(|| self.next_from_wire(now))?;
        Some((Incoming(frame), Outgoing(self)))
    }

    fn transmit(&mut self, _: Instant) -> Option<Outgoing<'_>> {
        let wire_ready = !self.enabled || self.wire.as_mut().is_none_or(Wire::can_send);
        (wire_ready && self.local.len() < LOCAL_FRAMES).then_some(Outgoing(self))
    }

    fn capabilities(&self) -> DeviceCapabilities {
        let mut caps = DeviceCapabilities::default();
        caps.medium = Medium::Ethernet;
        caps.max_transmission_unit = LONGEST_FRAME;
        caps.wire_ip_mtu = Some(IP_MTU);
        caps.max_burst_size = Some(BURST);
        caps
    }
}
