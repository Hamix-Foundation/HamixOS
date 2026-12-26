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
    wires: Vec<Wire>,
    active: Option<usize>,
    fallback_mac: [u8; 6],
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
    pub fn new(wires: Vec<Wire>, active: Option<usize>, fallback_mac: [u8; 6]) -> Self {
        Self {
            wires,
            active,
            fallback_mac,
            local: VecDeque::new(),
            reassembler: Reassembler::new(),
            next_ident: hxrt::random::u64() as u32,
            local_bytes: 0,
        }
    }

    pub fn mac(&self) -> [u8; 6] {
        self.active_wire().map_or(self.fallback_mac, Wire::station)
    }

    pub fn wires(&self) -> &[Wire] {
        &self.wires
    }

    pub fn wire_mut(&mut self, index: usize) -> Option<&mut Wire> {
        self.wires.get_mut(index)
    }

    pub fn active_wire(&self) -> Option<&Wire> {
        self.wires.get(self.active?)
    }

    pub const fn active(&self) -> Option<usize> {
        self.active
    }

    pub fn activate(&mut self, index: Option<usize>) {
        self.active = index.filter(|&index| index < self.wires.len());
    }

    pub fn acknowledge(&mut self) {
        self.wires.iter_mut().for_each(Wire::acknowledge);
    }

    pub fn tick(&mut self, now_ms: u64) -> (Option<u64>, bool) {
        let mut next = None;
        let mut has_changed = false;
        for wireless in self.wires.iter_mut().filter_map(Wire::wireless_mut) {
            let deadline = wireless.tick(now_ms);
            next = [next, deadline].into_iter().flatten().min();
            has_changed |= wireless.take_change();
        }
        (next, has_changed)
    }

    pub fn has_local(&self) -> bool {
        !self.local.is_empty()
    }

    fn next_from_wire(&mut self, now: Instant) -> Option<Vec<u8>> {
        let active = self.active;
        for (index, wire) in self.wires.iter_mut().enumerate() {
            while Some(index) != active && wire.take_frame().is_some() {}
        }
        let wire = self.wires.get_mut(active?)?;
        let mac = wire.station();
        loop {
            let frame = wire.take_frame()?;
            if names_loopback(&frame) || from_self(&frame, mac) {
                continue;
            }
            if let Some(whole) = self.reassembler.accept(frame, now) {
                return Some(whole);
            }
        }
    }

    fn send<R>(&mut self, length: usize, fill: impl FnOnce(&mut [u8]) -> R) -> R {
        let mac = self.mac();
        let mut wire = self.active.and_then(|active| self.wires.get_mut(active));
        let is_enabled = wire.is_some();
        let (local, local_bytes) = (&mut self.local, &mut self.local_bytes);
        let mut route = |frame: &[u8]| {
            let own = EthernetFrame::new_checked(frame).is_ok_and(|f| f.dst_addr() == EthernetAddress(mac));
            if own && local.len() < LOCAL_FRAMES {
                *local_bytes += frame.len() as u64;
                local.push_back(frame.to_vec());
            }
            is_enabled && !own && !names_loopback(frame)
        };
        if let Some(wire) = wire.as_mut().filter(|_| length <= ETHERNET_MTU) {
            return wire.send(length, fill, route);
        }
        let mut frame = vec![0u8; length];
        let result = fill(&mut frame);
        if route(&frame)
            && let Some(wire) = wire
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
        let wire = self.active.and_then(|active| self.wires.get_mut(active));
        let wire_ready = wire.is_none_or(Wire::can_send);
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
