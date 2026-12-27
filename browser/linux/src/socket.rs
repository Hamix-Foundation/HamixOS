use std::ffi::{c_int, c_void};
use std::io;
use std::os::fd::{AsFd, AsRawFd};
use std::os::unix::net::UnixStream;

const SOL_SOCKET: c_int = 1;
const SCM_RIGHTS: c_int = 1;
const NO_SIGNAL: c_int = 0x4000;

#[repr(C)]
struct Piece {
    base: *const c_void,
    length: usize,
}

#[repr(C)]
struct Control {
    length: usize,
    level: c_int,
    kind: c_int,
    descriptor: c_int,
    padding: c_int,
}

#[repr(C)]
struct Message {
    name: *const c_void,
    name_length: u32,
    pieces: *const Piece,
    piece_count: usize,
    control: *const Control,
    control_length: usize,
    flags: c_int,
}

unsafe extern "C" {
    fn sendmsg(socket: c_int, message: *const Message, flags: c_int) -> isize;
}

pub fn send_with_descriptor(socket: &UnixStream, bytes: &[u8], descriptor: &impl AsFd) -> io::Result<usize> {
    let piece = Piece {
        base: bytes.as_ptr().cast(),
        length: bytes.len(),
    };
    let control = Control {
        length: std::mem::offset_of!(Control, padding),
        level: SOL_SOCKET,
        kind: SCM_RIGHTS,
        descriptor: descriptor.as_fd().as_raw_fd(),
        padding: 0,
    };
    let message = Message {
        name: std::ptr::null(),
        name_length: 0,
        pieces: &raw const piece,
        piece_count: 1,
        control: &raw const control,
        control_length: size_of::<Control>(),
        flags: 0,
    };
    let sent = unsafe { sendmsg(socket.as_raw_fd(), &raw const message, NO_SIGNAL) };
    usize::try_from(sent).map_err(|_| io::Error::last_os_error())
}
