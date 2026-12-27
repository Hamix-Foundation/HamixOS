#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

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
pub use client::{Config, Session, Transport};
pub use digest::{Digest, Hash};
pub use trust::{TrustStore, decode_pem};
pub use x509::Certificate;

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
            Self::NoCommonParameters => "the server does not support TLS 1.3 with X25519",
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
