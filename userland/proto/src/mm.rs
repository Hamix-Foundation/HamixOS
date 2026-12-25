use crate::Cap;

pub const PROT_READ: u8 = 1;
pub const PROT_WRITE: u8 = 2;
pub const PROT_EXEC: u8 = 4;
pub const PROT_ALL: u8 = PROT_READ | PROT_WRITE | PROT_EXEC;
pub const MAX_PAGES_PER_CALL: usize = 1 << 18;

crate::structure! {
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub struct MemoryUsage {
        pub limit: u64,
        pub used: u64,
    }
}

crate::protocol! {
    name "hxmm";
    version (1, 0);
    errors {
        Quota = 1,
        NoMemory = 2,
        BadRange = 3,
        BadProtection = 4,
        Mapped = 5,
        NotMapped = 6,
        NotAttached = 7,
        Attached = 8,
        BadSpace = 9,
    }
    messages {
        16 attach(vspace: Cap) -> ();
        17 map(va: usize, pages: usize, prot: u8) -> ();
        18 unmap(va: usize, pages: usize) -> ();
        19 protect(va: usize, pages: usize, prot: u8) -> ();
        20 usage() -> MemoryUsage;
        21 detach() -> ();
    }
}
