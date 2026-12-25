#![no_std]
#![no_builtins]

mod bulk;
mod chunk;
#[cfg(target_os = "hamixos")]
mod export;
mod scan;
mod wide_copy;

pub use bulk::{compare, copy, equal, fill};
#[cfg(target_arch = "aarch64")]
pub use chunk::Neon as Native;
#[cfg(target_arch = "x86_64")]
pub use chunk::Sse2 as Native;
#[cfg(target_arch = "riscv64")]
pub use chunk::Word as Native;
pub use chunk::{Chunk, Word};
pub use scan::{compare_text, find_byte, find_byte_or_end, find_last_byte, text_length};
pub use wide_copy::select;
