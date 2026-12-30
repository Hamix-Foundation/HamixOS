use alloc::boxed::Box;
use alloc::vec::Vec;

use crate::TlsError;
use crate::x509::Certificate;

const MAX_CHAIN: usize = 8;
const BEGIN: &str = "-----BEGIN CERTIFICATE-----";
const END: &str = "-----END CERTIFICATE-----";

fn decode_base64(text: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(text.len() * 3 / 4);
    let (mut bits, mut count) = (0u32, 0u32);
    for c in text.bytes().filter(|c| !c.is_ascii_whitespace() && *c != b'=') {
        let digit = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return None,
        };
        bits = bits << 6 | u32::from(digit);
        count += 6;
        if count >= 8 {
            count -= 8;
            out.push((bits >> count) as u8);
        }
    }
    Some(out)
}

pub fn decode_pem(text: &str) -> Vec<Vec<u8>> {
    text.split(BEGIN)
        .skip(1)
        .filter_map(|part| part.split(END).next())
        .filter_map(decode_base64)
        .collect()
}

pub type Entropy = Box<dyn Fn() -> Option<[u8; 96]> + Send + Sync>;

#[derive(Default)]
pub struct TrustStore {
    roots: Vec<Vec<u8>>,
    entropy: Option<Entropy>,
}

impl TrustStore {
    pub fn from_pem(text: &str) -> Self {
        let mut roots = decode_pem(text);
        roots.retain(|der| Certificate::parse(der).is_ok());
        Self { roots, entropy: None }
    }

    pub fn with_entropy(mut self, entropy: Entropy) -> Self {
        self.entropy = Some(entropy);
        self
    }

    pub fn draw(&self) -> Option<[u8; 96]> {
        self.entropy.as_ref()?()
    }

    pub fn len(&self) -> usize {
        self.roots.len()
    }

    pub fn is_empty(&self) -> bool {
        self.roots.is_empty()
    }

    fn anchored(&self, certificate: &Certificate, below: usize, host: &str, now: u64) -> Result<(), TlsError> {
        let candidates = self.roots.iter().filter_map(|der| Certificate::parse(der).ok());
        let mut outcome = Err(TlsError::UnknownIssuer);
        for root in candidates.filter(|root| root.subject == certificate.issuer && root.may_issue(below, host)) {
            let checked = root.check_time(now);
            match checked.and_then(|()| certificate.verify_issued_by(&root.key)) {
                Ok(()) => return Ok(()),
                Err(e) => outcome = Err(e),
            }
        }
        outcome
    }

    pub fn verify<'a>(&self, chain: &'a [Vec<u8>], host: &str, now: u64) -> Result<Certificate<'a>, TlsError> {
        let leaf = Certificate::parse(chain.first().ok_or(TlsError::BadCertificate)?)?;
        leaf.check_host(host)?;
        leaf.check_time(now)?;
        let others: Vec<Certificate> = chain[1..]
            .iter()
            .take(MAX_CHAIN)
            .filter_map(|der| Certificate::parse(der).ok())
            .collect();
        let mut current = &leaf;
        for depth in 0..MAX_CHAIN {
            match self.anchored(current, depth, host, now) {
                Ok(()) => return Ok(leaf.clone()),
                Err(TlsError::UnknownIssuer) => {}
                Err(e) => return Err(e),
            }
            let issuer = others.iter().find(|c| {
                c.subject == current.issuer
                    && c.may_issue(depth, host)
                    && c.check_time(now).is_ok()
                    && current.verify_issued_by(&c.key).is_ok()
            });
            current = issuer.ok_or(TlsError::UnknownIssuer)?;
        }
        Err(TlsError::UnknownIssuer)
    }
}
