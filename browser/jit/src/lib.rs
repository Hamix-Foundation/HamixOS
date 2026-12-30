#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
mod assembler;
#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
mod compile;
#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
mod memory;
#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
mod remote;
#[cfg(all(test, target_os = "linux", target_arch = "x86_64"))]
mod tests;

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
pub use remote::{serve, start, start_here};

#[cfg(not(all(target_os = "linux", target_arch = "x86_64")))]
mod none {
    use std::io;
    use std::process::Command;

    pub fn start(_: Command) -> io::Result<()> {
        Err(io::ErrorKind::Unsupported.into())
    }

    pub fn start_here() -> io::Result<()> {
        Err(io::ErrorKind::Unsupported.into())
    }

    pub fn serve(_: &str, _: impl FnOnce() -> io::Result<()>) -> io::Result<()> {
        Err(io::ErrorKind::Unsupported.into())
    }
}

#[cfg(not(all(target_os = "linux", target_arch = "x86_64")))]
pub use none::{serve, start, start_here};
