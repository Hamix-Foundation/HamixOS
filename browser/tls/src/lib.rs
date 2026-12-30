#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

use alloc::boxed::Box;

mod aes;
mod chacha;
mod classic;
mod client;
mod curve;
mod der;
mod digest;
mod montgomery;
mod record;
mod rsa;
mod share;
mod trust;
mod x509;

pub use aes::{AesCtr, AesGcm};
pub use client::{Config, Session};
pub use digest::{Digest, Hash};
pub use trust::{Entropy, TrustStore, decode_pem};
pub use x509::Certificate;

pub trait Transport {
    fn read(&mut self, buffer: &mut [u8]) -> Result<usize, TlsError>;
    fn write_all(&mut self, bytes: &[u8]) -> Result<(), TlsError>;
}

pub type Wire = Box<dyn Transport + Send>;

impl Transport for Wire {
    fn read(&mut self, buffer: &mut [u8]) -> Result<usize, TlsError> {
        (**self).read(buffer)
    }

    fn write_all(&mut self, bytes: &[u8]) -> Result<(), TlsError> {
        (**self).write_all(bytes)
    }
}

pub trait Channel: Transport {
    fn close(&mut self);
}

pub trait Guard: Send + Sync {
    fn protect(&self, wire: Wire, host: &str, now: u64) -> Result<Box<dyn Channel + Send>, TlsError>;
}

impl<T: Transport> Transport for Session<T> {
    fn read(&mut self, buffer: &mut [u8]) -> Result<usize, TlsError> {
        Self::read(self, buffer)
    }

    fn write_all(&mut self, bytes: &[u8]) -> Result<(), TlsError> {
        Self::write_all(self, bytes)
    }
}

impl<T: Transport> Channel for Session<T> {
    fn close(&mut self) {
        Self::close(self);
    }
}

impl Guard for TrustStore {
    fn protect(&self, wire: Wire, host: &str, now: u64) -> Result<Box<dyn Channel + Send>, TlsError> {
        let config = Config { trust: self, host, now };
        Ok(Box::new(Session::connect(wire, &config)?))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TlsError {
    Transport,
    Closed,
    Truncated,
    Malformed,
    Unexpected,
    BadRecord,
    TooLarge,
    Alert(u8),
    NoCommonParameters,
    BadCertificate,
    UnknownIssuer,
    Expired,
    WrongHost,
    BadSignature,
}

impl core::fmt::Display for TlsError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        let text = match self {
            Self::Transport => "the connection failed",
            Self::Closed => "the connection was closed",
            Self::Truncated => "the connection was cut off",
            Self::Malformed => "the server sent a malformed message",
            Self::Unexpected => "the server sent an unexpected message",
            Self::BadRecord => "a record failed authentication",
            Self::TooLarge => "a message is too large",
            Self::Alert(code) => return write!(f, "the server refused the connection (alert {code})"),
            Self::NoCommonParameters => "the server and the browser know no common secure parameters",
            Self::BadCertificate => "the certificate is not valid for a web site",
            Self::UnknownIssuer => "the certificate comes from an unknown issuer",
            Self::Expired => "the certificate has expired or is not valid yet",
            Self::WrongHost => "the certificate belongs to another site",
            Self::BadSignature => "a signature is wrong",
        };
        f.write_str(text)
    }
}

#[cfg(test)]
mod tests;
