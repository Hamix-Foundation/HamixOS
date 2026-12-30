use std::ffi::{c_int, c_void};
use std::io;
use std::os::fd::{AsFd, AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::os::unix::net::UnixStream;

use system::{CLOSE_ON_EXEC, Count, Length, NO_SIGNAL, SOL_SOCKET, size_from};

#[cfg(target_os = "linux")]
mod system {
    use std::ffi::c_int;

    pub type Count = usize;
    pub type Length = usize;
    pub const SOL_SOCKET: c_int = 1;
    pub const NO_SIGNAL: c_int = 0x4000;
    pub const CLOSE_ON_EXEC: c_int = 0x4000_0000;

    pub const fn size_from(length: Length) -> usize {
        length
    }
}

#[cfg(not(target_os = "linux"))]
mod system {
    use std::ffi::c_int;

    pub type Count = c_int;
    pub type Length = u32;
    pub const SOL_SOCKET: c_int = 0xffff;
    pub const NO_SIGNAL: c_int = 0x2_0000;
    pub const CLOSE_ON_EXEC: c_int = 0x4_0000;

    pub const fn size_from(length: Length) -> usize {
        length as usize
    }
}

const SCM_RIGHTS: c_int = 1;
const CONTROL_WORDS: usize = 32;
const WORD: usize = size_of::<u64>();
const DATA: usize = size_of::<Header>().next_multiple_of(WORD);

#[repr(C)]
struct Piece {
    base: *const c_void,
    length: usize,
}

#[repr(C)]
struct Message {
    name: *const c_void,
    name_length: u32,
    pieces: *const Piece,
    piece_count: Count,
    control: *const u64,
    control_length: Length,
    flags: c_int,
}

#[repr(C)]
struct Room {
    base: *mut c_void,
    length: usize,
}

#[repr(C)]
struct Incoming {
    name: *const c_void,
    name_length: u32,
    pieces: *const Room,
    piece_count: Count,
    control: *mut u64,
    control_length: Length,
    flags: c_int,
}

#[repr(C)]
struct Header {
    length: Length,
    level: c_int,
    kind: c_int,
}

unsafe extern "C" {
    fn recvmsg(socket: c_int, message: *mut Incoming, flags: c_int) -> isize;
    fn sendmsg(socket: c_int, message: *const Message, flags: c_int) -> isize;
}

pub fn send_with_descriptor(socket: &UnixStream, bytes: &[u8], descriptor: &impl AsFd) -> io::Result<usize> {
    let piece = Piece {
        base: bytes.as_ptr().cast(),
        length: bytes.len(),
    };
    let header = Header {
        length: (DATA + size_of::<RawFd>()) as Length,
        level: SOL_SOCKET,
        kind: SCM_RIGHTS,
    };
    let mut control = [0u64; (DATA + WORD) / WORD];
    let start = control.as_mut_ptr().cast::<u8>();
    unsafe {
        start.cast::<Header>().write(header);
        start.add(DATA).cast::<RawFd>().write(descriptor.as_fd().as_raw_fd());
    }
    let message = Message {
        name: std::ptr::null(),
        name_length: 0,
        pieces: &raw const piece,
        piece_count: 1,
        control: control.as_ptr(),
        control_length: size_of_val(&control) as Length,
        flags: 0,
    };
    let sent = unsafe { sendmsg(socket.as_raw_fd(), &raw const message, NO_SIGNAL) };
    usize::try_from(sent).map_err(|_| io::Error::last_os_error())
}

fn descriptors_in(control: &[u64]) -> Vec<OwnedFd> {
    let whole = size_of_val(control);
    let start = control.as_ptr().cast::<u8>();
    let mut found = Vec::new();
    let mut at = 0;
    while at + DATA <= whole {
        let header = unsafe { start.add(at).cast::<Header>().read() };
        let length = size_from(header.length);
        if length < DATA || length > whole - at {
            break;
        }
        if (header.level, header.kind) == (SOL_SOCKET, SCM_RIGHTS) {
            for index in 0..(length - DATA) / size_of::<RawFd>() {
                let raw = unsafe { start.add(at + DATA).cast::<RawFd>().add(index).read() };
                found.push(unsafe { OwnedFd::from_raw_fd(raw) });
            }
        }
        at += length.next_multiple_of(WORD);
    }
    found
}

pub fn receive(socket: &UnixStream, bytes: &mut [u8]) -> io::Result<(usize, Vec<OwnedFd>)> {
    let room = Room {
        base: bytes.as_mut_ptr().cast(),
        length: bytes.len(),
    };
    let mut control = [0u64; CONTROL_WORDS];
    let mut message = Incoming {
        name: std::ptr::null(),
        name_length: 0,
        pieces: &raw const room,
        piece_count: 1,
        control: control.as_mut_ptr(),
        control_length: size_of_val(&control) as Length,
        flags: 0,
    };
    let count = unsafe { recvmsg(socket.as_raw_fd(), &raw mut message, CLOSE_ON_EXEC) };
    let count = usize::try_from(count).map_err(|_| io::Error::last_os_error())?;
    let filled = size_from(message.control_length).div_ceil(WORD);
    Ok((count, descriptors_in(&control[..filled.min(CONTROL_WORDS)])))
}
