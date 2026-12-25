use alloc::format;
use alloc::string::String;
use alloc::sync::Arc;
use alloc::vec::Vec;

use hxproto::vfs::{self, IO_BYTES, PTY_DIRECTORY, PTY_MASTER};
use hxrt::ipc::{Endpoint, Notification};
use hxrt::sync::Mutex;
use nook_ui::app::vfs_root;

use crate::error::TerminalError;

#[derive(Default)]
pub struct Output {
    pub bytes: Vec<u8>,
    pub closed: bool,
}

pub struct Pty {
    pub master: vfs::Client,
    pub slave: vfs::Client,
    pub name: String,
}

pub fn open_pty() -> Result<Pty, TerminalError> {
    let root = vfs_root().ok_or(TerminalError::NoService)?;
    let master = root.open_path(PTY_MASTER, vfs::READ | vfs::WRITE, 0)?;
    let name = format!("{PTY_DIRECTORY}/{}", master.terminal_number()?);
    let slave = root.open_path(&name, vfs::READ | vfs::WRITE, 0)?;
    Ok(Pty { master, slave, name })
}

pub fn start_reader(master: Endpoint, output: Arc<Mutex<Output>>, waker: Notification) -> bool {
    hxrt::thread::spawn(move || {
        let master = vfs::Client::adopt(master);
        loop {
            let chunk = master.read(IO_BYTES as u32);
            let mut out = output.lock();
            match chunk {
                Ok(data) if !data.as_slice().is_empty() => out.bytes.extend_from_slice(data.as_slice()),
                _ => out.closed = true,
            }
            let closed = out.closed;
            drop(out);
            waker.signal();
            if closed {
                return;
            }
        }
    })
    .is_ok()
}
