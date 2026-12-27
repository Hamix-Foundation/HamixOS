#[cfg(target_os = "linux")]
mod filter;

#[cfg(target_os = "linux")]
pub use filter::{Calls, Files, confine, hide_files, limit_memory, yield_memory_first};

#[cfg(all(test, target_os = "linux"))]
mod tests;
