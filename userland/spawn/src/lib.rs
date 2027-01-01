#![no_std]

extern crate alloc;

mod loader;
mod prepared;
mod process;

pub use loader::{INTERPRETER, LoadError, Source, needs_interpreter};
pub use prepared::Prepared;
pub use process::{
    Child, GROWING_MEMORY_BITS, Memory, NameGrant, Parent, Program, Resume, SERVER_MEMORY_BITS, SpawnError, Twin,
    prepare_twin, spawn,
};
