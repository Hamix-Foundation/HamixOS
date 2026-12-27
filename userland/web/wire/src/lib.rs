#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

mod fetch;
mod page;
mod url;

pub use fetch::{Destination, Failure, Reply, Request, Response};
pub use page::{Command, Key, Modifiers, Pointer, Report};
pub use url::{Origin, Url, decode_percent, encode_form};

pub const MAX_MESSAGE: usize = 160 << 20;

#[cfg(test)]
mod tests;
