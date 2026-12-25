#![no_std]

mod layout;
mod psf;
mod truetype;

pub use layout::{Layout, MIN_COLUMNS, MIN_ROWS};
pub use psf::{FontError, Psf};
pub use truetype::{Outline, TrueType, TrueTypeError};

pub const TERMINUS: [&[u8]; 5] = [
    include_bytes!("../fonts/terminus-8x16.psf"),
    include_bytes!("../fonts/terminus-10x20.psf"),
    include_bytes!("../fonts/terminus-12x24.psf"),
    include_bytes!("../fonts/terminus-14x28.psf"),
    include_bytes!("../fonts/terminus-16x32.psf"),
];
