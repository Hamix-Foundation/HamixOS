use crate::{Bytes, Cap};

pub const SERVICE: &str = "/svc/slot";
pub const MENU: u8 = 0;
pub const KERNEL: u8 = 1;
pub const INITRD: u8 = 2;
pub const LETTER_BYTES: usize = 1;
pub const PASSWORD_LOCK: u8 = 0;
pub const RECOVERY_LOCK: u8 = 1;
pub const LOCK_LIMIT: usize = 256;

crate::protocol! {
    name "hxslot";
    version (1, 1);
    errors {
        Absent = 1,
        TooLarge = 2,
        NotWritten = 3,
        Invalid = 11,
        Io = 15,
        NotPermitted = 20,
    }
    messages {
        16 active() -> Bytes<LETTER_BYTES>;
        17 window_page(index: u8) -> Cap;
        18 capacity(part: u8) -> u64;
        19 read_active(part: u8, offset: u64, count: u32) -> ();
        20 write_spare(part: u8, offset: u64, count: u32) -> ();
        21 finish_spare(part: u8, length: u64) -> ();
        22 switch() -> Bytes<LETTER_BYTES>;
        23 disk_lock(keyhole: u8) -> Option<Bytes<LOCK_LIMIT>>;
        24 set_disk_lock(keyhole: u8, lock: Bytes<LOCK_LIMIT>) -> ();
        25 forget_recovery_lock() -> ();
    }
}
