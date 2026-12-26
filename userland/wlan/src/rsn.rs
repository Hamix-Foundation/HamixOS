use crate::frame::{ELEMENT_RSN, ELEMENT_VENDOR, elements};

const SUITE: [u8; 3] = [0x00, 0x0f, 0xac];
const CIPHER_CCMP: u8 = 4;
const AUTH_PASSPHRASE: u8 = 2;
const AUTH_SAE: u8 = 8;
const PROTECTED_FRAMES_REQUIRED: u16 = 1 << 6;
const VERSION: u16 = 1;
const WPA_VENDOR: [u8; 4] = [0x00, 0x50, 0xf2, 0x01];

pub const OWN: [u8; 22] = [
    ELEMENT_RSN,
    20,
    1,
    0,
    0x00,
    0x0f,
    0xac,
    CIPHER_CCMP,
    1,
    0,
    0x00,
    0x0f,
    0xac,
    CIPHER_CCMP,
    1,
    0,
    0x00,
    0x0f,
    0xac,
    AUTH_PASSPHRASE,
    0,
    0,
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Security {
    Open,
    Wpa2,
    Wpa3,
    Unsupported,
}

struct Reader<'a>(&'a [u8]);

impl Reader<'_> {
    fn number(&mut self) -> Option<u16> {
        let (&bytes, rest) = self.0.split_first_chunk()?;
        self.0 = rest;
        Some(u16::from_le_bytes(bytes))
    }

    fn suite(&mut self) -> Option<Option<u8>> {
        let (&[a, b, c, kind], rest) = self.0.split_first_chunk()?;
        self.0 = rest;
        Some(([a, b, c] == SUITE).then_some(kind))
    }

    fn contains(&mut self, wanted: &[u8]) -> Option<u8> {
        let count = self.number()?;
        let mut found = None;
        for _ in 0..count {
            let kind = self.suite()?;
            found = found.or(kind.filter(|kind| wanted.contains(kind)));
        }
        Some(found.unwrap_or_default())
    }
}

fn of_element(body: &[u8]) -> Option<Security> {
    let mut reader = Reader(body);
    if reader.number()? != VERSION {
        return None;
    }
    let is_group_strong = reader.suite()? == Some(CIPHER_CCMP);
    let is_pairwise_strong = reader.contains(&[CIPHER_CCMP])? == CIPHER_CCMP;
    if !is_group_strong || !is_pairwise_strong {
        return None;
    }
    let mut authentication = Reader(reader.0);
    let has_passphrase = reader.contains(&[AUTH_PASSPHRASE])? == AUTH_PASSPHRASE;
    let has_sae = authentication.contains(&[AUTH_SAE])? == AUTH_SAE;
    let capabilities = reader.number().unwrap_or_default();
    match capabilities & PROTECTED_FRAMES_REQUIRED == 0 {
        true if has_passphrase => Some(Security::Wpa2),
        _ if has_sae => Some(Security::Wpa3),
        _ => None,
    }
}

pub fn security(is_private: bool, information: &[u8]) -> Security {
    let mut has_wpa = false;
    for (id, body) in elements(information) {
        match id {
            ELEMENT_RSN => return of_element(body).unwrap_or(Security::Unsupported),
            ELEMENT_VENDOR => has_wpa |= body.starts_with(&WPA_VENDOR),
            _ => {}
        }
    }
    match is_private || has_wpa {
        true => Security::Unsupported,
        false => Security::Open,
    }
}
