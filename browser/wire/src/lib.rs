#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

mod fetch;
mod film;
mod page;
mod referrer;
mod url;

pub use fetch::{Credentials, Destination, Failure, Reply, Request, Response};
pub use film::{Hardware, Notice, Order, Pace, UNKNOWN_LENGTH};
pub use page::{Allowed, Command, Drawn, Key, MAX_PICKED_BYTES, Modifiers, PickedFile, Pointer, Report};
pub use referrer::Referrer;
pub use url::{OPAQUE_PAGE, Origin, Url, decode_percent, encode_form};

#[cfg(target_arch = "aarch64")]
macro_rules! machine {
    () => {
        "aarch64"
    };
}
#[cfg(not(target_arch = "aarch64"))]
macro_rules! machine {
    () => {
        "x86_64"
    };
}

pub const USER_AGENT: &str = concat!(
    "Mozilla/5.0 (X11; HamixOS ",
    machine!(),
    ") AppleWebKit/537.36 (KHTML, like Gecko) Chrome/138.0.0.0 Safari/537.36 NookBrowser/",
    env!("CARGO_PKG_VERSION")
);
pub const MAX_MESSAGE: usize = 160 << 20;

#[cfg(test)]
mod tests;
