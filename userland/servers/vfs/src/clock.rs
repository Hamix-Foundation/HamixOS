use core::sync::atomic::{AtomicU64, Ordering};

pub use hxproto::time::now;
use hxproto::vfs::Time;

static VERSION: AtomicU64 = AtomicU64::new(1);

pub fn next_version() -> u64 {
    VERSION.fetch_add(1, Ordering::Relaxed)
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Times {
    pub accessed: Time,
    pub modified: Time,
    pub changed: Time,
}

impl Times {
    pub fn all(at: Time) -> Self {
        Self {
            accessed: at,
            modified: at,
            changed: at,
        }
    }
}
