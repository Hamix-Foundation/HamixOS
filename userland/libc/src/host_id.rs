use core::ffi::c_long;

use crate::system::host_name;

const PRIME: u32 = 0x0100_0193;
const BASIS: u32 = 0x811c_9dc5;

#[unsafe(no_mangle)]
pub extern "C" fn gethostid() -> c_long {
    let hash = |hash: u32, b: u8| (hash ^ u32::from(b)).wrapping_mul(PRIME);
    c_long::from(host_name().bytes().fold(BASIS, hash))
}
