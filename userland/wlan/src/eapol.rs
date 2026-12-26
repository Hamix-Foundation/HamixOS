use alloc::vec::Vec;

use crate::same_bytes;
use crate::sha1::Hmac;

pub const NONCE_BYTES: usize = 32;
pub type Nonce = [u8; NONCE_BYTES];

pub const VERSION: u16 = 2;
pub const PAIRWISE: u16 = 1 << 3;
pub const INSTALL: u16 = 1 << 6;
pub const ACKNOWLEDGE: u16 = 1 << 7;
pub const SIGNED: u16 = 1 << 8;
pub const SECURE: u16 = 1 << 9;
pub const ENCRYPTED: u16 = 1 << 12;
const ERROR_OR_REQUEST: u16 = 1 << 10 | 1 << 11;
const VERSION_MASK: u16 = 7;

const PACKET_VERSION: u8 = 2;
const PACKET_KEY: u8 = 3;
const DESCRIPTOR: u8 = 2;
const PACKET_HEADER: usize = 4;
const SIGNATURE_AT: usize = 81;
const SIGNATURE_BYTES: usize = 16;
const FIXED_BYTES: usize = 99;

pub struct KeyFrame<'a> {
    pub flags: u16,
    pub replay: u64,
    pub nonce: Nonce,
    pub counter: u64,
    pub data: &'a [u8],
    whole: &'a [u8],
}

pub struct Draft<'a> {
    pub flags: u16,
    pub key_bytes: u16,
    pub replay: u64,
    pub nonce: Nonce,
    pub counter: u64,
    pub data: &'a [u8],
}

fn chunk<const N: usize>(bytes: &[u8], at: usize) -> Option<[u8; N]> {
    bytes.get(at..)?.first_chunk().copied()
}

fn sign(secret: &[u8], before: &[u8], after: &[u8]) -> [u8; SIGNATURE_BYTES] {
    let digest = Hmac::new(secret).of(&[before, &[0; SIGNATURE_BYTES], after]);
    core::array::from_fn(|i| digest[i])
}

impl<'a> KeyFrame<'a> {
    pub fn parse(bytes: &'a [u8]) -> Option<Self> {
        let length = usize::from(u16::from_be_bytes(chunk(bytes, 2)?));
        let whole = bytes.get(..PACKET_HEADER + length)?;
        let fixed = whole.get(..FIXED_BYTES)?;
        let flags = u16::from_be_bytes(chunk(fixed, 5)?);
        let is_known = fixed[1] == PACKET_KEY && fixed[4] == DESCRIPTOR;
        if !is_known || flags & VERSION_MASK != VERSION || flags & ERROR_OR_REQUEST != 0 {
            return None;
        }
        let data_bytes = usize::from(u16::from_be_bytes(chunk(fixed, 97)?));
        let [a, b, c, d, e, f, ..] = chunk::<8>(fixed, 65)?;
        Some(Self {
            flags,
            replay: u64::from_be_bytes(chunk(fixed, 9)?),
            nonce: chunk(fixed, 17)?,
            counter: u64::from_le_bytes([a, b, c, d, e, f, 0, 0]),
            data: whole.get(FIXED_BYTES..FIXED_BYTES + data_bytes)?,
            whole,
        })
    }

    pub const fn has(&self, flags: u16) -> bool {
        self.flags & flags == flags
    }

    pub fn is_signed_with(&self, secret: &[u8]) -> bool {
        let (before, rest) = self.whole.split_at(SIGNATURE_AT);
        let (signature, after) = rest.split_at(SIGNATURE_BYTES);
        self.has(SIGNED) && same_bytes(&sign(secret, before, after), signature)
    }
}

impl Draft<'_> {
    pub fn build(&self, secret: Option<&[u8]>) -> Vec<u8> {
        let length = (FIXED_BYTES - PACKET_HEADER + self.data.len()) as u16;
        let mut out = Vec::with_capacity(FIXED_BYTES + self.data.len());
        out.extend_from_slice(&[PACKET_VERSION, PACKET_KEY]);
        out.extend_from_slice(&length.to_be_bytes());
        out.push(DESCRIPTOR);
        out.extend_from_slice(&(self.flags | VERSION).to_be_bytes());
        out.extend_from_slice(&self.key_bytes.to_be_bytes());
        out.extend_from_slice(&self.replay.to_be_bytes());
        out.extend_from_slice(&self.nonce);
        out.extend_from_slice(&[0; 16]);
        out.extend_from_slice(&self.counter.to_le_bytes());
        out.extend_from_slice(&[0; 8]);
        out.extend_from_slice(&[0; SIGNATURE_BYTES]);
        out.extend_from_slice(&(self.data.len() as u16).to_be_bytes());
        out.extend_from_slice(self.data);
        if let Some(secret) = secret {
            let signature = sign(secret, &out[..SIGNATURE_AT], &out[SIGNATURE_AT + SIGNATURE_BYTES..]);
            out[SIGNATURE_AT..][..SIGNATURE_BYTES].copy_from_slice(&signature);
        }
        out
    }
}
