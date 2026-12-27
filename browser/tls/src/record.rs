use alloc::vec::Vec;

use crate::TlsError;
use crate::aes::AesGcm;
use crate::chacha::ChaChaPoly;
use crate::digest::{Digest, Hash};

pub const CHANGE_CIPHER_SPEC: u8 = 20;
pub const ALERT: u8 = 21;
pub const HANDSHAKE: u8 = 22;
pub const APPLICATION: u8 = 23;
pub const HEADER: usize = 5;
const TAG: usize = 16;
const SALT: usize = 4;
const EXPLICIT: usize = 8;
pub const MAX_PLAIN: usize = 1 << 14;
pub const MAX_SEALED: usize = MAX_PLAIN + 256;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Suite {
    Aes128,
    Aes256,
    ChaCha20,
}

impl Suite {
    pub const ALL: [Self; 3] = [Self::ChaCha20, Self::Aes128, Self::Aes256];

    pub const fn code(self) -> u16 {
        match self {
            Self::Aes128 => 0x1301,
            Self::Aes256 => 0x1302,
            Self::ChaCha20 => 0x1303,
        }
    }

    pub const fn hash(self) -> Hash {
        match self {
            Self::Aes256 => Hash::Sha384,
            _ => Hash::Sha256,
        }
    }

    pub const fn classic_iv_len(self) -> usize {
        match self {
            Self::ChaCha20 => 12,
            _ => SALT,
        }
    }

    pub const fn key_len(self) -> usize {
        match self {
            Self::Aes128 => 16,
            _ => 32,
        }
    }
}

enum Cipher {
    Aes(AesGcm),
    ChaCha(ChaChaPoly),
}

impl Cipher {
    fn new(suite: Suite, key: &[u8]) -> Self {
        match (suite, <&[u8; 32]>::try_from(key)) {
            (Suite::ChaCha20, Ok(key)) => Self::ChaCha(ChaChaPoly::new(key)),
            _ => Self::Aes(AesGcm::new(key)),
        }
    }

    fn apply(&self, nonce: &[u8; 12], data: &mut [u8]) {
        match self {
            Self::Aes(c) => c.apply(nonce, data),
            Self::ChaCha(c) => c.apply(nonce, data),
        }
    }

    fn tag(&self, nonce: &[u8; 12], extra: &[u8], sealed: &[u8]) -> [u8; TAG] {
        match self {
            Self::Aes(c) => c.tag(nonce, extra, sealed),
            Self::ChaCha(c) => c.tag(nonce, extra, sealed),
        }
    }
}

enum Layout {
    Modern { suite: Suite, secret: Digest },
    Classic { explicit: usize },
}

pub struct Protection {
    layout: Layout,
    cipher: Cipher,
    iv: [u8; 12],
    sequence: u64,
}

impl Protection {
    pub fn new(suite: Suite, secret: Digest) -> Self {
        let hash = suite.hash();
        let mut key = [0u8; 32];
        let mut iv = [0u8; 12];
        hash.expand_label(secret.as_slice(), b"key", &[], &mut key[..suite.key_len()]);
        hash.expand_label(secret.as_slice(), b"iv", &[], &mut iv);
        Self {
            layout: Layout::Modern { suite, secret },
            cipher: Cipher::new(suite, &key[..suite.key_len()]),
            iv,
            sequence: 0,
        }
    }

    pub fn classic(suite: Suite, key: &[u8], start: &[u8]) -> Self {
        let mut iv = [0u8; 12];
        iv[..start.len()].copy_from_slice(start);
        Self {
            layout: Layout::Classic {
                explicit: if suite == Suite::ChaCha20 { 0 } else { EXPLICIT },
            },
            cipher: Cipher::new(suite, key),
            iv,
            sequence: 0,
        }
    }

    pub const fn is_classic(&self) -> bool {
        matches!(self.layout, Layout::Classic { .. })
    }

    pub fn update(&mut self) {
        if let Layout::Modern { suite, secret } = &self.layout {
            let next = suite.hash().derive(secret.as_slice(), b"traffic upd", &[]);
            *self = Self::new(*suite, next);
        }
    }

    fn nonce(&mut self) -> Result<[u8; 12], TlsError> {
        let mut nonce = self.iv;
        for (n, s) in nonce[4..].iter_mut().zip(self.sequence.to_be_bytes()) {
            *n ^= s;
        }
        self.sequence = self.sequence.checked_add(1).ok_or(TlsError::BadRecord)?;
        Ok(nonce)
    }

    fn classic_context(sequence: u64, kind: u8, length: usize) -> [u8; 13] {
        let mut context = [0u8; 13];
        context[..8].copy_from_slice(&sequence.to_be_bytes());
        context[8..11].copy_from_slice(&[kind, 3, 3]);
        context[11..].copy_from_slice(&(length as u16).to_be_bytes());
        context
    }

    fn seal_classic(&mut self, kind: u8, plain: &[u8], explicit: usize, out: &mut Vec<u8>) -> Result<(), TlsError> {
        let sequence = self.sequence;
        let nonce = self.nonce()?;
        let length = (explicit + plain.len() + TAG) as u16;
        out.extend_from_slice(&[kind, 3, 3]);
        out.extend_from_slice(&length.to_be_bytes());
        out.extend_from_slice(&nonce[12 - explicit..]);
        let start = out.len();
        out.extend_from_slice(plain);
        self.cipher.apply(&nonce, &mut out[start..]);
        let context = Self::classic_context(sequence, kind, plain.len());
        let tag = self.cipher.tag(&nonce, &context, &out[start..]);
        out.extend_from_slice(&tag);
        Ok(())
    }

    fn open_classic(&mut self, kind: u8, body: &mut Vec<u8>, explicit: usize) -> Result<u8, TlsError> {
        let sequence = self.sequence;
        let mut nonce = self.nonce()?;
        let end = body.len().checked_sub(TAG).filter(|end| *end >= explicit);
        let end = end.ok_or(TlsError::BadRecord)?;
        nonce[12 - explicit..].copy_from_slice(&body[..explicit]);
        let context = Self::classic_context(sequence, kind, end - explicit);
        let expected = self.cipher.tag(&nonce, &context, &body[explicit..end]);
        if !hxsign::equal_in_constant_time(&expected, &body[end..]) {
            return Err(TlsError::BadRecord);
        }
        body.truncate(end);
        body.drain(..explicit);
        if body.len() > MAX_PLAIN {
            return Err(TlsError::TooLarge);
        }
        self.cipher.apply(&nonce, body);
        Ok(kind)
    }

    pub fn seal(&mut self, kind: u8, plain: &[u8], out: &mut Vec<u8>) -> Result<(), TlsError> {
        if let Layout::Classic { explicit } = self.layout {
            return self.seal_classic(kind, plain, explicit, out);
        }
        let nonce = self.nonce()?;
        let length = (plain.len() + 1 + TAG) as u16;
        let start = out.len();
        out.extend_from_slice(&[APPLICATION, 3, 3]);
        out.extend_from_slice(&length.to_be_bytes());
        out.extend_from_slice(plain);
        out.push(kind);
        let (header, body) = out[start..].split_at_mut(HEADER);
        self.cipher.apply(&nonce, body);
        let tag = self.cipher.tag(&nonce, header, body);
        out.extend_from_slice(&tag);
        Ok(())
    }

    pub fn open(&mut self, header: &[u8], body: &mut Vec<u8>) -> Result<u8, TlsError> {
        if let Layout::Classic { explicit } = self.layout {
            return self.open_classic(header[0], body, explicit);
        }
        let nonce = self.nonce()?;
        let split = body.len().checked_sub(TAG).ok_or(TlsError::BadRecord)?;
        let (sealed, tag) = body.split_at(split);
        let expected = self.cipher.tag(&nonce, header, sealed);
        if !hxsign::equal_in_constant_time(&expected, tag) {
            return Err(TlsError::BadRecord);
        }
        body.truncate(split);
        self.cipher.apply(&nonce, body);
        while body.last() == Some(&0) {
            body.pop();
        }
        if body.len() > MAX_PLAIN + 1 {
            return Err(TlsError::TooLarge);
        }
        body.pop().ok_or(TlsError::Unexpected)
    }
}
