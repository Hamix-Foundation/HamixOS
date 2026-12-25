use alloc::collections::VecDeque;
use alloc::rc::Rc;
use alloc::vec::Vec;
use core::cell::RefCell;

use hxproto::proc::{self, signal::SIGWINCH};
use hxproto::vfs::{Error, IO_BYTES, ONLCR, OPOST, READY_ERROR, READY_HANGUP, READY_READ, READY_WRITE, Termios, msg};
use hxproto::waiters::Waiters;
use hxproto::watchers::{Watcher, Watchers};
use hxproto::{Bytes, Caller, Deferred};
use hxrt::ipc::Endpoint;
use hxrt::sys::abi::CPtr;
use hxtty::Discipline;

use crate::fs::Owner;
use crate::hangup::Hangups;
use crate::pipe::Wait;
use crate::share::has_share;

pub const PTY_LIMIT: usize = 64;
const INPUT_ROOM: usize = IO_BYTES;
const OUTPUT_LIMIT: usize = 16 * 1024;
const DEFAULT_SIZE: (u16, u16) = (24, 80);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Master,
    Slave,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PtyEnd {
    pub index: usize,
    pub side: Side,
}

pub type Registry = Rc<RefCell<[Option<Owner>; PTY_LIMIT]>>;

struct Session {
    cap: CPtr,
    signaler: proc::Client,
}

struct Pty {
    tty: Discipline,
    output: VecDeque<u8>,
    master_readers: Waiters<(Deferred, usize)>,
    slave_writers: Waiters<(Deferred, Vec<u8>)>,
    master_open: bool,
    slaves: usize,
    slave_seen: bool,
    size: (u16, u16),
    session: Option<Session>,
    foreground: u64,
    master_watchers: Watchers,
    slave_watchers: Watchers,
}

fn processed(attributes: Termios, data: &[u8]) -> Vec<u8> {
    let translate = attributes.oflag & (OPOST | ONLCR) == OPOST | ONLCR;
    let mut out = Vec::with_capacity(data.len() + data.len() / 8);
    for &b in data {
        if translate && b == b'\n' {
            out.push(b'\r');
        }
        out.push(b);
    }
    out
}

impl Pty {
    fn new() -> Self {
        Self {
            tty: Discipline::new(),
            output: VecDeque::new(),
            master_readers: Waiters::new(),
            slave_writers: Waiters::new(),
            master_open: true,
            slaves: 0,
            slave_seen: false,
            size: DEFAULT_SIZE,
            session: None,
            foreground: 0,
            master_watchers: Watchers::new(),
            slave_watchers: Watchers::new(),
        }
    }

    fn slave_gone(&self) -> bool {
        self.slave_seen && self.slaves == 0
    }

    fn emit(&mut self, bytes: &[u8]) {
        let shown = processed(self.tty.attributes(), bytes);
        self.output.extend(shown);
    }

    fn take_output(&mut self, count: usize) -> Bytes<IO_BYTES> {
        let n = count.min(IO_BYTES).min(self.output.len());
        let chunk: Vec<u8> = self.output.drain(..n).collect();
        Bytes::from_slice(&chunk).unwrap_or_default()
    }

    fn pump(&mut self) {
        loop {
            let mut progressed = false;
            if let Some(&(_, count)) = self.master_readers.front()
                && (!self.output.is_empty() || self.slave_gone())
                && let Some((reader, _)) = self.master_readers.pop_front()
            {
                let data = self.take_output(count);
                reader.reply::<msg::read>(Ok(data));
                progressed = true;
            }
            if let Some((_, data)) = self.slave_writers.front()
                && self.output.len() + data.len() <= OUTPUT_LIMIT
                && let Some((writer, data)) = self.slave_writers.pop_front()
            {
                let written = data.len();
                self.output.extend(data);
                writer.reply::<msg::write>(Ok(written as u32));
                progressed = true;
            }
            while self.tty.deliver() {
                progressed = true;
            }
            if !progressed {
                break;
            }
        }
        if !self.output.is_empty() || self.slave_gone() {
            self.master_watchers.wake_all();
        }
        if self.tty.readable() || !self.master_open {
            self.slave_watchers.wake_all();
        }
    }

    fn signal(&self, number: u8) {
        if let Some(session) = &self.session
            && self.foreground != 0
        {
            let _ = session.signaler.signal_group(self.foreground, number);
        }
    }

    fn type_in(&mut self, data: &[u8]) {
        let mut echoed = Vec::new();
        for &b in data {
            let job = (self.session.is_some() && self.foreground != 0)
                .then(|| self.tty.signal_for(b))
                .flatten();
            match job {
                Some(number) => {
                    self.tty
                        .flush_input(&mut |e| echoed.extend_from_slice(e), hxtty::shown_for(number));
                    self.signal(number);
                }
                None => self.tty.feed(b, &mut |e| echoed.extend_from_slice(e)),
            }
        }
        self.emit(&echoed);
    }
}

pub struct Ptys {
    pairs: Vec<Option<Pty>>,
    registry: Registry,
    hangups: Option<Hangups>,
}

impl Ptys {
    pub fn new(registry: Registry) -> Self {
        Self {
            pairs: (0..PTY_LIMIT).map(|_| None).collect(),
            registry,
            hangups: Hangups::start(),
        }
    }

    fn pty(&mut self, index: usize) -> Result<&mut Pty, Error> {
        self.pairs
            .get_mut(index)
            .and_then(Option::as_mut)
            .ok_or(Error::BadHandle)
    }

    fn live(&self, index: usize) -> Option<&Pty> {
        self.pairs.get(index).and_then(Option::as_ref)
    }

    pub fn create(&mut self, owner: Owner) -> Result<PtyEnd, Error> {
        let holders = self
            .registry
            .borrow()
            .iter()
            .flatten()
            .map(|o| o.uid)
            .collect::<Vec<_>>();
        if !has_share(holders.into_iter(), owner.uid, PTY_LIMIT) {
            return Err(Error::NoSpace);
        }
        let index = self.pairs.iter().position(Option::is_none).ok_or(Error::NoSpace)?;
        self.pairs[index] = Some(Pty::new());
        self.registry.borrow_mut()[index] = Some(owner);
        Ok(PtyEnd {
            index,
            side: Side::Master,
        })
    }

    pub fn open_slave(&mut self, index: usize) -> Result<PtyEnd, Error> {
        let pty = self.pty(index).map_err(|_| Error::NotFound)?;
        if !pty.master_open {
            return Err(Error::Io);
        }
        pty.slaves += 1;
        pty.slave_seen = true;
        Ok(PtyEnd {
            index,
            side: Side::Slave,
        })
    }

    pub fn buffered(&self, end: PtyEnd) -> u64 {
        self.live(end.index).map_or(0, |p| match end.side {
            Side::Master => p.output.len() as u64,
            Side::Slave => 0,
        })
    }

    pub fn read(&mut self, end: PtyEnd, caller: &Caller, count: u32, wait: Wait) -> Result<Bytes<IO_BYTES>, Error> {
        let pty = self.pty(end.index)?;
        if count == 0 {
            return Ok(Bytes::new());
        }
        match end.side {
            Side::Master => {
                if pty.master_readers.is_empty() && (!pty.output.is_empty() || pty.slave_gone()) {
                    let data = pty.take_output(count as usize);
                    pty.pump();
                    return Ok(data);
                }
                if wait == Wait::Never {
                    return Err(Error::WouldBlock);
                }
                let reader = caller.defer().ok_or(Error::NoMemory)?;
                pty.master_readers.push_back((reader, count as usize));
                pty.pump();
                Ok(Bytes::new())
            }
            Side::Slave => match pty.tty.take_now(count as usize) {
                Ok(data) => {
                    pty.pump();
                    Ok(data)
                }
                Err(Error::WouldBlock) if wait == Wait::Block && !pty.tty.is_timed() => {
                    let reader = caller.defer().ok_or(Error::NoMemory)?;
                    pty.tty.wait(reader, count as usize);
                    pty.pump();
                    Ok(Bytes::new())
                }
                Err(e) => Err(e),
            },
        }
    }

    pub fn write(&mut self, end: PtyEnd, caller: &Caller, data: Bytes<IO_BYTES>, wait: Wait) -> Result<u32, Error> {
        let pty = self.pty(end.index)?;
        let len = data.as_slice().len();
        match end.side {
            Side::Master => {
                pty.type_in(data.as_slice());
                pty.pump();
                Ok(len as u32)
            }
            Side::Slave => {
                if !pty.master_open {
                    return Err(Error::Io);
                }
                let shown = processed(pty.tty.attributes(), data.as_slice());
                if pty.slave_writers.is_empty() && pty.output.len() + shown.len() <= OUTPUT_LIMIT {
                    pty.output.extend(shown);
                    pty.pump();
                    return Ok(len as u32);
                }
                if wait == Wait::Never {
                    return Err(Error::WouldBlock);
                }
                let writer = caller.defer().ok_or(Error::NoMemory)?;
                pty.slave_writers.push_back((writer, shown));
                pty.pump();
                Ok(0)
            }
        }
    }

    pub fn waiting(&mut self, end: PtyEnd) -> Result<(usize, usize), Error> {
        let pty = self.pty(end.index)?;
        Ok(match end.side {
            Side::Master => (pty.output.len(), INPUT_ROOM),
            Side::Slave => (pty.tty.pending(), OUTPUT_LIMIT.saturating_sub(pty.output.len())),
        })
    }

    pub fn poll(&mut self, end: PtyEnd, events: u16, watcher: Option<Watcher>) -> Result<u16, Error> {
        let pty = match self.pty(end.index) {
            Ok(p) => p,
            Err(e) => {
                watcher.into_iter().for_each(Watcher::discard);
                return Err(e);
            }
        };
        let ready = match end.side {
            Side::Master => {
                let readable = if pty.output.is_empty() { 0 } else { READY_READ };
                let hangup = if pty.slave_gone() { READY_HANGUP } else { 0 };
                readable | hangup | READY_WRITE
            }
            Side::Slave if !pty.master_open => READY_HANGUP | READY_READ,
            Side::Slave => {
                let readable = if pty.tty.readable() { READY_READ } else { 0 };
                let writable = if pty.output.len() < OUTPUT_LIMIT {
                    READY_WRITE
                } else {
                    0
                };
                readable | writable
            }
        } & (events | READY_ERROR | READY_HANGUP);
        match (ready, watcher, end.side) {
            (0, Some(w), Side::Master) => pty.master_watchers.add(w),
            (0, Some(w), Side::Slave) => pty.slave_watchers.add(w),
            (_, Some(w), _) => w.discard(),
            (_, None, _) => {}
        }
        Ok(ready)
    }

    pub fn close(&mut self, end: PtyEnd) {
        let hangups = &self.hangups;
        let Some(pty) = self.pairs.get_mut(end.index).and_then(Option::as_mut) else {
            return;
        };
        match end.side {
            Side::Master => {
                pty.master_open = false;
                if let Some(session) = pty.session.take() {
                    match hangups {
                        Some(h) => h.send(session.cap, pty.foreground),
                        None => {
                            let _ = hxrt::space::destroy(session.cap);
                        }
                    }
                }
                pty.tty.hang_up();
                for (writer, _) in pty.slave_writers.drain() {
                    writer.reply::<msg::write>(Err(Error::Io));
                }
            }
            Side::Slave => pty.slaves = pty.slaves.saturating_sub(1),
        }
        pty.pump();
        if !pty.master_open && pty.slaves == 0 {
            pty.master_watchers.wake_all();
            pty.slave_watchers.wake_all();
            if let Some(session) = pty.session.take() {
                let _ = hxrt::space::destroy(session.cap);
            }
            self.pairs[end.index] = None;
            self.registry.borrow_mut()[end.index] = None;
        }
    }

    pub fn attributes(&mut self, end: PtyEnd) -> Result<Termios, Error> {
        Ok(self.pty(end.index)?.tty.attributes())
    }

    pub fn configure(&mut self, end: PtyEnd, attributes: Termios, flush: bool) -> Result<(), Error> {
        let pty = self.pty(end.index)?;
        pty.tty.configure(attributes, flush)?;
        pty.pump();
        Ok(())
    }

    pub fn size(&mut self, end: PtyEnd) -> Result<(u16, u16), Error> {
        Ok(self.pty(end.index)?.size)
    }

    pub fn resize(&mut self, end: PtyEnd, rows: u16, columns: u16) -> Result<(), Error> {
        let pty = self.pty(end.index)?;
        if (rows, columns) != pty.size {
            pty.size = (rows, columns);
            pty.signal(SIGWINCH);
        }
        Ok(())
    }

    pub fn attach(&mut self, end: PtyEnd, cap: CPtr) -> Result<(), Error> {
        let pty = self.pty(end.index)?;
        let session = Session {
            cap,
            signaler: proc::Client::adopt(Endpoint(cap)),
        };
        if let Some(old) = pty.session.replace(session) {
            let _ = hxrt::space::destroy(old.cap);
        }
        pty.foreground = 0;
        Ok(())
    }

    pub fn set_foreground(&mut self, end: PtyEnd, group: u64) -> Result<(), Error> {
        let pty = self.pty(end.index)?;
        let session = pty.session.as_ref().ok_or(Error::NotTerminal)?;
        if group != 0 && session.signaler.signal_group(group, 0).is_err() {
            return Err(Error::NoAccess);
        }
        pty.foreground = group;
        Ok(())
    }

    pub fn foreground(&mut self, end: PtyEnd) -> Result<u64, Error> {
        let pty = self.pty(end.index)?;
        pty.session.as_ref().map(|_| pty.foreground).ok_or(Error::NotTerminal)
    }

    pub fn live_count(&self) -> usize {
        self.pairs.iter().filter(|p| p.is_some()).count()
    }
}
