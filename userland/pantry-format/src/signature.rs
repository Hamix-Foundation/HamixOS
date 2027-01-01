use alloc::borrow::ToOwned;
use alloc::string::String;
use alloc::vec;
use core::fmt::Write;

use hxsign::{
    PUBLIC_KEY_BYTES, SECRET_KEY_BYTES, SIGNATURE_BYTES, SLH_PUBLIC_KEY_BYTES, SLH_SECRET_SEED_BYTES,
    SLH_SIGNATURE_BYTES, SlhKey,
};

use crate::index::IndexError;
use crate::valid_name;

const CLASSIC_SCHEME: &str = "ed25519";
const LASTING_SCHEME: &str = "slh-dsa-sha2-128s";
const LASTING_SEED_PURPOSE: &[u8] = b"hamixos pantry slh-dsa-sha2-128s";

pub struct SecretKey {
    classic: [u8; SECRET_KEY_BYTES],
    lasting: SlhKey,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PublicKey {
    classic: [u8; PUBLIC_KEY_BYTES],
    lasting: Option<[u8; SLH_PUBLIC_KEY_BYTES]>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Signature {
    pub key: String,
    classic: [u8; SIGNATURE_BYTES],
    lasting: Option<[u8; SLH_SIGNATURE_BYTES]>,
}

pub struct SignatureFiles {
    pub classic: String,
    pub lasting: String,
}

fn line(words: &[&str], bytes: &[u8]) -> String {
    let mut digits = vec![0; 2 * bytes.len()];
    hxsign::to_hex(bytes, &mut digits);
    let mut text = String::new();
    words.iter().for_each(|word| {
        let _ = write!(text, "{word} ");
    });
    let _ = writeln!(text, "{}", core::str::from_utf8(&digits).unwrap_or_default());
    text
}

fn parse_signature<const N: usize>(text: &str, scheme: &str) -> Result<(String, [u8; N]), IndexError> {
    let mut words = text.split_ascii_whitespace();
    let (Some(found), Some(key), Some(hex), None) = (words.next(), words.next(), words.next(), words.next()) else {
        return Err(IndexError::Signature);
    };
    if found != scheme {
        return Err(IndexError::Signature);
    }
    if !valid_name(key) {
        return Err(IndexError::Key);
    }
    let bytes = hxsign::from_hex(hex.as_bytes()).ok_or(IndexError::Signature)?;
    Ok((key.to_owned(), bytes))
}

fn parse_key<const N: usize>(line: &str, scheme: &str) -> Result<[u8; N], IndexError> {
    let mut words = line.split_ascii_whitespace();
    match (words.next(), words.next(), words.next()) {
        (Some(found), Some(hex), None) if found == scheme => hxsign::from_hex(hex.as_bytes()).ok_or(IndexError::Key),
        _ => Err(IndexError::Key),
    }
}

impl SecretKey {
    pub fn new(seed: &[u8; SECRET_KEY_BYTES]) -> Self {
        let mut hash = hxsign::Sha512::new();
        hash.update(LASTING_SEED_PURPOSE);
        hash.update(seed);
        let digest = hash.finish();
        let lasting: [u8; SLH_SECRET_SEED_BYTES] = core::array::from_fn(|i| digest[i]);
        Self {
            classic: *seed,
            lasting: SlhKey::new(&lasting),
        }
    }

    pub fn public(&self) -> PublicKey {
        PublicKey {
            classic: hxsign::public_key(&self.classic),
            lasting: Some(*self.lasting.public()),
        }
    }
}

impl PublicKey {
    pub fn parse(text: &str) -> Result<Self, IndexError> {
        let mut lines = text.lines();
        let classic = parse_key(lines.next().ok_or(IndexError::Key)?, CLASSIC_SCHEME)?;
        let lasting = lines.next().map(|line| parse_key(line, LASTING_SCHEME)).transpose()?;
        match lines.next() {
            None => Ok(Self { classic, lasting }),
            Some(_) => Err(IndexError::Key),
        }
    }

    pub fn render(&self) -> String {
        let mut text = line(&[CLASSIC_SCHEME], &self.classic);
        if let Some(lasting) = &self.lasting {
            text += &line(&[LASTING_SCHEME], lasting);
        }
        text
    }
}

impl Signature {
    pub fn create(key: &str, secret: &SecretKey, index: &[u8]) -> Self {
        Self {
            key: key.to_owned(),
            classic: hxsign::sign(&secret.classic, index),
            lasting: Some(secret.lasting.sign(index)),
        }
    }

    pub fn parse(classic: &str, lasting: Option<&str>) -> Result<Self, IndexError> {
        let (key, classic) = parse_signature(classic, CLASSIC_SCHEME)?;
        let lasting = lasting.map(|text| parse_signature(text, LASTING_SCHEME)).transpose()?;
        match lasting {
            Some((other, _)) if other != key => Err(IndexError::Key),
            lasting => Ok(Self {
                key,
                classic,
                lasting: lasting.map(|(_, bytes)| bytes),
            }),
        }
    }

    pub fn render(&self) -> SignatureFiles {
        let lasting = self.lasting.as_ref();
        SignatureFiles {
            classic: line(&[CLASSIC_SCHEME, &self.key], &self.classic),
            lasting: lasting.map_or_else(String::new, |bytes| line(&[LASTING_SCHEME, &self.key], bytes)),
        }
    }

    pub fn verifies(&self, public: &PublicKey, index: &[u8]) -> bool {
        let outlives_quantum = match (&public.lasting, &self.lasting) {
            (None, _) => true,
            (Some(key), Some(signature)) => hxsign::slh_verify(key, index, signature),
            (Some(_), None) => false,
        };
        outlives_quantum && hxsign::verify(&public.classic, index, &self.classic)
    }
}
