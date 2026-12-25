pub use crate::memory::{allocate_data, allocate_image};
pub use crate::screen::{clear_screen, read_key, set_attribute, set_cursor, show_cursor, stall, write_str};

pub const PAGE: usize = 4096;

pub fn pages_for(bytes: usize) -> usize {
    bytes.div_ceil(PAGE)
}
