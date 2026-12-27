use std::ffi::{c_int, c_void};
use std::io;
use std::os::fd::{AsFd, AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::os::unix::net::UnixStream;

const SOL_SOCKET: c_int = 1;
const SCM_RIGHTS: c_int = 1;
const NO_SIGNAL: c_int = 0x4000;
const CLOSE_ON_EXEC: c_int = 0x4000_0000;
const CONTROL_WORDS: usize = 32;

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
    piece_count: usize,
    control: *mut u64,
    control_length: usize,
    flags: c_int,
}

#[repr(C)]
struct Header {
    length: usize,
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

fn descriptors_in(control: &[u64]) -> Vec<OwnedFd> {
    let head = size_of::<Header>();
    let bytes: Vec<u8> = control.iter().flat_map(|w| w.to_ne_bytes()).collect();
    let mut found = Vec::new();
    let mut at = 0;
    while let Some(header) = bytes.get(at..at + head) {
        let word = |from: usize| c_int::from_ne_bytes(header[from..from + 4].try_into().unwrap_or_default());
        let length = usize::from_ne_bytes(header[..size_of::<usize>()].try_into().unwrap_or_default());
        let Some(data) = bytes.get(at + head..at + length.max(head)).filter(|_| length >= head) else {
            break;
        };
        if word(size_of::<usize>()) == SOL_SOCKET && word(size_of::<usize>() + 4) == SCM_RIGHTS {
            for raw in data.as_chunks::<4>().0 {
                let raw = RawFd::from_ne_bytes(*raw);
                found.push(unsafe { OwnedFd::from_raw_fd(raw) });
            }
        }
        at += length.next_multiple_of(size_of::<usize>());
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
        control_length: size_of_val(&control),
        flags: 0,
    };
    let count = unsafe { recvmsg(socket.as_raw_fd(), &raw mut message, CLOSE_ON_EXEC) };
    let count = usize::try_from(count).map_err(|_| io::Error::last_os_error())?;
    let filled = message.control_length / size_of::<u64>();
    Ok((count, descriptors_in(&control[..filled.min(CONTROL_WORDS)])))
}
