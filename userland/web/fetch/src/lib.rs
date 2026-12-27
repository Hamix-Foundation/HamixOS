#![forbid(unsafe_code)]

mod cache;
mod cookies;
mod http;
mod policy;
mod preflight;
mod service;
mod stream;

pub use service::Fetcher;

pub use hxweb_wire::USER_AGENT;
