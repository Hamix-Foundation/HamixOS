use alloc::string::String;
use alloc::vec::Vec;

use crate::Cost;

pub const RECOVERY_SEED_BYTES: usize = 20;
pub const RECOVERY_COST: Cost = Cost {
    kibibytes: 64,
    passes: 1,
    lanes: 1,
};

const ALPHABET: &[u8; 32] = b"abcdefghjkmnpqrstuvwxyz023456789";
const BITS_PER_CHARACTER: usize = 5;
const CHARACTERS: usize = RECOVERY_SEED_BYTES * 8 / BITS_PER_CHARACTER;
const GROUP: usize = 4;

pub type RecoverySeed = [u8; RECOVERY_SEED_BYTES];

pub fn recovery_text(seed: &RecoverySeed) -> String {
    let bit = |at: usize| seed[at / 8] >> (7 - at % 8) & 1;
    let mut text = String::new();
    for character in 0..CHARACTERS {
        if character != 0 && character.is_multiple_of(GROUP) {
            text.push('-');
        }
        let first = character * BITS_PER_CHARACTER;
        let index = (first..first + BITS_PER_CHARACTER).fold(0, |index, at| index << 1 | usize::from(bit(at)));
        text.push(char::from(ALPHABET[index]));
    }
    text
}

pub fn recovery_secret(typed: &[u8]) -> Option<Vec<u8>> {
    let mut secret = Vec::with_capacity(CHARACTERS);
    for byte in typed
        .iter()
        .map(u8::to_ascii_lowercase)
        .filter(|b| !matches!(b, b'-' | b' '))
    {
        if secret.len() == CHARACTERS || !ALPHABET.contains(&byte) {
            return None;
        }
        secret.push(byte);
    }
    (secret.len() == CHARACTERS).then_some(secret)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_written_key_is_read_back() {
        let seed = core::array::from_fn(|i| (i * 37 + 11) as u8);
        let text = recovery_text(&seed);
        assert_eq!(text.len(), CHARACTERS + CHARACTERS / GROUP - 1);
        let secret = recovery_secret(text.as_bytes()).unwrap();
        assert_eq!(secret.len(), CHARACTERS);
        assert_eq!(recovery_secret(text.to_uppercase().as_bytes()), Some(secret.clone()));
        assert_eq!(recovery_secret(text.replace('-', " ").as_bytes()), Some(secret));
    }

    #[test]
    fn different_seeds_give_different_keys() {
        let mut seed = [0; RECOVERY_SEED_BYTES];
        let first = recovery_text(&seed);
        for at in 0..RECOVERY_SEED_BYTES * 8 {
            seed[at / 8] ^= 1 << (at % 8);
            assert_ne!(recovery_text(&seed), first, "bit {at}");
            seed[at / 8] ^= 1 << (at % 8);
        }
    }

    #[test]
    fn a_password_is_not_taken_for_a_recovery_key() {
        for typed in [b"".as_slice(), b"correct horse", &[b'a'; 31], &[b'a'; 33], &[b'1'; 32]] {
            assert_eq!(recovery_secret(typed), None);
        }
    }
}
