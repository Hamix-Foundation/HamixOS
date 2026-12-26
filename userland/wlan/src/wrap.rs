use alloc::vec::Vec;

use crate::aes::{Aes, BLOCK, Block};
use crate::same_bytes;

const HALF: usize = BLOCK / 2;
const PASSES: usize = 6;
const CHECK: [u8; HALF] = [0xa6; HALF];

fn halves(first: [u8; HALF], second: &[u8]) -> Block {
    core::array::from_fn(|i| if i < HALF { first[i] } else { second[i - HALF] })
}

fn stepped(mut check: [u8; HALF], step: usize) -> [u8; HALF] {
    check
        .iter_mut()
        .zip((step as u64).to_be_bytes())
        .for_each(|(a, b)| *a ^= b);
    check
}

fn split(block: &Block) -> ([u8; HALF], [u8; HALF]) {
    (
        core::array::from_fn(|i| block[i]),
        core::array::from_fn(|i| block[i + HALF]),
    )
}

pub fn wrap(aes: &Aes, plain: &[u8]) -> Option<Vec<u8>> {
    let count = plain.len() / HALF;
    if count < 2 || !plain.len().is_multiple_of(HALF) {
        return None;
    }
    let mut out = Vec::with_capacity(HALF + plain.len());
    out.extend_from_slice(&CHECK);
    out.extend_from_slice(plain);
    let mut check = CHECK;
    for step in 0..PASSES * count {
        let at = HALF + step % count * HALF;
        let (first, second) = split(&aes.encrypt(&halves(check, &out[at..at + HALF])));
        check = stepped(first, step + 1);
        out[at..at + HALF].copy_from_slice(&second);
    }
    out[..HALF].copy_from_slice(&check);
    Some(out)
}

pub fn unwrap(aes: &Aes, wrapped: &[u8]) -> Option<Vec<u8>> {
    let (&first, rest) = wrapped.split_first_chunk::<HALF>()?;
    let count = rest.len() / HALF;
    if count < 2 || !rest.len().is_multiple_of(HALF) {
        return None;
    }
    let mut plain = rest.to_vec();
    let mut check = first;
    for step in (0..PASSES * count).rev() {
        let at = step % count * HALF;
        let block = halves(stepped(check, step + 1), &plain[at..at + HALF]);
        let (first, second) = split(&aes.decrypt(&block));
        check = first;
        plain[at..at + HALF].copy_from_slice(&second);
    }
    same_bytes(&check, &CHECK).then_some(plain)
}
