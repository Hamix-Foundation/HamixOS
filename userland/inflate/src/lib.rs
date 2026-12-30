#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

mod checksum;
mod huffman;

use alloc::vec::Vec;

pub use checksum::{adler32, crc32};
use huffman::{Bits, Tree};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InflateError {
    Truncated,
    BadHeader,
    BadBlock,
    BadCode,
    BadDistance,
    BadChecksum,
    TooLarge,
}

const LITERALS: usize = 288;
const DISTANCES: usize = 32;
const END_OF_BLOCK: u16 = 256;
const LENGTH_BASE: [u16; 29] = [
    3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 15, 17, 19, 23, 27, 31, 35, 43, 51, 59, 67, 83, 99, 115, 131, 163, 195, 227, 258,
];
const LENGTH_EXTRA: [u8; 29] = [
    0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 5, 0,
];
const DISTANCE_BASE: [u16; 30] = [
    1, 2, 3, 4, 5, 7, 9, 13, 17, 25, 33, 49, 65, 97, 129, 193, 257, 385, 513, 769, 1025, 1537, 2049, 3073, 4097, 6145,
    8193, 12289, 16385, 24577,
];
const DISTANCE_EXTRA: [u8; 30] = [
    0, 0, 0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7, 8, 8, 9, 9, 10, 10, 11, 11, 12, 12, 13, 13,
];
const CODE_ORDER: [usize; 19] = [16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15];

fn stored(bits: &mut Bits, out: &mut Vec<u8>, limit: usize) -> Result<(), InflateError> {
    bits.align();
    let length = bits.take(16)?;
    let check = bits.take(16)?;
    if length != !check & 0xffff {
        return Err(InflateError::BadBlock);
    }
    let bytes = bits.bytes(length as usize)?;
    if out.len() + bytes.len() > limit {
        return Err(InflateError::TooLarge);
    }
    out.extend_from_slice(bytes);
    Ok(())
}

fn fixed_trees() -> Result<(Tree, Tree), InflateError> {
    let mut lengths = [8u8; LITERALS];
    lengths[144..256].fill(9);
    lengths[256..280].fill(7);
    Ok((Tree::new(&lengths)?, Tree::new(&[5; DISTANCES])?))
}

fn dynamic_trees(bits: &mut Bits) -> Result<(Tree, Tree), InflateError> {
    let literals = bits.take(5)? as usize + 257;
    let distances = bits.take(5)? as usize + 1;
    let codes = bits.take(4)? as usize + 4;
    if literals > 286 || distances > 30 {
        return Err(InflateError::BadBlock);
    }
    let mut order = [0u8; 19];
    for &slot in &CODE_ORDER[..codes] {
        order[slot] = bits.take(3)? as u8;
    }
    let tree = Tree::new(&order)?;
    let mut lengths = [0u8; LITERALS + DISTANCES];
    let mut at = 0;
    while at < literals + distances {
        let (value, count) = match tree.decode(bits)? {
            symbol @ 0..=15 => (symbol as u8, 1),
            16 if at > 0 => (lengths[at - 1], bits.take(2)? as usize + 3),
            17 => (0, bits.take(3)? as usize + 3),
            18 => (0, bits.take(7)? as usize + 11),
            _ => return Err(InflateError::BadCode),
        };
        let end = at + count;
        if end > literals + distances {
            return Err(InflateError::BadBlock);
        }
        lengths[at..end].fill(value);
        at = end;
    }
    let distance = &lengths[literals..literals + distances];
    Ok((Tree::new(&lengths[..literals])?, Tree::new(distance)?))
}

fn compressed(
    bits: &mut Bits,
    (literals, distances): &(Tree, Tree),
    out: &mut Vec<u8>,
    limit: usize,
) -> Result<(), InflateError> {
    loop {
        let symbol = literals.decode(bits)?;
        if symbol < END_OF_BLOCK {
            if out.len() >= limit {
                return Err(InflateError::TooLarge);
            }
            out.push(symbol as u8);
            continue;
        }
        if symbol == END_OF_BLOCK {
            return Ok(());
        }
        let index = usize::from(symbol - END_OF_BLOCK - 1);
        let base = *LENGTH_BASE.get(index).ok_or(InflateError::BadCode)?;
        let length = usize::from(base) + bits.take(u32::from(LENGTH_EXTRA[index]))? as usize;
        let index = usize::from(distances.decode(bits)?);
        let base = *DISTANCE_BASE.get(index).ok_or(InflateError::BadCode)?;
        let distance = usize::from(base) + bits.take(u32::from(DISTANCE_EXTRA[index]))? as usize;
        let start = out.len().checked_sub(distance).ok_or(InflateError::BadDistance)?;
        if out.len() + length > limit {
            return Err(InflateError::TooLarge);
        }
        match distance >= length {
            true => out.extend_from_within(start..start + length),
            false => (start..start + length).for_each(|i| out.push(out[i])),
        }
    }
}

fn run(bits: &mut Bits, limit: usize) -> Result<Vec<u8>, InflateError> {
    let mut out = Vec::new();
    loop {
        let last = bits.take(1)? == 1;
        match bits.take(2)? {
            0 => stored(bits, &mut out, limit)?,
            1 => compressed(bits, &fixed_trees()?, &mut out, limit)?,
            2 => {
                let trees = dynamic_trees(bits)?;
                compressed(bits, &trees, &mut out, limit)?;
            }
            _ => return Err(InflateError::BadBlock),
        }
        if last {
            return Ok(out);
        }
    }
}

pub fn inflate(data: &[u8], limit: usize) -> Result<Vec<u8>, InflateError> {
    run(&mut Bits::new(data), limit)
}

pub fn zlib(data: &[u8], limit: usize) -> Result<Vec<u8>, InflateError> {
    let [method, flags, body @ ..] = data else {
        return Err(InflateError::Truncated);
    };
    let header = u16::from(*method) << 8 | u16::from(*flags);
    if method & 0x0f != 8 || !header.is_multiple_of(31) || flags & 0x20 != 0 {
        return Err(InflateError::BadHeader);
    }
    let mut bits = Bits::new(body);
    let out = run(&mut bits, limit)?;
    bits.align();
    match bits.bytes(4)? == adler32(&out).to_be_bytes() {
        true => Ok(out),
        false => Err(InflateError::BadChecksum),
    }
}

fn skip_text(data: &[u8]) -> Result<&[u8], InflateError> {
    let end = data.iter().position(|b| *b == 0).ok_or(InflateError::Truncated)?;
    Ok(&data[end + 1..])
}

fn gzip_body(data: &[u8]) -> Result<&[u8], InflateError> {
    let (header, mut rest) = data.split_at_checked(10).ok_or(InflateError::Truncated)?;
    if header[..3] != [0x1f, 0x8b, 8] {
        return Err(InflateError::BadHeader);
    }
    let flags = header[3];
    if flags & 4 != 0 {
        let (size, tail) = rest.split_at_checked(2).ok_or(InflateError::Truncated)?;
        let size = usize::from(u16::from_le_bytes([size[0], size[1]]));
        rest = tail.get(size..).ok_or(InflateError::Truncated)?;
    }
    for flag in [8, 16] {
        if flags & flag != 0 {
            rest = skip_text(rest)?;
        }
    }
    match flags & 2 != 0 {
        true => rest.get(2..).ok_or(InflateError::Truncated),
        false => Ok(rest),
    }
}

pub fn gzip(data: &[u8], limit: usize) -> Result<Vec<u8>, InflateError> {
    let mut bits = Bits::new(gzip_body(data)?);
    let out = run(&mut bits, limit)?;
    bits.align();
    match bits.bytes(4)? == crc32(&out).to_le_bytes() {
        true => Ok(out),
        false => Err(InflateError::BadChecksum),
    }
}

#[cfg(test)]
mod tests;
