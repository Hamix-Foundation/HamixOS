use crate::{Bytes, Cap};

crate::structure! {
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub struct Entry {
        pub name: Bytes<PATH_BYTES>,
        pub size: u64,
        pub mode: u32,
        pub uid: u32,
        pub gid: u32,
    }
}

pub const PATH_BYTES: usize = 64;
pub type Path = Bytes<PATH_BYTES>;
pub const CHUNK_BYTES: usize = 768;
pub const MODE_TYPE_MASK: u32 = 0o170000;
pub const MODE_DIRECTORY: u32 = 0o040000;
pub const MODE_REGULAR: u32 = 0o100000;
pub const MODE_SYMLINK: u32 = 0o120000;

crate::protocol! {
    name "hxinitrd";
    version (3, 0);
    errors {
        NotFound = 1,
        BadOffset = 2,
        NoWindow = 3,
    }
    messages {
        16 size(path: Bytes<PATH_BYTES>) -> u64;
        17 read(path: Bytes<PATH_BYTES>, offset: u64) -> Bytes<CHUNK_BYTES>;
        18 list(index: u64) -> Option<Entry>;
        19 window_page(index: u8) -> Cap;
        20 read_window(path: Bytes<PATH_BYTES>, offset: u64) -> u32;
    }
}
