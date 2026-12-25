use crate::Cap;

pub const SERVICE: &str = "/svc/blk";
pub const BLOCK_BYTES: usize = 4096;

crate::structure! {
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub struct Geometry {
        pub blocks: u64,
        pub read_only: bool,
    }
}

crate::protocol! {
    name "hxblk";
    version (1, 0);
    errors {
        NotFound = 1,
        ReadOnly = 6,
        Invalid = 11,
        Io = 15,
    }
    messages {
        16 disks() -> u32;
        17 geometry(disk: u32) -> Geometry;
        18 window_page(index: u8) -> Cap;
        19 read(disk: u32, first: u64, count: u32) -> ();
        20 write(disk: u32, first: u64, count: u32) -> ();
        21 flush(disk: u32) -> ();
    }
}
