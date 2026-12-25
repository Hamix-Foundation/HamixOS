use alloc::vec::Vec;

use crate::time::{Duration, Instant};
use crate::wire::{EthernetFrame, EthernetProtocol, IpAddress, IpProtocol, Ipv4Packet, Ipv6Packet};

const ETHERNET_HEADER_BYTES: usize = 14;
const IPV6_HEADER_BYTES: usize = 40;
const IPV6_EXTENSION_BYTES: usize = 8;
const UNIT_BYTES: usize = 8;
const LONGEST_PACKET: usize = 65535;
const MAX_PARTIALS: usize = 8;
const MAX_PIECES: usize = 128;
const LIFETIME: Duration = Duration::from_secs(30);
const MORE: u16 = 1;

fn put(out: &mut Vec<u8>, frame: &[u8], header: &[u8]) {
    out.clear();
    out.extend_from_slice(&frame[..ETHERNET_HEADER_BYTES]);
    out.extend_from_slice(header);
}

fn split_v4(frame: &[u8], mtu: usize, ident: u32, mut emit: impl FnMut(&[u8])) {
    let Ok(packet) = Ipv4Packet::new_checked(&frame[ETHERNET_HEADER_BYTES..]) else {
        return;
    };
    let header = usize::from(packet.header_len());
    let payload = packet.payload();
    let step = mtu.saturating_sub(header) / UNIT_BYTES * UNIT_BYTES;
    if step == 0 {
        return;
    }
    let mut out = Vec::with_capacity(ETHERNET_HEADER_BYTES + mtu);
    for (i, piece) in payload.chunks(step).enumerate() {
        put(&mut out, frame, &frame[ETHERNET_HEADER_BYTES..][..header]);
        out.extend_from_slice(piece);
        let mut packet = Ipv4Packet::new_unchecked(&mut out[ETHERNET_HEADER_BYTES..]);
        packet.set_total_len((header + piece.len()) as u16);
        packet.set_ident(ident as u16);
        packet.set_dont_frag(false);
        packet.set_more_frags((i + 1) * step < payload.len());
        packet.set_frag_offset((i * step) as u16);
        packet.fill_checksum();
        emit(&out);
    }
}

fn split_v6(frame: &[u8], mtu: usize, ident: u32, mut emit: impl FnMut(&[u8])) {
    let Ok(packet) = Ipv6Packet::new_checked(&frame[ETHERNET_HEADER_BYTES..]) else {
        return;
    };
    let payload = packet.payload();
    let step = mtu.saturating_sub(IPV6_HEADER_BYTES + IPV6_EXTENSION_BYTES) / UNIT_BYTES * UNIT_BYTES;
    if step == 0 {
        return;
    }
    let mut out = Vec::with_capacity(ETHERNET_HEADER_BYTES + mtu);
    for (i, piece) in payload.chunks(step).enumerate() {
        let more = u16::from((i + 1) * step < payload.len()) * MORE;
        let place = (i * step) as u16 | more;
        put(&mut out, frame, &frame[ETHERNET_HEADER_BYTES..][..IPV6_HEADER_BYTES]);
        out.extend_from_slice(&[u8::from(packet.next_header()), 0]);
        out.extend_from_slice(&place.to_be_bytes());
        out.extend_from_slice(&ident.to_be_bytes());
        out.extend_from_slice(piece);
        let mut packet = Ipv6Packet::new_unchecked(&mut out[ETHERNET_HEADER_BYTES..]);
        packet.set_next_header(IpProtocol::Ipv6Frag);
        packet.set_payload_len((IPV6_EXTENSION_BYTES + piece.len()) as u16);
        emit(&out);
    }
}

pub fn split(frame: &[u8], mtu: usize, ident: u32, emit: impl FnMut(&[u8])) {
    match EthernetFrame::new_checked(frame).map(|f| f.ethertype()) {
        Ok(EthernetProtocol::Ipv4) => split_v4(frame, mtu, ident, emit),
        Ok(EthernetProtocol::Ipv6) => split_v6(frame, mtu, ident, emit),
        _ => {}
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Key {
    source: IpAddress,
    destination: IpAddress,
    ident: u32,
    protocol: IpProtocol,
}

struct Piece<'a> {
    key: Key,
    header: &'a [u8],
    data: &'a [u8],
    offset: usize,
    more: bool,
}

impl Piece<'_> {
    fn longest(&self) -> usize {
        match self.key.source {
            IpAddress::Ipv4(_) => LONGEST_PACKET + ETHERNET_HEADER_BYTES - self.header.len(),
            IpAddress::Ipv6(_) => LONGEST_PACKET,
        }
    }
}

enum Seen<'a> {
    Whole,
    Broken,
    Piece(Piece<'a>),
}

fn look_v4(frame: &[u8]) -> Seen<'_> {
    let bytes = &frame[ETHERNET_HEADER_BYTES..];
    let Ok(packet) = Ipv4Packet::new_checked(bytes) else {
        return Seen::Whole;
    };
    if !packet.more_frags() && packet.frag_offset() == 0 {
        return Seen::Whole;
    }
    if !packet.verify_checksum() {
        return Seen::Broken;
    }
    let header = usize::from(packet.header_len());
    Seen::Piece(Piece {
        key: Key {
            source: packet.src_addr().into(),
            destination: packet.dst_addr().into(),
            ident: u32::from(packet.ident()),
            protocol: packet.next_header(),
        },
        header: &frame[..ETHERNET_HEADER_BYTES + header],
        data: &bytes[header..usize::from(packet.total_len())],
        offset: usize::from(packet.frag_offset()),
        more: packet.more_frags(),
    })
}

fn look_v6(frame: &[u8]) -> Seen<'_> {
    let bytes = &frame[ETHERNET_HEADER_BYTES..];
    let Ok(packet) = Ipv6Packet::new_checked(bytes) else {
        return Seen::Whole;
    };
    if packet.next_header() != IpProtocol::Ipv6Frag {
        return Seen::Whole;
    }
    let Some((extension, data)) = packet.payload().split_first_chunk::<IPV6_EXTENSION_BYTES>() else {
        return Seen::Broken;
    };
    let [next, _, high, low, a, b, c, d] = *extension;
    let place = u16::from_be_bytes([high, low]);
    Seen::Piece(Piece {
        key: Key {
            source: packet.src_addr().into(),
            destination: packet.dst_addr().into(),
            ident: u32::from_be_bytes([a, b, c, d]),
            protocol: IpProtocol::from(next),
        },
        header: &frame[..ETHERNET_HEADER_BYTES + IPV6_HEADER_BYTES],
        data,
        offset: usize::from(place) / UNIT_BYTES * UNIT_BYTES,
        more: place & MORE != 0,
    })
}

struct Partial {
    key: Key,
    since: Instant,
    header: Vec<u8>,
    data: Vec<u8>,
    ranges: Vec<(usize, usize)>,
    total: Option<usize>,
}

enum Progress {
    Waiting,
    Spoiled,
    Complete,
}

impl Partial {
    fn add(&mut self, piece: &Piece<'_>) -> Progress {
        let range = (piece.offset, piece.offset + piece.data.len());
        let uneven = piece.more && !piece.data.len().is_multiple_of(UNIT_BYTES);
        if uneven || piece.data.is_empty() || range.1 > piece.longest() {
            return Progress::Spoiled;
        }
        if self.ranges.contains(&range) {
            return Progress::Waiting;
        }
        let overlaps = self.ranges.iter().any(|r| r.0 < range.1 && range.0 < r.1);
        let beyond = self.total.is_some_and(|total| range.1 > total || !piece.more);
        let short = !piece.more && self.ranges.iter().any(|r| r.1 > range.1);
        if overlaps || beyond || short || self.ranges.len() == MAX_PIECES {
            return Progress::Spoiled;
        }
        if !piece.more {
            self.total = Some(range.1);
        }
        if piece.offset == 0 {
            self.header = piece.header.to_vec();
        }
        if self.data.len() < range.1 {
            self.data.resize(range.1, 0);
        }
        self.data[range.0..range.1].copy_from_slice(piece.data);
        self.ranges.push(range);
        let received: usize = self.ranges.iter().map(|r| r.1 - r.0).sum();
        match self.total {
            Some(total) if total == received => Progress::Complete,
            _ => Progress::Waiting,
        }
    }

    fn finish(self) -> Vec<u8> {
        let mut frame = self.header;
        let header = frame.len() - ETHERNET_HEADER_BYTES;
        frame.extend_from_slice(&self.data);
        let packet = &mut frame[ETHERNET_HEADER_BYTES..];
        match self.key.source {
            IpAddress::Ipv4(_) => {
                let mut packet = Ipv4Packet::new_unchecked(packet);
                packet.set_total_len((header + self.data.len()) as u16);
                packet.set_more_frags(false);
                packet.set_frag_offset(0);
                packet.fill_checksum();
            }
            IpAddress::Ipv6(_) => {
                let mut packet = Ipv6Packet::new_unchecked(packet);
                packet.set_next_header(self.key.protocol);
                packet.set_payload_len(self.data.len() as u16);
            }
        }
        frame
    }
}

#[derive(Default)]
pub struct Reassembler {
    partials: Vec<Partial>,
}

impl Reassembler {
    pub const fn new() -> Self {
        Self { partials: Vec::new() }
    }

    pub fn accept(&mut self, frame: Vec<u8>, now: Instant) -> Option<Vec<u8>> {
        let seen = match EthernetFrame::new_checked(&frame[..]).map(|f| f.ethertype()) {
            Ok(EthernetProtocol::Ipv4) => look_v4(&frame),
            Ok(EthernetProtocol::Ipv6) => look_v6(&frame),
            _ => Seen::Whole,
        };
        match seen {
            Seen::Whole => Some(frame),
            Seen::Broken => None,
            Seen::Piece(piece) => self.collect(&piece, now),
        }
    }

    fn collect(&mut self, piece: &Piece<'_>, now: Instant) -> Option<Vec<u8>> {
        self.partials.retain(|p| now < p.since + LIFETIME);
        let index = match self.partials.iter().position(|p| p.key == piece.key) {
            Some(index) => index,
            None => {
                if self.partials.len() == MAX_PARTIALS {
                    self.partials.remove(0);
                }
                self.partials.push(Partial {
                    key: piece.key,
                    since: now,
                    header: Vec::new(),
                    data: Vec::new(),
                    ranges: Vec::new(),
                    total: None,
                });
                self.partials.len() - 1
            }
        };
        match self.partials[index].add(piece) {
            Progress::Waiting => None,
            Progress::Spoiled => {
                self.partials.remove(index);
                None
            }
            Progress::Complete => Some(self.partials.remove(index).finish()),
        }
    }
}
