use crate::{Bytes, Cap};

pub const DATA_BYTES: usize = 512;
pub const NAME_BYTES: usize = 20;

crate::structure! {
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub struct Extent {
        pub start: u64,
        pub len: u32,
    }
}

crate::structure! {
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub struct Record {
        pub id: u16,
        pub offset: i32,
        pub name: Bytes<NAME_BYTES>,
        pub extents: [Extent; 2],
        pub parent: Option<Extent>,
        pub hidden: bool,
    }
}

crate::structure! {
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub struct Grant {
        pub tag: u8,
        pub cap: Cap,
    }
}

crate::protocol! {
    name "hxproto.selftest";
    version (2, 3);
    errors {
        Overflow = 1,
        Denied = 2,
    }
    messages {
        16 add(a: u32, b: u32) -> u32;
        17 negate(value: i64) -> i64;
        18 reverse(data: Bytes<DATA_BYTES>) -> Bytes<DATA_BYTES>;
        19 whoami() -> usize;
        20 give(cap: Cap) -> Option<usize>;
        21 take() -> Cap;
        22 mix(bytes: [u8; 4], flag: bool, small: Option<i8>) -> (u16, bool, Option<i8>);
        23 stop() -> ();
        24 inspect(record: Record) -> Record;
        25 grant(grant: Grant) -> (u8, Option<usize>);
        26 trio(a: Cap, b: Cap, c: Cap) -> (Option<usize>, Option<usize>, Option<usize>);
        27 deal() -> (Cap, Cap, Cap);
        28 later(value: u32) -> u32;
        29 waiting() -> u32;
        30 release() -> u32;
        31 abandon() -> u32;
    }
}
