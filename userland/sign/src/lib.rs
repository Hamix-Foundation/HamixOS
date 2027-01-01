#![no_std]

mod ed25519;
mod sha2;
mod slhdsa;

pub use ed25519::{PUBLIC_KEY_BYTES, SECRET_KEY_BYTES, SIGNATURE_BYTES, public_key, sign, verify, x25519, x25519_base};
pub use sha2::{Sha256, Sha384, Sha512, sha256, sha384, sha512};
pub use slhdsa::{SLH_PUBLIC_KEY_BYTES, SLH_SECRET_SEED_BYTES, SLH_SIGNATURE_BYTES, SlhKey, slh_verify};

pub fn to_hex(bytes: &[u8], out: &mut [u8]) -> Option<usize> {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let needed = bytes.len() * 2;
    let out = out.get_mut(..needed)?;
    for (pair, byte) in out.as_chunks_mut::<2>().0.iter_mut().zip(bytes) {
        *pair = [DIGITS[usize::from(byte >> 4)], DIGITS[usize::from(byte & 0xf)]];
    }
    Some(needed)
}

pub fn from_hex<const N: usize>(text: &[u8]) -> Option<[u8; N]> {
    let digit = |c: u8| match c {
        b'0'..=b'9' => Some(c - b'0'),
        b'a'..=b'f' => Some(c - b'a' + 10),
        b'A'..=b'F' => Some(c - b'A' + 10),
        _ => None,
    };
    if text.len() != N * 2 {
        return None;
    }
    let mut out = [0u8; N];
    for (byte, [high, low]) in out.iter_mut().zip(text.as_chunks::<2>().0) {
        *byte = (digit(*high)? << 4) | digit(*low)?;
    }
    Some(out)
}

pub fn equal_in_constant_time(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

#[cfg(test)]
mod tests;
