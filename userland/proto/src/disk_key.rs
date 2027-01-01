use crate::Bytes;

pub const SERVICE: &str = "/svc/disk-key";
pub const LOCK_LIMIT: usize = 256;
pub const KEY_BYTES: usize = 64;

crate::protocol! {
    name "hxunlock";
    version (2, 0);
    errors {
        Invalid = 11,
        NoMemory = 12,
        Io = 15,
    }
    messages {
        16 unlock(lock: Bytes<LOCK_LIMIT>, recovery: Option<Bytes<LOCK_LIMIT>>) -> Bytes<KEY_BYTES>;
        17 dismiss() -> ();
    }
}
