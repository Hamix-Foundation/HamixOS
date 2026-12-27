use alloc::vec::Vec;

use crate::transforms::{Change, TRANSFORMS};

static WORDS: &[u8; 122_784] = include_bytes!("data/dictionary.bin");
const LONGEST: usize = 24;
const INDEX_BITS: [u8; LONGEST + 1] = [
    0, 0, 0, 0, 10, 10, 11, 11, 10, 10, 10, 10, 10, 9, 9, 8, 7, 7, 8, 7, 7, 6, 6, 5, 5,
];

fn offset(length: usize) -> usize {
    (4..length).map(|l| l << INDEX_BITS[l]).sum()
}

fn raise(word: &mut [u8]) -> usize {
    match word {
        [first, ..] if *first < 0xc0 => {
            if first.is_ascii_lowercase() {
                *first ^= 32;
            }
            1
        }
        [first, rest @ ..] if *first < 0xe0 => {
            if let Some(second) = rest.first_mut() {
                *second ^= 32;
            }
            2
        }
        [_, rest @ ..] => {
            if let Some(third) = rest.get_mut(1) {
                *third ^= 5;
            }
            3
        }
        [] => 1,
    }
}

pub fn append(length: usize, reference: usize, out: &mut Vec<u8>) -> Option<()> {
    let bits = INDEX_BITS.get(length).filter(|b| **b > 0)?;
    let index = reference & ((1 << bits) - 1);
    let (before, change, after) = TRANSFORMS.get(reference >> bits)?;
    let start = offset(length) + index * length;
    let word = WORDS.get(start..start + length)?;
    out.extend_from_slice(before);
    let from = out.len();
    match change {
        Change::DropLast(by) => out.extend_from_slice(&word[..length.saturating_sub(usize::from(*by))]),
        Change::DropFirst(by) => out.extend_from_slice(word.get(usize::from(*by)..).unwrap_or(&[])),
        _ => out.extend_from_slice(word),
    }
    match change {
        Change::UpperFirst => {
            raise(&mut out[from..]);
        }
        Change::UpperAll => {
            let mut at = from;
            while at < out.len() {
                at += raise(&mut out[at..]);
            }
        }
        _ => {}
    }
    out.extend_from_slice(after);
    Some(())
}
