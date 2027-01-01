#![no_std]

extern crate alloc;

mod lock;
mod locked;
mod password;
mod recovery;

pub use hxcipher::argon2::Cost;
pub use hxcipher::{assume_accelerated, is_accelerated};
pub use lock::{LOCK_BYTES, Lock, LockError, MASTER_KEY_BYTES, MasterKey, SALT_BYTES, TYPICAL_COST, Uuid};
pub use locked::{DATA_START, Keyhole, Locked, erase_lock, lock_in, lock_of, write_lock};
pub use password::{PASSWORD_LEAST, PASSWORD_MOST, PasswordError, check_password};
pub use recovery::{RECOVERY_COST, RECOVERY_SEED_BYTES, RecoverySeed, recovery_secret, recovery_text};
