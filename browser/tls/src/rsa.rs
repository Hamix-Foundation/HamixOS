use alloc::vec;
use alloc::vec::Vec;

use crate::digest::Hash;
use crate::montgomery::{Modulus, Number};

const MIN_BYTES: usize = 256;
const SHA256_PREFIX: &[u8] = &[
    0x30, 0x31, 0x30, 0x0d, 0x06, 0x09, 0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x02, 0x01, 0x05, 0x00, 0x04, 0x20,
];
const SHA384_PREFIX: &[u8] = &[
    0x30, 0x41, 0x30, 0x0d, 0x06, 0x09, 0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x02, 0x02, 0x05, 0x00, 0x04, 0x30,
];
const SHA512_PREFIX: &[u8] = &[
    0x30, 0x51, 0x30, 0x0d, 0x06, 0x09, 0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x02, 0x03, 0x05, 0x00, 0x04, 0x40,
];

fn public_power<const N: usize>(modulus: &[u8], exponent: &[u8], signature: &[u8]) -> Option<Vec<u8>> {
    let modulus_value = Number::<N>::from_bytes(modulus)?;
    let signature = Number::<N>::from_bytes(signature)?;
    if !signature.is_below(&modulus_value) || exponent.len() > 8 {
        return None;
    }
    let exponent = exponent.iter().fold(0u64, |all, b| all << 8 | u64::from(*b));
    if exponent < 3 || exponent & 1 == 0 {
        return None;
    }
    let m = Modulus::new(modulus_value)?;
    let base = m.enter(&signature);
    let mut result = base;
    for i in (0..63 - exponent.leading_zeros()).rev() {
        result = m.mul(&result, &result);
        if exponent >> i & 1 == 1 {
            result = m.mul(&result, &base);
        }
    }
    let mut out = vec![0u8; modulus.len()];
    m.leave(&result).write_bytes(&mut out);
    Some(out)
}

fn recover(modulus: &[u8], exponent: &[u8], signature: &[u8]) -> Option<Vec<u8>> {
    if signature.len() != modulus.len() {
        return None;
    }
    match modulus.len() {
        MIN_BYTES => public_power::<32>(modulus, exponent, signature),
        257..=384 => public_power::<48>(modulus, exponent, signature),
        385..=512 => public_power::<64>(modulus, exponent, signature),
        _ => None,
    }
}

pub fn verify_pkcs1(modulus: &[u8], exponent: &[u8], hash: Hash, message: &[u8], signature: &[u8]) -> bool {
    let Some(block) = recover(modulus, exponent, signature) else {
        return false;
    };
    let prefix = match hash {
        Hash::Sha256 => SHA256_PREFIX,
        Hash::Sha384 => SHA384_PREFIX,
        Hash::Sha512 => SHA512_PREFIX,
    };
    let digest = hash.of(message);
    let tail = prefix.len() + digest.as_slice().len();
    let mut expected = vec![0xffu8; block.len()];
    let start = block.len() - tail;
    expected[0] = 0;
    expected[1] = 1;
    expected[start - 1] = 0;
    expected[start..start + prefix.len()].copy_from_slice(prefix);
    expected[start + prefix.len()..].copy_from_slice(digest.as_slice());
    hxsign::equal_in_constant_time(&block, &expected)
}

fn mask(hash: Hash, seed: &[u8], out: &mut [u8]) {
    let mut input = seed.to_vec();
    input.extend_from_slice(&[0; 4]);
    for (i, chunk) in out.chunks_mut(hash.size()).enumerate() {
        input[seed.len()..].copy_from_slice(&(i as u32).to_be_bytes());
        let digest = hash.of(&input);
        chunk.iter_mut().zip(digest.as_slice()).for_each(|(o, d)| *o ^= d);
    }
}

pub fn verify_pss(modulus: &[u8], exponent: &[u8], hash: Hash, message: &[u8], signature: &[u8]) -> bool {
    let Some(block) = recover(modulus, exponent, signature) else {
        return false;
    };
    if modulus.first().is_none_or(|top| *top < 0x80) || block.last() != Some(&0xbc) || block[0] & 0x80 != 0 {
        return false;
    }
    let size = hash.size();
    let split = block.len() - size - 1;
    if split < size + 2 {
        return false;
    }
    let mut data = block[..split].to_vec();
    let expected = &block[split..split + size];
    mask(hash, expected, &mut data);
    data[0] &= 0x7f;
    let one = split - size - 1;
    if data[..one].iter().any(|b| *b != 0) || data[one] != 1 {
        return false;
    }
    let mut input = vec![0u8; 8];
    input.extend_from_slice(hash.of(message).as_slice());
    input.extend_from_slice(&data[one + 1..]);
    hxsign::equal_in_constant_time(hash.of(&input).as_slice(), expected)
}
