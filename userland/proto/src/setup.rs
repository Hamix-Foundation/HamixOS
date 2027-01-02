use crate::Cap;

pub const SERVICE: &str = "/svc/setup";

crate::structure! {
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub struct Target {
        pub blocks: u64,
        pub read_only: bool,
        pub is_medium: bool,
    }
}

crate::protocol! {
    name "hxsetup";
    version (1, 0);
    errors {
        NotFound = 1,
        Busy = 2,
        ReadOnly = 6,
        Invalid = 11,
        Io = 15,
        NotPermitted = 20,
    }
    messages {
        16 disks() -> u32;
        17 target(disk: u32) -> Target;
        18 window_page(index: u8) -> Cap;
        19 claim(disk: u32) -> ();
        20 read(disk: u32, first: u64, count: u32) -> ();
        21 write(disk: u32, first: u64, count: u32) -> ();
        22 flush(disk: u32) -> ();
    }
}
