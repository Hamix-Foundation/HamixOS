use std::io;

#[cfg(target_os = "linux")]
pub fn hide_files() -> io::Result<()> {
    hxweb_sandbox::hide_files(hxweb_sandbox::Files::Drivers)
}

#[cfg(target_os = "linux")]
pub fn confine() -> io::Result<()> {
    hxweb_sandbox::confine(hxweb_sandbox::Calls::Helper)
}

#[cfg(not(target_os = "linux"))]
pub const fn hide_files() -> io::Result<()> {
    Ok(())
}

#[cfg(not(target_os = "linux"))]
pub fn confine() -> io::Result<()> {
    hxposix::confine::pledge("stdio audio").map_err(|e| io::Error::from_raw_os_error(e.0))
}
