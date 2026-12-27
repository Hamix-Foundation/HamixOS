use crate::{BrotliError, decompress};

const PACKED: &[u8] = include_bytes!("data/sample.br");
const PLAIN: &[u8] = include_bytes!("data/sample.txt");

#[test]
fn text_with_dictionary_words_is_restored() {
    assert_eq!(decompress(PACKED, 1 << 20).as_deref(), Ok(PLAIN));
}

#[test]
fn limits_and_cuts_are_errors() {
    assert_eq!(decompress(PACKED, 16), Err(BrotliError::TooLarge));
    for end in 0..PACKED.len() {
        assert!(decompress(&PACKED[..end], 1 << 20).is_err());
    }
}

#[test]
fn damage_never_panics() {
    for at in 0..PACKED.len() {
        for bit in 0..8 {
            let mut bytes = PACKED.to_vec();
            bytes[at] ^= 1 << bit;
            let _ = decompress(&bytes, 1 << 16);
        }
    }
}
