use alloc::vec::Vec;
use core::ptr;
use core::sync::atomic::AtomicPtr;

use hxproto::transport::{BULK_BYTES, Bulk};
use hxproto::vfs::{Error, IO_BYTES, SEEK_CUR};
use hxrt::sync::Mutex;
use hxrt::sys::abi::CPtr;

use crate::errno::Errno;
use crate::state;

const WORTH_A_WINDOW: usize = 16 * 1024;

enum View {
    Expected(usize),
    Open(Bulk),
    Refused,
}

struct Window {
    file: CPtr,
    view: View,
    seekable: Option<bool>,
}

static WINDOWS: AtomicPtr<Mutex<Vec<Window>>> = AtomicPtr::new(ptr::null_mut());

pub enum Position {
    Current,
    At(u64),
}

impl Window {
    fn receive(file: CPtr) -> View {
        let client = state::file(file);
        match Bulk::receive_shared(|index| client.window_page(index)) {
            Ok(bulk) => View::Open(bulk),
            Err(_) => View::Refused,
        }
    }

    fn for_transfer(&mut self, bytes: usize) -> Option<&mut Bulk> {
        if let View::Expected(moved) = &mut self.view {
            *moved = moved.saturating_add(bytes);
            if *moved < WORTH_A_WINDOW {
                return None;
            }
            self.view = Self::receive(self.file);
        }
        match &mut self.view {
            View::Open(bulk) => Some(bulk),
            _ => None,
        }
    }
}

fn slot(windows: &mut Vec<Window>, file: CPtr) -> Option<usize> {
    if let Some(found) = windows.iter().position(|w| w.file == file) {
        return Some(found);
    }
    windows.try_reserve(1).ok()?;
    windows.push(Window {
        file,
        view: View::Expected(0),
        seekable: None,
    });
    Some(windows.len() - 1)
}

pub fn write(file: CPtr, data: &[u8], position: &Position) -> Result<usize, Errno> {
    if data.len() <= IO_BYTES {
        return Ok(0);
    }
    let Ok(windows) = state::lazy(&WINDOWS, Vec::new) else {
        return Ok(0);
    };
    let mut windows = windows.lock();
    let Some(index) = slot(&mut windows, file) else {
        return Ok(0);
    };
    let Some(bulk) = windows[index].for_transfer(data.len()) else {
        return Ok(0);
    };
    let client = state::file(file);
    let mut done = 0;
    while data.len() - done > IO_BYTES {
        let part = &data[done..data.len().min(done + BULK_BYTES)];
        bulk.bytes_mut()[..part.len()].copy_from_slice(part);
        let sent = match position {
            Position::Current => client.write_window(part.len() as u32),
            Position::At(offset) => client.write_window_at(offset + done as u64, part.len() as u32),
        };
        match sent {
            Ok(0) => break,
            Ok(n) => done += (n as usize).min(part.len()),
            Err(Error::Invalid) if done == 0 => {
                windows.swap_remove(index);
                break;
            }
            Err(Error::NoSpace) => break,
            Err(_) if done > 0 => break,
            Err(e) => return Err(e.into()),
        }
    }
    Ok(done)
}

pub fn read(file: CPtr, out: &mut [u8], position: Position) -> Option<Result<usize, Errno>> {
    if out.len() <= IO_BYTES {
        return None;
    }
    let mut windows = state::lazy(&WINDOWS, Vec::new).ok()?.lock();
    let index = slot(&mut windows, file)?;
    let bulk = windows[index].for_transfer(out.len())?;
    let client = state::file(file);
    let mut done = 0;
    while done < out.len() {
        let rest = &mut out[done..];
        let wanted = rest.len().min(BULK_BYTES);
        let got = match position {
            Position::Current => client.read_window(wanted as u32),
            Position::At(offset) => client.read_window_at(offset + done as u64, wanted as u32),
        };
        let got = match got {
            Ok(n) => (n as usize).min(wanted),
            Err(_) if done > 0 => break,
            Err(Error::Invalid) => {
                windows.swap_remove(index);
                return None;
            }
            Err(e) => return Some(Err(e.into())),
        };
        rest[..got].copy_from_slice(&bulk.bytes()[..got]);
        done += got;
        if got < wanted {
            break;
        }
    }
    Some(Ok(done))
}

pub fn is_seekable(file: CPtr) -> bool {
    let known = state::lazy(&WINDOWS, Vec::new).ok().and_then(|windows| {
        let mut windows = windows.lock();
        let index = slot(&mut windows, file)?;
        let window = &mut windows[index];
        Some(
            *window
                .seekable
                .get_or_insert_with(|| state::file(file).seek(0, SEEK_CUR).is_ok()),
        )
    });
    known.unwrap_or(false)
}

pub fn forget(file: CPtr) {
    if let Some(windows) = state::created(&WINDOWS) {
        windows.lock().retain(|w| w.file != file);
    }
}

pub(crate) fn is_quiet() -> bool {
    state::created(&WINDOWS).is_none_or(Mutex::is_free)
}

pub(crate) fn forget_all() {
    if let Some(windows) = state::created(&WINDOWS) {
        windows.lock().clear();
    }
}
