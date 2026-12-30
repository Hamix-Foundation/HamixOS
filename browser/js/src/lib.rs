#![forbid(unsafe_code)]

mod ast;
mod big;
mod builtins;
mod code;
mod compiler;
pub mod heap;
pub mod jit;
mod lexer;
mod module;
mod number;
mod parser;
mod regex;
#[cfg(test)]
mod tests;
mod value;
mod vm;

pub use value::{Obj, Str, Units, Value};
pub use vm::{Call, Fault, Host, Native, Outcome, Vm};
