use crate::Bytes;

pub const SERVICE: &str = "/svc/gpu-info";
pub const NAME_BYTES: usize = 64;

crate::protocol! {
    name "hxgpuinfo";
    version (1, 0);
    errors {
        NotFound = 1,
        Unsupported = 2,
    }
    messages {
        16 count() -> u8;
        17 name(index: u8) -> Bytes<NAME_BYTES>;
        18 load(index: u8) -> u16;
    }
}
