#[cfg(target_os = "linux")]
use std::ffi::c_int;
use std::io::{self, BufReader, Read, Write};
use std::os::fd::AsFd;
#[cfg(target_os = "linux")]
use std::os::fd::AsRawFd;
use std::sync::mpsc::Receiver;

use hxweb_wire::MAX_MESSAGE;

#[cfg(target_os = "linux")]
pub fn widen(pipe: &impl AsFd) {
    const F_SETPIPE_SZ: c_int = 1031;
    const WIDE: c_int = 1 << 20;
    unsafe extern "C" {
        fn fcntl(descriptor: c_int, command: c_int, ...) -> c_int;
    }
    unsafe { fcntl(pipe.as_fd().as_raw_fd(), F_SETPIPE_SZ, WIDE) };
}

#[cfg(not(target_os = "linux"))]
pub const fn widen(_: &impl AsFd) {}

pub fn read_frame(source: &mut impl Read) -> io::Result<Vec<u8>> {
    let mut length = [0; 4];
    source.read_exact(&mut length)?;
    let length = u32::from_le_bytes(length) as usize;
    if length > MAX_MESSAGE {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let mut bytes = Vec::new();
    match source.take(length as u64).read_to_end(&mut bytes)? == length {
        true => Ok(bytes),
        false => Err(io::ErrorKind::UnexpectedEof.into()),
    }
}

pub fn write_frame(target: &mut impl Write, bytes: &[u8]) -> io::Result<()> {
    target.write_all(&(bytes.len() as u32).to_le_bytes())?;
    target.write_all(bytes)?;
    target.flush()
}

pub fn read_all<T>(source: impl Read, decode: fn(&[u8]) -> Option<T>, mut take: impl FnMut(T) -> bool) {
    let mut source = BufReader::new(source);
    while let Some(message) = read_frame(&mut source).ok().and_then(|bytes| decode(&bytes)) {
        if !take(message) {
            return;
        }
    }
}

pub fn write_all<T>(mut target: impl Write, messages: &Receiver<T>, encode: fn(&T) -> Vec<u8>) {
    while let Ok(message) = messages.recv() {
        if write_frame(&mut target, &encode(&message)).is_err() {
            return;
        }
    }
}
