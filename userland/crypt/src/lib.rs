#![no_std]

mod base64;
mod bcrypt;
mod blowfish;
mod pi;

pub use bcrypt::{Bcrypt, BcryptError, COST_DEFAULT, COST_MAX, COST_MIN, HASH_LEN, SALT_BYTES, check, hash, rehash};

pub fn equal(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |d, (x, y)| d | (x ^ y)) == 0
}
