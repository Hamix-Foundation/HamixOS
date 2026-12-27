use alloc::collections::VecDeque;
use alloc::string::String;
use alloc::sync::Arc;
use alloc::vec::Vec;

use hxproto::vfs::{self, IO_BYTES};
use hxrt::ipc::Notification;
use hxrt::sync::Mutex;
use hxweb_wire::{Command, MAX_MESSAGE, Pointer, Report};
use nook_ui::app::vfs_root;
use nook_ui::session::{Child, Launch, Session};

use crate::error::BrowserError;

const PROGRAM: &str = "/usr/libexec/nook-web";
const HEADER: usize = 4;
const MAX_QUEUED: usize = 4096;

#[derive(Default)]
struct Incoming {
    reports: Vec<Report>,
    closed: bool,
}

#[derive(Default)]
struct Outgoing {
    commands: VecDeque<Command>,
    closed: bool,
}

pub struct Engine {
    incoming: Arc<Mutex<Incoming>>,
    outgoing: Arc<Mutex<Outgoing>>,
    ready: Notification,
    pub pid: u64,
}

struct Frames {
    stream: vfs::Client,
    bytes: Vec<u8>,
    start: usize,
}

impl Frames {
    fn fill(&mut self, wanted: usize) -> bool {
        if self.start > 0 && self.bytes.len() < self.start + wanted {
            self.bytes.drain(..self.start);
            self.start = 0;
        }
        while self.bytes.len() < self.start + wanted {
            match self.stream.read(IO_BYTES as u32) {
                Ok(data) if !data.as_slice().is_empty() => self.bytes.extend_from_slice(data.as_slice()),
                _ => return false,
            }
        }
        true
    }

    fn next(&mut self) -> Option<Report> {
        if !self.fill(HEADER) {
            return None;
        }
        let header = self.bytes[self.start..self.start + HEADER].try_into().ok()?;
        let length = u32::from_le_bytes(header) as usize;
        if length > MAX_MESSAGE || !self.fill(HEADER + length) {
            return None;
        }
        let body = self.start + HEADER;
        let report = Report::decode(&self.bytes[body..body + length]);
        self.start = body + length;
        if self.start == self.bytes.len() {
            self.bytes = Vec::new();
            self.start = 0;
        }
        report
    }
}

fn receive(stream: vfs::Client, incoming: &Mutex<Incoming>, waker: Notification) {
    let mut frames = Frames {
        stream,
        bytes: Vec::new(),
        start: 0,
    };
    loop {
        let report = frames.next();
        let mut queue = incoming.lock();
        queue.closed = report.is_none();
        queue.reports.extend(report);
        let closed = queue.closed;
        drop(queue);
        waker.signal();
        if closed {
            let _ = frames.stream.release();
            return;
        }
    }
}

fn transmit(stream: vfs::Client, outgoing: &Mutex<Outgoing>, ready: Notification) {
    loop {
        let (commands, closed) = {
            let mut queue = outgoing.lock();
            (core::mem::take(&mut queue.commands), queue.closed)
        };
        for command in &commands {
            let body = command.encode();
            let mut frame = Vec::with_capacity(HEADER + body.len());
            frame.extend_from_slice(&(body.len() as u32).to_le_bytes());
            frame.extend_from_slice(&body);
            if stream.write_all(&frame).is_err() {
                outgoing.lock().closed = true;
                break;
            }
        }
        if closed {
            let _ = stream.release();
            return;
        }
        if commands.is_empty() {
            ready.wait();
        }
    }
}

impl Engine {
    pub fn start(session: &Session, waker: Notification) -> Result<(Self, Child), BrowserError> {
        let root = vfs_root().ok_or(BrowserError::NoService)?;
        let (command_end, commands) = root.open_pipe()?;
        let (reports, report_end) = root.open_pipe()?;
        let argv = [String::from("nook-web")];
        let environment = session.environment(&[]);
        let launch = Launch {
            path: PROGRAM,
            argv: &argv,
            environment: &environment,
            directory: None,
            stdio: [Some(command_end.endpoint().0), Some(report_end.endpoint().0), None],
        };
        let spawned = session.spawn(&launch);
        let mut child = match spawned {
            Ok(child) => child,
            Err(e) => {
                let _ = command_end.release();
                let _ = report_end.release();
                return Err(BrowserError::Spawn(e));
            }
        };
        child.lend(command_end);
        child.lend(report_end);
        let no_memory = |_| BrowserError::NoMemory;
        let incoming = Arc::new(Mutex::new(Incoming::default()).map_err(no_memory)?);
        let outgoing = Arc::new(Mutex::new(Outgoing::default()).map_err(no_memory)?);
        let ready = Notification::new().map_err(no_memory)?;
        let (filled, drained) = (incoming.clone(), outgoing.clone());
        hxrt::thread::spawn(move || receive(reports, &filled, waker)).map_err(no_memory)?;
        hxrt::thread::spawn(move || transmit(commands, &drained, ready)).map_err(no_memory)?;
        let engine = Self {
            incoming,
            outgoing,
            ready,
            pid: child.pid,
        };
        Ok((engine, child))
    }

    pub fn send(&self, command: Command) {
        let is_move = |c: &Command| {
            matches!(
                c,
                Command::Pointer {
                    action: Pointer::Move,
                    ..
                }
            )
        };
        let mut queue = self.outgoing.lock();
        if queue.closed || queue.commands.len() >= MAX_QUEUED {
            return;
        }
        let replaces = queue.commands.back().is_some_and(|last| {
            is_move(last) && is_move(&command)
                || matches!((last, &command), (Command::Scrolled { .. }, Command::Scrolled { .. }))
        });
        if replaces {
            queue.commands.pop_back();
        }
        queue.commands.push_back(command);
        drop(queue);
        self.ready.signal();
    }

    pub fn take_reports(&self) -> (Vec<Report>, bool) {
        let mut queue = self.incoming.lock();
        (core::mem::take(&mut queue.reports), queue.closed)
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        self.outgoing.lock().closed = true;
        self.ready.signal();
    }
}
