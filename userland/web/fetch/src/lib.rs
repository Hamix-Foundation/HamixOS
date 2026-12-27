#![forbid(unsafe_code)]

mod cache;
mod cookies;
mod http;
mod policy;
mod service;
mod stream;

pub use service::Fetcher;

pub const USER_AGENT: &str = concat!(
    "Mozilla/5.0 (X11; HamixOS) NookBrowser/",
    env!("CARGO_PKG_VERSION"),
    " (HamixOS)"
);
