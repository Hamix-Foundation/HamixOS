use std::cmp::Ordering;

use hxmem::{Chunk, Native, Word};

const PAGE: usize = 4096;
const LENGTHS: [usize; 14] = [
    255, 256, 257, 400, 511, 512, 513, 1000, 2047, 2048, 2049, 3000, 4097, 9000,
];

fn noise(count: usize, seed: usize) -> Vec<u8> {
    let mut state = seed as u64 | 1;
    (0..count)
        .map(|_| {
            state = state
                .wrapping_mul(0x5851_f42d_4c95_7f2d)
                .wrapping_add(0x1405_7b7e_f767_814f);
            (state >> 33) as u8
        })
        .collect()
}

fn lengths() -> impl Iterator<Item = usize> {
    (0..200).chain(LENGTHS)
}

fn copies_match_a_model() {
    for count in lengths() {
        for (to, from) in [
            (0, 0),
            (1, 0),
            (0, 1),
            (3, 17),
            (40, 8),
            (8, 40),
            (100, 0),
            (0, 100),
            (15, 16),
            (16, 15),
        ] {
            let mut actual = noise(count + 300, count);
            let mut expected = actual.clone();
            expected.copy_within(from..from + count, to);
            let base = actual.as_mut_ptr();
            unsafe { hxmem::copy::<Native>(base.add(to), base.add(from), count) };
            assert!(actual == expected, "{count} bytes from {from} to {to}");
            let source = noise(count + 64, count + 1);
            expected[to..to + count].copy_from_slice(&source[from % 64..][..count]);
            unsafe { hxmem::copy::<Native>(base.add(to), source.as_ptr().add(from % 64), count) };
            assert!(actual == expected, "{count} separate bytes from {from} to {to}");
        }
    }
}

fn fills_match_a_model() {
    for count in lengths() {
        for at in 0..17 {
            let mut actual = noise(count + 40, count);
            let mut expected = actual.clone();
            expected[at..at + count].fill(0xa5);
            unsafe { hxmem::fill::<Native>(actual.as_mut_ptr().add(at), 0xa5, count) };
            assert!(actual == expected, "{count} bytes at {at}");
        }
    }
}

#[test]
fn copies_and_fills_match_with_and_without_string_moves() {
    copies_match_a_model();
    fills_match_a_model();
    hxmem::select();
    copies_match_a_model();
    fills_match_a_model();
}

#[test]
fn comparisons_match_slices() {
    for count in 0..150 {
        let a = noise(count + 5, count);
        for changed in (0..count).step_by(3).map(Some).chain([None]) {
            let mut b = [&[0; 3][..], &a[..count]].concat();
            if let Some(at) = changed {
                b[3 + at] ^= 0x80;
            }
            let (x, y) = (&a[..count], &b[3..]);
            let order = unsafe { hxmem::compare::<Native>(x.as_ptr(), y.as_ptr(), count) };
            assert_eq!(order, x.cmp(y));
            assert_eq!(unsafe { hxmem::equal::<Native>(x.as_ptr(), y.as_ptr(), count) }, x == y);
        }
    }
}

fn scans<C: Chunk>() {
    for start in 0..20 {
        for length in (0..70).chain([127, 128, 129, 191, 260, 515]) {
            let mut text: Vec<u8> = noise(length, length * 31 + start).iter().map(|b| b | 1).collect();
            text.push(0);
            let mut buffer = vec![0xee; start + 64];
            buffer.truncate(start + 32);
            buffer.extend_from_slice(&text);
            buffer.extend_from_slice(&[0xee; 32]);
            let at = unsafe { buffer.as_ptr().add(start + 32) };
            assert_eq!(unsafe { hxmem::text_length::<C>(at) }, length);
            for wanted in text.iter().copied().chain([0, 0x80, 0xee]) {
                let first = text.iter().position(|&b| b == wanted);
                let found = unsafe { hxmem::find_byte_or_end::<C>(at, wanted) } as usize - at as usize;
                assert_eq!(found, first.unwrap_or(length));
                for limit in [0, 1, length / 2, length, length + 1] {
                    let part = &text[..limit.min(text.len())];
                    let first = part.iter().position(|&b| b == wanted);
                    let last = part.iter().rposition(|&b| b == wanted);
                    assert_eq!(unsafe { hxmem::find_byte::<C>(at, wanted, part.len()) }, first);
                    assert_eq!(unsafe { hxmem::find_last_byte::<C>(at, wanted, part.len()) }, last);
                }
            }
        }
    }
}

fn text_order<C: Chunk>() {
    for shift in 0..9 {
        for length in (0..60).chain([128, 193, 320]) {
            let text: Vec<u8> = noise(length, length).iter().map(|b| b | 1).collect();
            let left = [&vec![1; PAGE + 7][..], &text, &[0, 9, 9]].concat();
            for changed in (0..=length).step_by(5) {
                let mut other = [text.as_slice(), &[0, 7, 7]].concat();
                other[changed] = other[changed].wrapping_add(2);
                let right = [&vec![1; PAGE + 7 + shift][..], &other, &[0]].concat();
                let (a, b) = (&left[PAGE + 7..], &right[PAGE + 7 + shift..]);
                for limit in [0, changed, changed + 1, length + 1, usize::MAX] {
                    let model = a.iter().zip(b).take(limit).find(|(x, y)| x != y || **x == 0);
                    let expected = model.map_or(Ordering::Equal, |(x, y)| x.cmp(y));
                    let actual = unsafe { hxmem::compare_text::<C>(a.as_ptr(), b.as_ptr(), limit) };
                    assert_eq!(actual, expected, "length {length} changed {changed} limit {limit}");
                }
            }
        }
    }
}

#[test]
fn scans_match_iterators_in_words_and_vectors() {
    scans::<Word>();
    scans::<Native>();
}

#[test]
fn text_order_matches_a_model_in_words_and_vectors() {
    text_order::<Word>();
    text_order::<Native>();
}
