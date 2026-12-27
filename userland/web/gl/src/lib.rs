#![forbid(unsafe_code)]

mod acts;
mod context;
mod ir;
mod lanes;
mod lexer;
mod link;
mod parser;
mod soft;
mod wgsl;

pub use acts::{Act, Area, Blend, Code, Look, Mips, Stream, decode, encode};
pub use context::{Answer, Context, Data, Shown};
pub use soft::Picture;

#[cfg(test)]
mod tests;
