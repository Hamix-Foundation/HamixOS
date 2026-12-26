#![no_std]

pub mod bootinfo;
pub mod error;
pub mod invocation;
pub mod message;
pub mod object;
pub mod snapshot;
pub mod syscall;
pub mod trace;

pub use bootinfo::{BootInfo, SlotRegion, UntypedDesc};
pub use error::Error;
pub use invocation::Label;
pub use message::{IpcBuffer, MessageInfo, Rights};
pub use object::{CapKind, ObjectType};
pub use syscall::Syscall;

pub const VERSION_MAJOR: usize = 2;
pub const VERSION_MINOR: usize = 22;
pub const VERSION: usize = VERSION_MAJOR << 16 | VERSION_MINOR;

pub const fn compatible(provided: usize) -> bool {
    provided >> 16 == VERSION_MAJOR && provided >= VERSION
}

pub type CPtr = usize;
pub type Word = usize;
