use crate::base64;
use crate::blowfish::{Blowfish, Stream};

pub const SALT_BYTES: usize = 16;
pub const COST_MIN: u8 = 4;
pub const COST_MAX: u8 = 31;
pub const COST_DEFAULT: u8 = 10;
const KEY_MAX: usize = 72;
const DIGEST_BYTES: usize = 23;
const MAGIC: &[u8; 24] = b"OrpheanBeholderScryDoubt";
const ENCRYPTIONS: usize = 64;
const PREFIX: &[u8; 4] = b"$2b$";
const SALT_TEXT: usize = base64::encoded_len(SALT_BYTES);
const DIGEST_TEXT: usize = base64::encoded_len(DIGEST_BYTES);
const SALT_AT: usize = 7;
pub const HASH_LEN: usize = SALT_AT + SALT_TEXT + DIGEST_TEXT;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BcryptError {
    Format,
    Cost,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Bcrypt([u8; HASH_LEN]);

impl Bcrypt {
    pub fn as_bytes(&self) -> &[u8] {
        &self.0
    }

    pub fn as_str(&self) -> &str {
        core::str::from_utf8(&self.0).unwrap_or_default()
    }
}

struct Setting {
    cost: u8,
    salt: [u8; SALT_BYTES],
}

fn parse(text: &[u8]) -> Result<Setting, BcryptError> {
    let version_ok = matches!(text, [b'$', b'2', b'a' | b'b' | b'y', b'$', ..]);
    if !version_ok || text.len() < SALT_AT + SALT_TEXT || text[6] != b'$' {
        return Err(BcryptError::Format);
    }
    let digits = &text[4..6];
    if !digits.iter().all(u8::is_ascii_digit) {
        return Err(BcryptError::Format);
    }
    let cost = (digits[0] - b'0') * 10 + (digits[1] - b'0');
    if !(COST_MIN..=COST_MAX).contains(&cost) {
        return Err(BcryptError::Cost);
    }
    let mut salt = [0u8; SALT_BYTES];
    base64::decode(&text[SALT_AT..SALT_AT + SALT_TEXT], &mut salt).ok_or(BcryptError::Format)?;
    Ok(Setting { cost, salt })
}

fn digest(password: &[u8], setting: &Setting) -> [u8; DIGEST_BYTES] {
    let mut key = [0u8; KEY_MAX + 1];
    let used = password
        .iter()
        .position(|&b| b == 0)
        .unwrap_or(password.len())
        .min(KEY_MAX);
    key[..used].copy_from_slice(&password[..used]);
    let key = &key[..used + 1];
    let mut state = Blowfish::initial();
    state.expand_salted(&setting.salt, key);
    for _ in 0..1u64 << setting.cost {
        state.expand(key);
        state.expand(&setting.salt);
    }
    let mut stream = Stream::new(MAGIC);
    let mut words = [0u32; 6];
    words.iter_mut().for_each(|w| *w = stream.word());
    for _ in 0..ENCRYPTIONS {
        for [l, r] in words.as_chunks_mut::<2>().0 {
            (*l, *r) = state.encipher(*l, *r);
        }
    }
    let mut bytes = [0u8; 24];
    for (out, w) in bytes.as_chunks_mut::<4>().0.iter_mut().zip(words) {
        *out = w.to_be_bytes();
    }
    let mut out = [0u8; DIGEST_BYTES];
    out.copy_from_slice(&bytes[..DIGEST_BYTES]);
    out
}

fn compose(setting: &Setting, digest: &[u8; DIGEST_BYTES]) -> Bcrypt {
    let mut out = [0u8; HASH_LEN];
    out[..4].copy_from_slice(PREFIX);
    out[4] = b'0' + setting.cost / 10;
    out[5] = b'0' + setting.cost % 10;
    out[6] = b'$';
    base64::encode(&setting.salt, &mut out[SALT_AT..SALT_AT + SALT_TEXT]);
    base64::encode(digest, &mut out[SALT_AT + SALT_TEXT..]);
    Bcrypt(out)
}

pub fn hash(password: &[u8], cost: u8, salt: [u8; SALT_BYTES]) -> Result<Bcrypt, BcryptError> {
    if !(COST_MIN..=COST_MAX).contains(&cost) {
        return Err(BcryptError::Cost);
    }
    let setting = Setting { cost, salt };
    Ok(compose(&setting, &digest(password, &setting)))
}

pub fn rehash(password: &[u8], setting: &[u8]) -> Result<Bcrypt, BcryptError> {
    let setting = parse(setting)?;
    Ok(compose(&setting, &digest(password, &setting)))
}

pub fn check(password: &[u8], stored: &[u8]) -> Result<bool, BcryptError> {
    if stored.len() != HASH_LEN {
        return Err(BcryptError::Format);
    }
    let setting = parse(stored)?;
    let computed = compose(&setting, &digest(password, &setting));
    let digest_at = SALT_AT + SALT_TEXT;
    Ok(crate::equal(&computed.as_bytes()[digest_at..], &stored[digest_at..]))
}

#[cfg(test)]
mod tests {
    use super::*;

    const VECTORS: [(&str, &str); 5] = [
        ("", "$2y$05$3usovakyZ1jZ5Mlue37ie.gCgdgKhWdHO0PUp3bvG4SA./NyMwsDK"),
        ("hamix", "$2y$05$Lo.fGlKf0DVhG.Z6IP/XjeOPWP6RAdjoDVztGplYbo1qhzknNlhZK"),
        (
            "correct horse battery staple",
            "$2y$05$fTQWLxfsM82OCy9ytFpx.uCP/wFZd16q1uRObuzen.1IpNNyOzkve",
        ),
        ("пароль", "$2y$05$5tHs/Gb3/4dylRewl/XqU.1gwgV9HUQyYjIC1DqalY0FOhgjDXV02"),
        (
            "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
            "$2y$05$vraDOPVLAOiiRELdcnAuAONQBmnyJn/BuycFwCW2J0xFklHkbFzNW",
        ),
    ];

    #[test]
    fn matches_other_implementations() {
        for (password, stored) in VECTORS {
            assert_eq!(check(password.as_bytes(), stored.as_bytes()), Ok(true), "{password}");
            assert_eq!(check(b"wrong", stored.as_bytes()), Ok(false));
        }
    }

    #[test]
    fn round_trip() {
        let made = hash(b"hamix", COST_MIN, [7; SALT_BYTES]).unwrap();
        assert!(made.as_str().starts_with("$2b$04$"));
        assert_eq!(check(b"hamix", made.as_bytes()), Ok(true));
        assert_eq!(check(b"hamiy", made.as_bytes()), Ok(false));
    }

    #[test]
    fn rejects_bad_settings() {
        assert_eq!(hash(b"x", 3, [0; SALT_BYTES]), Err(BcryptError::Cost));
        assert_eq!(check(b"x", b"$1$short"), Err(BcryptError::Format));
    }
}
