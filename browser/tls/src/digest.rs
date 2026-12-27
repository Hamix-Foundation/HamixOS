use hxsign::{Sha256, Sha384, sha256, sha384, sha512};

pub const MAX_DIGEST: usize = 64;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hash {
    Sha256,
    Sha384,
    Sha512,
}

#[derive(Clone, Copy)]
pub struct Digest {
    bytes: [u8; MAX_DIGEST],
    len: usize,
}

impl Digest {
    pub fn new(from: &[u8]) -> Self {
        let mut bytes = [0; MAX_DIGEST];
        let len = from.len().min(MAX_DIGEST);
        bytes[..len].copy_from_slice(&from[..len]);
        Self { bytes, len }
    }

    pub fn as_slice(&self) -> &[u8] {
        &self.bytes[..self.len]
    }
}

const HMAC_BLOCKS: [usize; 2] = [64, 128];

impl Hash {
    pub const fn size(self) -> usize {
        match self {
            Self::Sha256 => 32,
            Self::Sha384 => 48,
            Self::Sha512 => 64,
        }
    }

    pub fn of(self, data: &[u8]) -> Digest {
        match self {
            Self::Sha256 => Digest::new(&sha256(data)),
            Self::Sha384 => Digest::new(&sha384(data)),
            Self::Sha512 => Digest::new(&sha512(data)),
        }
    }

    fn joined(self, parts: &[&[u8]]) -> Digest {
        match self {
            Self::Sha256 => {
                let mut hasher = Sha256::new();
                parts.iter().for_each(|p| hasher.update(p));
                Digest::new(&hasher.finish())
            }
            Self::Sha384 => {
                let mut hasher = Sha384::new();
                parts.iter().for_each(|p| hasher.update(p));
                Digest::new(&hasher.finish())
            }
            Self::Sha512 => {
                let mut hasher = hxsign::Sha512::new();
                parts.iter().for_each(|p| hasher.update(p));
                Digest::new(&hasher.finish())
            }
        }
    }

    pub fn hmac(self, key: &[u8], parts: &[&[u8]]) -> Digest {
        let block = match self {
            Self::Sha256 => HMAC_BLOCKS[0],
            _ => HMAC_BLOCKS[1],
        };
        let key = match key.len() > block {
            true => self.of(key),
            false => {
                let mut padded = [0u8; HMAC_BLOCKS[1]];
                padded[..key.len()].copy_from_slice(key);
                return self.hmac_padded(&padded[..block], parts);
            }
        };
        let mut padded = [0u8; HMAC_BLOCKS[1]];
        padded[..key.len].copy_from_slice(key.as_slice());
        self.hmac_padded(&padded[..block], parts)
    }

    fn hmac_padded(self, key: &[u8], parts: &[&[u8]]) -> Digest {
        let mut inner_pad = [0x36u8; HMAC_BLOCKS[1]];
        let mut outer_pad = [0x5cu8; HMAC_BLOCKS[1]];
        for (i, k) in key.iter().enumerate() {
            inner_pad[i] ^= k;
            outer_pad[i] ^= k;
        }
        let mut all: [&[u8]; 5] = [&[]; 5];
        all[0] = &inner_pad[..key.len()];
        for (slot, part) in all[1..].iter_mut().zip(parts) {
            *slot = part;
        }
        let inner = self.joined(&all);
        self.joined(&[&outer_pad[..key.len()], inner.as_slice()])
    }

    pub fn expand_label(self, secret: &[u8], label: &[u8], context: &[u8], out: &mut [u8]) {
        const PREFIX: &[u8] = b"tls13 ";
        let mut info = [0u8; 2 + 1 + 32 + 1 + MAX_DIGEST];
        let mut used = 0;
        let mut push = |bytes: &[u8]| {
            info[used..used + bytes.len()].copy_from_slice(bytes);
            used += bytes.len();
        };
        push(&(out.len() as u16).to_be_bytes());
        push(&[(PREFIX.len() + label.len()) as u8]);
        push(PREFIX);
        push(label);
        push(&[context.len() as u8]);
        push(context);
        let mut previous = Digest::new(&[]);
        for (i, chunk) in out.chunks_mut(self.size()).enumerate() {
            previous = self.hmac(secret, &[previous.as_slice(), &info[..used], &[i as u8 + 1]]);
            chunk.copy_from_slice(&previous.as_slice()[..chunk.len()]);
        }
    }

    pub fn stretch(self, secret: &[u8], label: &[u8], seeds: &[&[u8]], out: &mut [u8]) {
        let seed = [&[label], seeds].concat().concat();
        let mut state = self.hmac(secret, &[&seed]);
        for chunk in out.chunks_mut(self.size()) {
            let part = self.hmac(secret, &[state.as_slice(), &seed]);
            chunk.copy_from_slice(&part.as_slice()[..chunk.len()]);
            state = self.hmac(secret, &[state.as_slice()]);
        }
    }

    pub fn derive(self, secret: &[u8], label: &[u8], context: &[u8]) -> Digest {
        let mut out = [0u8; MAX_DIGEST];
        self.expand_label(secret, label, context, &mut out[..self.size()]);
        Digest::new(&out[..self.size()])
    }
}
