#![no_std]

extern crate alloc;

pub mod aes;
pub mod argon2;
mod blake2;
pub mod seal;
pub mod xts;

pub use aes::{assume_accelerated, is_accelerated};
