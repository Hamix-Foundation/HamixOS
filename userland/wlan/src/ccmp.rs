use alloc::vec::Vec;

use crate::aes::{Aes, KEY_BYTES};
use crate::ccm::{self, NONCE_BYTES};
use crate::frame::HEADER_BYTES;

const PACKET_HEADER: usize = 8;
const EXTENDED: u8 = 0x20;
const KEY_SHIFT: u8 = 6;
const LAST_NUMBER: u64 = (1 << 48) - 1;
const LONGEST_ASSOCIATED: usize = HEADER_BYTES;
const SUBTYPE_KEPT: u8 = 0x8f;
const FLAGS_KEPT: u8 = 0xc7;
const PROTECTED: u8 = 0x40;
const PRIORITY_MASK: u8 = 0xf;

#[derive(Clone)]
pub struct Key {
    aes: Aes,
    bytes: [u8; KEY_BYTES],
    index: u8,
    sent: u64,
    received: u64,
}

fn nonce_and_associated(header: &[u8], number: u64) -> ([u8; NONCE_BYTES], Vec<u8>) {
    let priority = header.get(HEADER_BYTES).map(|control| control & PRIORITY_MASK);
    let mut nonce = [0; NONCE_BYTES];
    nonce[0] = priority.unwrap_or_default();
    nonce[1..7].copy_from_slice(&header[10..16]);
    nonce[7..].copy_from_slice(&number.to_be_bytes()[2..]);
    let mut associated = Vec::with_capacity(LONGEST_ASSOCIATED);
    associated.push(header[0] & SUBTYPE_KEPT);
    associated.push(header[1] & FLAGS_KEPT | PROTECTED);
    associated.extend_from_slice(&header[4..22]);
    associated.extend_from_slice(&[header[22] & PRIORITY_MASK, 0]);
    if let Some(priority) = priority {
        associated.extend_from_slice(&[priority, 0]);
    }
    (nonce, associated)
}

pub fn index_of(body: &[u8]) -> Option<u8> {
    body.get(3)
        .filter(|&&byte| byte & EXTENDED != 0)
        .map(|byte| byte >> KEY_SHIFT)
}

impl Key {
    pub fn new(bytes: [u8; KEY_BYTES], index: u8, received: u64) -> Self {
        Self {
            aes: Aes::new(&bytes),
            bytes,
            index,
            sent: 0,
            received,
        }
    }

    pub const fn index(&self) -> u8 {
        self.index
    }

    pub const fn sent(&self) -> u64 {
        self.sent
    }

    pub fn is(&self, bytes: &[u8; KEY_BYTES], index: u8) -> bool {
        self.index == index && crate::same_bytes(&self.bytes, bytes)
    }

    pub fn seal(&mut self, mut frame: Vec<u8>, payload: &[u8]) -> Option<Vec<u8>> {
        if self.sent == LAST_NUMBER {
            return None;
        }
        self.sent += 1;
        let (nonce, associated) = nonce_and_associated(&frame, self.sent);
        let [a, b, c, d, e, f, ..] = self.sent.to_le_bytes();
        frame.extend_from_slice(&[a, b, 0, EXTENDED | self.index << KEY_SHIFT, c, d, e, f]);
        let from = frame.len();
        frame.extend_from_slice(payload);
        ccm::seal(&self.aes, &nonce, &associated, &mut frame, from)?;
        Some(frame)
    }

    pub fn open(&mut self, header: &[u8], body: &[u8]) -> Option<Vec<u8>> {
        let (&[a, b, _, _, c, d, e, f], sealed) = body.split_first_chunk::<PACKET_HEADER>()?;
        let number = u64::from_le_bytes([a, b, c, d, e, f, 0, 0]);
        if index_of(body)? != self.index || number <= self.received {
            return None;
        }
        let (nonce, associated) = nonce_and_associated(header, number);
        let plain = ccm::open(&self.aes, &nonce, &associated, sealed)?;
        self.received = number;
        Some(plain)
    }
}
