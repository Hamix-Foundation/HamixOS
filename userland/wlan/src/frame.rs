use alloc::vec::Vec;

use crate::Address;

pub const HEADER_BYTES: usize = 24;
const QOS_BYTES: usize = 2;
const KIND_SHIFT: u8 = 2;
const SUBTYPE_SHIFT: u8 = 4;
const VERSION_MASK: u8 = 3;
const FRAGMENT_MASK: u16 = 0xf;
const SUBTYPE_QOS: u8 = 8;
const SUBTYPE_EMPTY: u8 = 4;
const AGGREGATED: u8 = 0x80;
const GROUP_BIT: u8 = 1;

pub const MANAGEMENT: u8 = 0;
pub const DATA: u8 = 2;
pub const ASSOCIATION_REQUEST: u8 = 0;
pub const ASSOCIATION_RESPONSE: u8 = 1;
pub const PROBE_REQUEST: u8 = 4;
pub const PROBE_RESPONSE: u8 = 5;
pub const BEACON: u8 = 8;
pub const DISASSOCIATION: u8 = 10;
pub const AUTHENTICATION: u8 = 11;
pub const DEAUTHENTICATION: u8 = 12;

pub const TO_NETWORK: u8 = 1;
pub const FROM_NETWORK: u8 = 2;
const MORE_FRAGMENTS: u8 = 4;
pub const PROTECTED: u8 = 0x40;
const ORDERED: u8 = 0x80;

pub const ELEMENT_NAME: u8 = 0;
pub const ELEMENT_RATES: u8 = 1;
pub const ELEMENT_CHANNEL: u8 = 3;
pub const ELEMENT_RSN: u8 = 48;
pub const ELEMENT_MORE_RATES: u8 = 50;
pub const ELEMENT_VENDOR: u8 = 221;

pub const LINK_HEADER: [u8; 6] = [0xaa, 0xaa, 0x03, 0, 0, 0];
pub const ETHERTYPE_EAPOL: [u8; 2] = [0x88, 0x8e];

pub struct Frame<'a> {
    pub kind: u8,
    pub subtype: u8,
    pub flags: u8,
    pub to: Address,
    pub from: Address,
    pub third: Address,
    pub header: &'a [u8],
    pub body: &'a [u8],
}

pub const fn is_group(address: &Address) -> bool {
    address[0] & GROUP_BIT != 0
}

fn address(bytes: &[u8], at: usize) -> Option<Address> {
    bytes.get(at..)?.first_chunk().copied()
}

impl<'a> Frame<'a> {
    pub fn parse(bytes: &'a [u8]) -> Option<Self> {
        let (&[control, flags], _) = bytes.split_first_chunk()?;
        let (kind, subtype) = (control >> KIND_SHIFT & 3, control >> SUBTYPE_SHIFT);
        let sequence = u16::from_le_bytes(*bytes.get(HEADER_BYTES - 2..)?.first_chunk()?);
        let is_whole = flags & MORE_FRAGMENTS == 0 && sequence & FRAGMENT_MASK == 0;
        let is_plain = control & VERSION_MASK == 0 && flags & ORDERED == 0 && is_whole;
        if !is_plain || flags & (TO_NETWORK | FROM_NETWORK) == TO_NETWORK | FROM_NETWORK {
            return None;
        }
        let has_service = kind == DATA && subtype & SUBTYPE_QOS != 0;
        let length = HEADER_BYTES + if has_service { QOS_BYTES } else { 0 };
        let (header, body) = bytes.split_at_checked(length)?;
        if has_service && header[HEADER_BYTES] & AGGREGATED != 0 {
            return None;
        }
        Some(Self {
            kind,
            subtype,
            flags,
            to: address(bytes, 4)?,
            from: address(bytes, 10)?,
            third: address(bytes, 16)?,
            header,
            body,
        })
    }

    pub const fn is_protected(&self) -> bool {
        self.flags & PROTECTED != 0
    }

    pub const fn carries_data(&self) -> bool {
        self.kind == DATA && self.subtype & SUBTYPE_EMPTY == 0
    }
}

pub struct Route {
    pub to: Address,
    pub from: Address,
    pub third: Address,
}

pub fn begin(kind: u8, subtype: u8, flags: u8, route: &Route, sequence: u16) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(&[kind << KIND_SHIFT | subtype << SUBTYPE_SHIFT, flags, 0, 0]);
    for address in [route.to, route.from, route.third] {
        out.extend_from_slice(&address);
    }
    out.extend_from_slice(&(sequence << 4).to_le_bytes());
    out
}

pub fn element(out: &mut Vec<u8>, id: u8, body: &[u8]) {
    let length = body.len().min(u8::MAX.into());
    out.extend_from_slice(&[id, length as u8]);
    out.extend_from_slice(&body[..length]);
}

pub fn elements(bytes: &[u8]) -> impl Iterator<Item = (u8, &[u8])> {
    let mut rest = bytes;
    core::iter::from_fn(move || {
        let (&[id, length], after) = rest.split_first_chunk()?;
        let (body, after) = after.split_at_checked(length.into())?;
        rest = after;
        Some((id, body))
    })
}

pub fn find_element(bytes: &[u8], wanted: u8) -> Option<&[u8]> {
    elements(bytes).find_map(|(id, body)| (id == wanted).then_some(body))
}
