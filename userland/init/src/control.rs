use alloc::vec::Vec;

use hxproto::init::{CONTROL_SOCKET, REQUEST_BYTES};
use hxproto::vfs::{self, Client, Error, IO_BYTES, READY_READ};
use hxproto::{Bytes, Cap};
use hxrt::ipc::Notification;
use hxrt::time::NANOS_PER_SECOND;

const PRIVATE: u16 = 0o600;
const BACKLOG: u32 = 8;
const CONNECTIONS: usize = 8;
const PATIENCE: u64 = 5 * NANOS_PER_SECOND;

struct Connection {
    stream: Client,
    request: Vec<u8>,
    deadline: u64,
}

enum Progress {
    Pending,
    Complete,
    Broken,
}

pub struct Control {
    listener: Client,
    signal: Notification,
    connections: Vec<Connection>,
}

fn watch(file: &Client, signal: Notification) -> bool {
    file.poll(READY_READ, Some(Cap::Slot(signal.0)))
        .is_ok_and(|ready| ready == 0)
}

impl Connection {
    fn receive(&mut self) -> Progress {
        loop {
            match self.stream.read_now(REQUEST_BYTES as u32) {
                Ok(data) if data.as_slice().is_empty() => return Progress::Broken,
                Ok(data) => self.request.extend_from_slice(data.as_slice()),
                Err(Error::WouldBlock) => return Progress::Pending,
                Err(_) => return Progress::Broken,
            }
            if self.request.contains(&b'\n') {
                return Progress::Complete;
            }
            if self.request.len() > REQUEST_BYTES {
                return Progress::Broken;
            }
        }
    }

    fn line(&self) -> &str {
        let end = self
            .request
            .iter()
            .position(|&b| b == b'\n')
            .unwrap_or(self.request.len());
        core::str::from_utf8(&self.request[..end]).unwrap_or("")
    }

    fn answer(self, text: &str) {
        for part in text.as_bytes().chunks(IO_BYTES) {
            let sent = Bytes::from_slice(part).map(|data| self.stream.write_now(data));
            if !matches!(sent, Some(Ok(n)) if n as usize == part.len()) {
                break;
            }
        }
        let _ = self.stream.release();
    }
}

impl Control {
    pub fn open(root: &Client, signal: Notification) -> Result<Self, Error> {
        let path = vfs::path(CONTROL_SOCKET)?;
        let _ = root.remove(path, false);
        let listener = root.open_socket()?;
        root.bind_socket(Cap::Slot(listener.endpoint().0), path, PRIVATE)?;
        listener.listen(BACKLOG)?;
        Ok(Self {
            listener,
            signal,
            connections: Vec::new(),
        })
    }

    pub fn deadline(&self) -> Option<u64> {
        self.connections.iter().map(|c| c.deadline).min()
    }

    fn accept(&mut self, now: u64) {
        while self.connections.len() < CONNECTIONS {
            match self.listener.accept_connection(false) {
                Ok(stream) => self.connections.push(Connection {
                    stream,
                    request: Vec::new(),
                    deadline: now.saturating_add(PATIENCE),
                }),
                Err(_) if watch(&self.listener, self.signal) => return,
                Err(Error::WouldBlock) => {}
                Err(_) => return,
            }
        }
    }

    pub fn serve(&mut self, now: u64, mut answer: impl FnMut(&str) -> alloc::string::String) {
        self.accept(now);
        let mut waiting = Vec::new();
        for mut connection in core::mem::take(&mut self.connections) {
            let mut progress = connection.receive();
            if matches!(progress, Progress::Pending) && !watch(&connection.stream, self.signal) {
                progress = connection.receive();
            }
            match progress {
                Progress::Complete => {
                    let text = answer(connection.line());
                    connection.answer(&text);
                }
                Progress::Pending if connection.deadline > now => waiting.push(connection),
                Progress::Pending | Progress::Broken => {
                    let _ = connection.stream.release();
                }
            }
        }
        self.connections = waiting;
    }
}
