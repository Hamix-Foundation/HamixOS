#![no_std]

extern crate alloc;

mod lock;
mod locked;

pub use hxcipher::argon2::Cost;
pub use hxcipher::{assume_accelerated, is_accelerated};
pub use lock::{LOCK_BYTES, Lock, LockError, MASTER_KEY_BYTES, MasterKey, SALT_BYTES, TYPICAL_COST, Uuid};
pub use locked::{DATA_START, Locked, lock_of, write_lock};
