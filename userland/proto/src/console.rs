use crate::{Bytes, Cap};

pub const WRITE_BYTES: usize = 768;
pub const READ_BYTES: usize = 256;

crate::structure! {
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub struct Size {
        pub columns: u16,
        pub rows: u16,
    }
}

crate::protocol! {
    name "hxcon";
    version (1, 3);
    errors {
        NoMemory = 1,
        BadSignal = 2,
    }
    messages {
        16 write(data: Bytes<WRITE_BYTES>) -> ();
        17 read() -> Bytes<READ_BYTES>;
        18 notify(signal: Cap) -> ();
        19 size() -> Size;
        20 terminal() -> Cap;
        21 boot_progress(permille: u16) -> ();
        22 boot_finished() -> ();
        23 boot_handoff() -> ();
    }
}
