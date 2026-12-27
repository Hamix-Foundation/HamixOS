#![forbid(unsafe_code)]

mod cache;
mod cookies;
mod http;
mod names;
mod policy;
mod pool;
mod preflight;
mod service;
mod stream;
mod strict;

pub use pool::serve;
pub use service::Fetcher;

pub use hxweb_wire::USER_AGENT;
