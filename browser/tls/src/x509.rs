use alloc::vec::Vec;

use crate::TlsError;
use crate::curve::{p256, p384};
use crate::der::{BIT_STRING, BOOLEAN, GENERALIZED_TIME, OBJECT, OCTET_STRING, Reader, SEQUENCE, UTC_TIME};
use crate::digest::Hash;
use crate::rsa::{verify_pkcs1, verify_pss};

const RSA_KEY: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x01, 0x01];
const RSA_SHA256: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x01, 0x0b];
const RSA_SHA384: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x01, 0x0c];
const RSA_SHA512: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x01, 0x0d];
const EC_KEY: &[u8] = &[0x2a, 0x86, 0x48, 0xce, 0x3d, 0x02, 0x01];
const EC_P256: &[u8] = &[0x2a, 0x86, 0x48, 0xce, 0x3d, 0x03, 0x01, 0x07];
const EC_P384: &[u8] = &[0x2b, 0x81, 0x04, 0x00, 0x22];
const ECDSA_SHA256: &[u8] = &[0x2a, 0x86, 0x48, 0xce, 0x3d, 0x04, 0x03, 0x02];
const ECDSA_SHA384: &[u8] = &[0x2a, 0x86, 0x48, 0xce, 0x3d, 0x04, 0x03, 0x03];
const ECDSA_SHA512: &[u8] = &[0x2a, 0x86, 0x48, 0xce, 0x3d, 0x04, 0x03, 0x04];
const ED25519: &[u8] = &[0x2b, 0x65, 0x70];
const KEY_USAGE: &[u8] = &[0x55, 0x1d, 0x0f];
const ALTERNATIVE_NAMES: &[u8] = &[0x55, 0x1d, 0x11];
const BASIC_CONSTRAINTS: &[u8] = &[0x55, 0x1d, 0x13];
const NAME_CONSTRAINTS: &[u8] = &[0x55, 0x1d, 0x1e];
const POLICIES: &[u8] = &[0x55, 0x1d, 0x20];
const POLICY_CONSTRAINTS: &[u8] = &[0x55, 0x1d, 0x24];
const EXTENDED_USAGE: &[u8] = &[0x55, 0x1d, 0x25];
const SERVER_AUTHENTICATION: &[u8] = &[0x2b, 0x06, 0x01, 0x05, 0x05, 0x07, 0x03, 0x01];
const ANY_USAGE: &[u8] = &[0x55, 0x1d, 0x25, 0x00];
const DNS_NAME: u8 = 0x82;
const IP_ADDRESS: u8 = 0x87;
const VERSION: u8 = 0xa0;
const EXTENSIONS: u8 = 0xa3;
const ISSUER_ID: u8 = 0x81;
const SUBJECT_ID: u8 = 0x82;
const PERMITTED: u8 = 0xa0;
const EXCLUDED: u8 = 0xa1;
const CERTIFICATE_SIGN: u8 = 0x04;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PublicKey<'a> {
    Rsa { modulus: &'a [u8], exponent: &'a [u8] },
    P256(&'a [u8]),
    P384(&'a [u8]),
    Ed25519(&'a [u8]),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scheme {
    RsaPkcs1(Hash),
    RsaPss(Hash),
    Ecdsa(Hash),
    Ed25519,
}

impl PublicKey<'_> {
    pub fn verify(&self, scheme: Scheme, message: &[u8], signature: &[u8]) -> Result<(), TlsError> {
        let valid = match (self, scheme) {
            (Self::Rsa { modulus, exponent }, Scheme::RsaPkcs1(hash)) => {
                verify_pkcs1(modulus, exponent, hash, message, signature)
            }
            (Self::Rsa { modulus, exponent }, Scheme::RsaPss(hash)) => {
                verify_pss(modulus, exponent, hash, message, signature)
            }
            (Self::P256(key) | Self::P384(key), Scheme::Ecdsa(hash)) => {
                let mut pair = Reader::new(signature).enter(SEQUENCE)?;
                let (r, s) = (pair.unsigned()?, pair.unsigned()?);
                let digest = hash.of(message);
                let digest = digest.as_slice();
                match self {
                    Self::P256(_) => p256().and_then(|c| c.verify(key, digest, r, s)),
                    _ => p384().and_then(|c| c.verify(key, digest, r, s)),
                }
                .unwrap_or(false)
            }
            (Self::Ed25519(key), Scheme::Ed25519) => match (<&[u8; 32]>::try_from(*key), signature.try_into()) {
                (Ok(key), Ok(signature)) => hxsign::verify(key, message, signature),
                _ => false,
            },
            _ => false,
        };
        match valid {
            true => Ok(()),
            false => Err(TlsError::BadSignature),
        }
    }
}

#[derive(Clone, Debug)]
pub struct Certificate<'a> {
    signed: &'a [u8],
    pub issuer: &'a [u8],
    pub subject: &'a [u8],
    not_before: u64,
    not_after: u64,
    pub key: PublicKey<'a>,
    scheme: Option<Scheme>,
    signature: &'a [u8],
    names: Vec<&'a [u8]>,
    addresses: Vec<&'a [u8]>,
    is_authority: bool,
    path_length: Option<usize>,
    may_sign: bool,
    for_servers: bool,
    permitted: Vec<&'a [u8]>,
    excluded: Vec<&'a [u8]>,
}

fn digits(bytes: &[u8]) -> Result<u64, TlsError> {
    bytes.iter().try_fold(0u64, |all, b| match b {
        b'0'..=b'9' => Ok(all * 10 + u64::from(b - b'0')),
        _ => Err(TlsError::BadCertificate),
    })
}

fn days_from_epoch(year: u64, month: u64, day: u64) -> u64 {
    let (y, m) = match month <= 2 {
        true => (year - 1, month + 9),
        false => (year, month - 3),
    };
    let days = 365 * y + y / 4 - y / 100 + y / 400 + (153 * m + 2) / 5 + day - 1;
    days.saturating_sub(719_468)
}

fn time(reader: &mut Reader) -> Result<u64, TlsError> {
    let element = reader.next()?;
    let (year, rest) = match (element.tag, element.body.len()) {
        (UTC_TIME, 13) => {
            let short = digits(&element.body[..2])?;
            let century = if short >= 50 { 1900 } else { 2000 };
            (century + short, &element.body[2..])
        }
        (GENERALIZED_TIME, 15) => (digits(&element.body[..4])?, &element.body[4..]),
        _ => return Err(TlsError::BadCertificate),
    };
    let field = |i: usize| digits(&rest[2 * i..2 * i + 2]);
    let (month, day) = (field(0)?, field(1)?);
    if rest[10] != b'Z' || !(1..=12).contains(&month) || !(1..=31).contains(&day) || year < 1950 {
        return Err(TlsError::BadCertificate);
    }
    Ok(days_from_epoch(year.max(1970), month, day) * 86_400 + field(2)? * 3600 + field(3)? * 60 + field(4)?)
}

fn public_key<'a>(info: &mut Reader<'a>) -> Result<PublicKey<'a>, TlsError> {
    let mut algorithm = info.enter(SEQUENCE)?;
    let kind = algorithm.expect(OBJECT)?;
    let bits = info.bits()?;
    if kind == RSA_KEY {
        let mut key = Reader::new(bits).enter(SEQUENCE)?;
        return Ok(PublicKey::Rsa {
            modulus: key.unsigned()?,
            exponent: key.unsigned()?,
        });
    }
    if kind == ED25519 {
        return Ok(PublicKey::Ed25519(bits));
    }
    if kind != EC_KEY {
        return Err(TlsError::BadCertificate);
    }
    match algorithm.expect(OBJECT)? {
        curve if curve == EC_P256 => Ok(PublicKey::P256(bits)),
        curve if curve == EC_P384 => Ok(PublicKey::P384(bits)),
        _ => Err(TlsError::BadCertificate),
    }
}

fn scheme_of(oid: &[u8]) -> Option<Scheme> {
    [
        (RSA_SHA256, Scheme::RsaPkcs1(Hash::Sha256)),
        (RSA_SHA384, Scheme::RsaPkcs1(Hash::Sha384)),
        (RSA_SHA512, Scheme::RsaPkcs1(Hash::Sha512)),
        (ECDSA_SHA256, Scheme::Ecdsa(Hash::Sha256)),
        (ECDSA_SHA384, Scheme::Ecdsa(Hash::Sha384)),
        (ECDSA_SHA512, Scheme::Ecdsa(Hash::Sha512)),
        (ED25519, Scheme::Ed25519),
    ]
    .into_iter()
    .find_map(|(known, scheme)| (known == oid).then_some(scheme))
}

fn ends_with_name(host: &[u8], base: &[u8]) -> bool {
    let base = base.strip_prefix(b".").unwrap_or(base);
    if base.is_empty() || host.eq_ignore_ascii_case(base) {
        return true;
    }
    host.len() > base.len()
        && host[host.len() - base.len()..].eq_ignore_ascii_case(base)
        && host[host.len() - base.len() - 1] == b'.'
}

fn matches_name(pattern: &[u8], host: &[u8]) -> bool {
    match pattern.strip_prefix(b"*.") {
        Some(base) => host
            .iter()
            .position(|b| *b == b'.')
            .is_some_and(|dot| dot > 0 && base.contains(&b'.') && host[dot + 1..].eq_ignore_ascii_case(base)),
        None => pattern.eq_ignore_ascii_case(host),
    }
}

fn parse_address(host: &str) -> Option<[u8; 4]> {
    let mut parts = host.split('.');
    let mut out = [0u8; 4];
    for byte in &mut out {
        *byte = parts.next()?.parse().ok()?;
    }
    parts.next().is_none().then_some(out)
}

impl<'a> Certificate<'a> {
    pub fn parse(der: &'a [u8]) -> Result<Self, TlsError> {
        let mut outer = Reader::new(der);
        let mut whole = outer.enter(SEQUENCE)?;
        let body = whole.next()?;
        let mut algorithm = whole.enter(SEQUENCE)?;
        let scheme = scheme_of(algorithm.expect(OBJECT)?);
        let signature = whole.bits()?;
        if body.tag != SEQUENCE || !outer.is_empty() || !whole.is_empty() {
            return Err(TlsError::BadCertificate);
        }
        let mut tbs = Reader::new(body.body);
        tbs.optional(VERSION)?;
        tbs.next()?;
        let mut inner = tbs.enter(SEQUENCE)?;
        if scheme_of(inner.expect(OBJECT)?) != scheme {
            return Err(TlsError::BadCertificate);
        }
        let issuer = tbs.next()?.whole;
        let mut validity = tbs.enter(SEQUENCE)?;
        let (not_before, not_after) = (time(&mut validity)?, time(&mut validity)?);
        let subject = tbs.next()?.whole;
        let key = public_key(&mut tbs.enter(SEQUENCE)?)?;
        tbs.optional(ISSUER_ID)?;
        tbs.optional(SUBJECT_ID)?;
        let mut certificate = Self {
            signed: body.whole,
            issuer,
            subject,
            not_before,
            not_after,
            key,
            scheme,
            signature,
            names: Vec::new(),
            addresses: Vec::new(),
            is_authority: false,
            path_length: None,
            may_sign: true,
            for_servers: true,
            permitted: Vec::new(),
            excluded: Vec::new(),
        };
        if let Some(extensions) = tbs.optional(EXTENSIONS)? {
            let mut list = Reader::new(extensions).enter(SEQUENCE)?;
            while !list.is_empty() {
                let mut extension = list.enter(SEQUENCE)?;
                let id = extension.expect(OBJECT)?;
                let critical = extension.optional(BOOLEAN)?.is_some_and(|b| b != [0]);
                certificate.extend(id, critical, extension.expect(OCTET_STRING)?)?;
            }
        }
        Ok(certificate)
    }

    fn extend(&mut self, id: &[u8], critical: bool, value: &'a [u8]) -> Result<(), TlsError> {
        let mut reader = Reader::new(value);
        match id {
            id if id == KEY_USAGE => {
                let bits = reader.expect(BIT_STRING)?;
                self.may_sign = bits.get(1).is_some_and(|b| b & CERTIFICATE_SIGN != 0);
            }
            id if id == ALTERNATIVE_NAMES => {
                let mut names = reader.enter(SEQUENCE)?;
                while !names.is_empty() {
                    let name = names.next()?;
                    match name.tag {
                        DNS_NAME => self.names.push(name.body),
                        IP_ADDRESS => self.addresses.push(name.body),
                        _ => {}
                    }
                }
            }
            id if id == BASIC_CONSTRAINTS => {
                let mut fields = reader.enter(SEQUENCE)?;
                self.is_authority = fields.optional(BOOLEAN)?.is_some_and(|b| b != [0]);
                if !fields.is_empty() {
                    let length = fields.unsigned()?;
                    self.path_length = Some(length.iter().fold(0usize, |all, b| all << 8 | usize::from(*b)));
                }
            }
            id if id == EXTENDED_USAGE => {
                let mut uses = reader.enter(SEQUENCE)?;
                self.for_servers = false;
                while !uses.is_empty() {
                    let usage = uses.expect(OBJECT)?;
                    self.for_servers |= usage == SERVER_AUTHENTICATION || usage == ANY_USAGE;
                }
            }
            id if id == NAME_CONSTRAINTS => {
                let mut fields = reader.enter(SEQUENCE)?;
                while !fields.is_empty() {
                    let field = fields.next()?;
                    let mut trees = Reader::new(field.body);
                    while !trees.is_empty() {
                        let base = trees.enter(SEQUENCE)?.next()?;
                        match (field.tag, base.tag) {
                            (PERMITTED, DNS_NAME) => self.permitted.push(base.body),
                            (EXCLUDED, DNS_NAME) => self.excluded.push(base.body),
                            _ => {}
                        }
                    }
                }
            }
            id if id == POLICIES || id == POLICY_CONSTRAINTS => {}
            _ if critical => return Err(TlsError::BadCertificate),
            _ => {}
        }
        Ok(())
    }

    pub fn check_time(&self, now: u64) -> Result<(), TlsError> {
        match (self.not_before..=self.not_after).contains(&now) {
            true => Ok(()),
            false => Err(TlsError::Expired),
        }
    }

    pub fn check_host(&self, host: &str) -> Result<(), TlsError> {
        let valid = match parse_address(host) {
            Some(address) => self.addresses.iter().any(|a| **a == address),
            None => self.names.iter().any(|name| matches_name(name, host.as_bytes())),
        };
        match (valid, self.for_servers) {
            (true, true) => Ok(()),
            (false, _) => Err(TlsError::WrongHost),
            (true, false) => Err(TlsError::BadCertificate),
        }
    }

    pub fn may_issue(&self, below: usize, host: &str) -> bool {
        let host = host.as_bytes();
        self.is_authority
            && self.may_sign
            && self.for_servers
            && self.path_length.is_none_or(|limit| below <= limit)
            && (self.permitted.is_empty() || self.permitted.iter().any(|base| ends_with_name(host, base)))
            && !self.excluded.iter().any(|base| ends_with_name(host, base))
    }

    pub fn verify_issued_by(&self, issuer: &PublicKey) -> Result<(), TlsError> {
        issuer.verify(self.scheme.ok_or(TlsError::BadSignature)?, self.signed, self.signature)
    }
}
