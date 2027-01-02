use crate::vfs::{DirEntry, FsStat, NAME_BYTES, PATH_BYTES, Status, Time};
use crate::{Bytes, Cap};

pub const SERVICE: &str = "/svc/fs";

crate::protocol! {
    name "hxfs";
    version (1, 1);
    errors {
        NotFound = 1,
        Exists = 2,
        NotDirectory = 3,
        IsDirectory = 4,
        NotEmpty = 5,
        ReadOnly = 6,
        NoSpace = 9,
        NameTooLong = 10,
        Invalid = 11,
        Io = 15,
        NotPermitted = 20,
        Absent = 40,
        TooLarge = 41,
    }
    messages {
        16 root() -> u64;
        17 usage() -> FsStat;
        18 attributes(node: u64) -> Status;
        19 lookup(dir: u64, name: Bytes<NAME_BYTES>) -> u64;
        20 parent(dir: u64) -> u64;
        21 entry(dir: u64, cookie: u64) -> Option<DirEntry>;
        22 window_page(index: u8) -> Cap;
        23 read(node: u64, offset: u64, count: u32) -> u32;
        24 write(node: u64, offset: u64, count: u32) -> u32;
        25 truncate(node: u64, length: u64) -> ();
        26 create(dir: u64, name: Bytes<NAME_BYTES>, kind: u8, mode: u16, uid: u32, gid: u32) -> u64;
        27 symlink(dir: u64, name: Bytes<NAME_BYTES>, target: Bytes<PATH_BYTES>, uid: u32, gid: u32) -> u64;
        28 link(dir: u64, name: Bytes<NAME_BYTES>, node: u64) -> ();
        29 set_times(node: u64, accessed: Option<Time>, modified: Option<Time>) -> ();
        30 set_mode(node: u64, mode: u16) -> ();
        31 set_owner(node: u64, uid: u32, gid: u32, mode: u16) -> ();
        32 remove(dir: u64, name: Bytes<NAME_BYTES>) -> ();
        33 rename(from_dir: u64, from: Bytes<NAME_BYTES>, to_dir: u64, to: Bytes<NAME_BYTES>) -> ();
        34 sync() -> ();
        35 pin(node: u64) -> ();
        36 unpin(node: u64) -> ();
        37 release() -> ();
    }
}
