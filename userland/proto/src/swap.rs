use crate::Cap;

pub const SERVICE: &str = "/svc/swap";
pub const SEGMENT_BYTES: usize = 64 * 1024;

crate::structure! {
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub struct Usage {
        pub held_bytes: u64,
        pub memory_bytes: u64,
        pub memory_limit: u64,
        pub disk_used: u64,
        pub disk_limit: u64,
    }
}

crate::protocol! {
    name "hxswap";
    version (1, 2);
    errors {
        Full = 1,
        Absent = 2,
        Lost = 3,
        TooManySessions = 4,
        NoRoom = 5,
        Exists = 6,
        NoDisk = 7,
        Invalid = 11,
        Busy = 12,
        NoMemory = 13,
        Io = 15,
        NotPermitted = 20,
    }
    messages {
        16 session() -> Cap;
        17 window_page(index: u8) -> Cap;
        18 put(segment: u64) -> ();
        19 take(segment: u64) -> ();
        20 discard(first: u64, count: u32) -> ();
        21 usage() -> Usage;
        22 create(mebibytes: u64) -> ();
        23 room() -> u64;
        24 trade(wanted: u64, given: u64) -> ();
        25 release_disk() -> ();
    }
}
