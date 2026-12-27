use alloc::vec;
use alloc::vec::Vec;

use crate::TlsError;
use crate::curve::{p256, p384};
use crate::digest::Hash;
use crate::montgomery::{Modulus, Number};

const MIN_PRIME: usize = 256;
const MAX_PRIME: usize = 512;
const EXPONENT: usize = 32;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Group {
    X25519,
    P256,
    P384,
}

impl Group {
    pub const ALL: [Self; 3] = [Self::X25519, Self::P256, Self::P384];

    pub const fn code(self) -> u16 {
        match self {
            Self::X25519 => 0x001d,
            Self::P256 => 0x0017,
            Self::P384 => 0x0018,
        }
    }

    pub fn of(code: usize) -> Result<Self, TlsError> {
        let known = Self::ALL.into_iter().find(|g| usize::from(g.code()) == code);
        known.ok_or(TlsError::NoCommonParameters)
    }
}

pub struct Secret([u8; 32]);

impl Secret {
    pub const fn new(bytes: [u8; 32]) -> Self {
        Self(bytes)
    }

    fn expanded<const N: usize>(&self, label: &[u8]) -> [u8; N] {
        let mut out = [0u8; N];
        Hash::Sha384.expand_label(&self.0, label, &[], &mut out);
        out
    }

    pub fn public(&self, group: Group) -> Result<Vec<u8>, TlsError> {
        match group {
            Group::X25519 => Some(hxsign::x25519_base(&self.0).to_vec()),
            Group::P256 => p256().and_then(|c| c.public(&self.expanded::<32>(b"p256"))),
            Group::P384 => p384().and_then(|c| c.public(&self.expanded::<48>(b"p384"))),
        }
        .or_malformed()
    }

    pub fn shared(&self, group: Group, theirs: &[u8]) -> Result<Vec<u8>, TlsError> {
        match group {
            Group::X25519 => {
                let theirs = <&[u8; 32]>::try_from(theirs).map_err(|_| TlsError::Malformed)?;
                let shared = hxsign::x25519(&self.0, theirs);
                (shared != [0; 32]).then(|| shared.to_vec())
            }
            Group::P256 => p256().and_then(|c| c.shared(&self.expanded::<32>(b"p256"), theirs)),
            Group::P384 => p384().and_then(|c| c.shared(&self.expanded::<48>(b"p384"), theirs)),
        }
        .or_malformed()
    }

    pub fn finite(&self, prime: &[u8], generator: &[u8], theirs: &[u8]) -> Result<Finite, TlsError> {
        let zeros = prime.iter().take_while(|b| **b == 0).count();
        let prime = &prime[zeros..];
        let exponent = self.expanded::<EXPONENT>(b"finite");
        match prime.len() {
            MIN_PRIME => finite::<32>(prime, generator, theirs, &exponent),
            257..=384 => finite::<48>(prime, generator, theirs, &exponent),
            385..=MAX_PRIME => finite::<64>(prime, generator, theirs, &exponent),
            _ => return Err(TlsError::NoCommonParameters),
        }
        .or_malformed()
    }
}

trait OrMalformed<T> {
    fn or_malformed(self) -> Result<T, TlsError>;
}

impl<T> OrMalformed<T> for Option<T> {
    fn or_malformed(self) -> Result<T, TlsError> {
        self.ok_or(TlsError::Malformed)
    }
}

pub struct Finite {
    pub ours: Vec<u8>,
    pub shared: Vec<u8>,
}

fn finite<const N: usize>(prime: &[u8], generator: &[u8], theirs: &[u8], exponent: &[u8]) -> Option<Finite> {
    let value = Number::<N>::from_bytes(prime)?;
    let modulus = Modulus::new(value)?;
    let last = value.minus(&Number::small(1)).0;
    let checked = |bytes: &[u8]| {
        let number = Number::<N>::from_bytes(bytes)?;
        let is_inside = Number::small(1).is_below(&number) && number.is_below(&last);
        is_inside.then(|| modulus.enter(&number))
    };
    let exponent = Number::<4>::from_bytes(exponent)?;
    let raised = |base: Number<N>| {
        let mut out = vec![0u8; prime.len()];
        modulus
            .leave(&modulus.secret_power(&base, &exponent))
            .write_bytes(&mut out);
        out
    };
    let ours = raised(checked(generator)?);
    let mut shared = raised(checked(theirs)?);
    let zeros = shared.iter().take_while(|b| **b == 0).count();
    shared.drain(..zeros);
    Some(Finite { ours, shared })
}
