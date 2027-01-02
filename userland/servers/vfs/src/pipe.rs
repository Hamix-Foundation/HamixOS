use alloc::collections::VecDeque;
use alloc::vec::Vec;

use hxproto::vfs::{
    Error, IO_BYTES, LOCAL_MESSAGE_BYTES, LocalName, PIPE_BYTES, READY_ERROR, READY_HANGUP, READY_PEER, READY_READ,
    READY_WRITE, msg,
};
use hxproto::waiters::Waiters;
use hxproto::watchers::{Watcher, Watchers};
use hxproto::{Bytes, Caller, Deferred};

const PACKETS_PER_PIPE: usize = 512;
const PACKET_PIPE_BYTES: usize = 2 * LOCAL_MESSAGE_BYTES;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Framing {
    Bytes,
    Packets,
    Datagrams,
}

struct Packet {
    length: usize,
    sender: LocalName,
}

pub struct Message {
    pub data: Vec<u8>,
    pub sender: LocalName,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Read,
    Write,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Wait {
    Block,
    Never,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct End {
    pub pipe: usize,
    pub side: Side,
    departed: u64,
}

impl End {
    pub const fn writer_of(reader: Self) -> Self {
        Self {
            side: Side::Write,
            ..reader
        }
    }
}

#[derive(Clone, Copy, Default)]
struct Presence {
    open: usize,
    departed: u64,
}

impl Presence {
    const ONE: Self = Self { open: 1, departed: 0 };

    const fn is_open(self) -> bool {
        self.open != 0
    }

    const fn seen_since(self, departed: u64) -> bool {
        self.is_open() || self.departed > departed
    }

    fn leave(&mut self) {
        self.open = self.open.saturating_sub(1);
        self.departed += 1;
    }
}

struct Pipe {
    framing: Framing,
    data: VecDeque<u8>,
    packets: VecDeque<Packet>,
    reading: Presence,
    writing: Presence,
    readers: Waiters<(Deferred, usize)>,
    writers: Waiters<(Deferred, Message)>,
    watchers: Watchers,
    inode: u64,
}

impl Pipe {
    fn free(&self) -> usize {
        self.capacity() - self.data.len()
    }

    const fn capacity(&self) -> usize {
        match self.framing {
            Framing::Bytes => PIPE_BYTES,
            Framing::Packets | Framing::Datagrams => PACKET_PIPE_BYTES,
        }
    }

    const fn unread(&self) -> Error {
        match self.framing {
            Framing::Bytes | Framing::Packets => Error::BrokenPipe,
            Framing::Datagrams => Error::ConnectionRefused,
        }
    }

    fn is_empty(&self) -> bool {
        match self.framing {
            Framing::Bytes => self.data.is_empty(),
            Framing::Packets | Framing::Datagrams => self.packets.is_empty(),
        }
    }

    fn admits(&self, length: usize) -> bool {
        length <= self.free() && self.packets.len() < PACKETS_PER_PIPE
    }

    fn is_roomy(&self) -> bool {
        match self.framing {
            Framing::Bytes => self.free() >= IO_BYTES,
            Framing::Packets | Framing::Datagrams => self.admits(LOCAL_MESSAGE_BYTES),
        }
    }

    fn store(&mut self, data: &[u8], sender: LocalName) -> Result<(), Error> {
        self.data.try_reserve(data.len()).map_err(|_| Error::NoMemory)?;
        self.packets.try_reserve(1).map_err(|_| Error::NoMemory)?;
        self.data.extend(data);
        if self.framing != Framing::Bytes {
            self.packets.push_back(Packet {
                length: data.len(),
                sender,
            });
        }
        Ok(())
    }

    fn message(&mut self, keep: bool) -> Option<Message> {
        let packet = self.packets.front()?;
        let (length, sender) = (packet.length, packet.sender);
        if keep {
            let data = self.data.iter().take(length).copied().collect();
            return Some(Message { data, sender });
        }
        self.packets.pop_front();
        let data = self.data.drain(..length).collect();
        Some(Message { data, sender })
    }

    fn take(&mut self, count: usize) -> Bytes<IO_BYTES> {
        if self.framing != Framing::Bytes {
            let data = self.message(false).map(|m| m.data).unwrap_or_default();
            let n = count.min(IO_BYTES).min(data.len());
            return Bytes::from_slice(&data[..n]).unwrap_or_default();
        }
        let n = count.min(IO_BYTES).min(self.data.len());
        let mut buf = [0u8; IO_BYTES];
        for (slot, byte) in buf.iter_mut().zip(self.data.drain(..n)) {
            *slot = byte;
        }
        Bytes::from_slice(&buf[..n]).unwrap_or_default()
    }

    fn serve_reader(&mut self) -> bool {
        if self.is_empty() && self.writing.is_open() {
            return false;
        }
        let Some((reader, count)) = self.readers.pop_front() else {
            return false;
        };
        let data = self.take(count);
        reader.reply::<msg::read>(Ok(data));
        true
    }

    fn serve_writer(&mut self) -> bool {
        if !self.reading.is_open() {
            let unread = self.unread();
            return match self.writers.pop_front() {
                Some((writer, _)) => {
                    writer.reply::<msg::write>(Err(unread));
                    true
                }
                None => false,
            };
        }
        let length = self.writers.front().map(|(_, message)| message.data.len());
        if !length.is_some_and(|length| self.admits(length)) {
            return false;
        }
        let Some((writer, message)) = self.writers.pop_front() else {
            return false;
        };
        let stored = self.store(&message.data, message.sender);
        writer.reply::<msg::write>(stored.map(|()| message.data.len() as u32));
        true
    }

    fn pump(&mut self) {
        while self.serve_reader() || self.serve_writer() {}
        self.watchers.wake_all();
    }

    fn peers(&self, side: Side) -> Presence {
        match side {
            Side::Read => self.writing,
            Side::Write => self.reading,
        }
    }

    fn ready(&self, end: End) -> u16 {
        let met = self.peers(end.side).seen_since(end.departed);
        let peer = if met { READY_PEER } else { 0 };
        let ready = match end.side {
            Side::Read => {
                let data = if self.is_empty() { 0 } else { READY_READ };
                let hangup = if self.writing.is_open() || !met {
                    0
                } else {
                    READY_HANGUP
                };
                data | hangup
            }
            Side::Write if !met => 0,
            Side::Write if !self.reading.is_open() => READY_ERROR,
            Side::Write if self.writers.is_empty() && self.is_roomy() => READY_WRITE,
            Side::Write => 0,
        };
        ready | peer
    }
}

pub struct Pipes {
    pipes: Vec<Option<Pipe>>,
    free: Vec<usize>,
    next_inode: u64,
}

impl Pipes {
    pub const fn new() -> Self {
        Self {
            pipes: Vec::new(),
            free: Vec::new(),
            next_inode: 1,
        }
    }

    fn insert(&mut self, framing: Framing, reading: Presence, writing: Presence) -> usize {
        let pipe = Pipe {
            framing,
            data: VecDeque::new(),
            packets: VecDeque::new(),
            reading,
            writing,
            readers: Waiters::new(),
            writers: Waiters::new(),
            watchers: Watchers::new(),
            inode: self.next_inode,
        };
        self.next_inode += 1;
        match self.free.pop() {
            Some(i) => {
                self.pipes[i] = Some(pipe);
                i
            }
            None => {
                self.pipes.push(Some(pipe));
                self.pipes.len() - 1
            }
        }
    }

    pub fn create(&mut self, framing: Framing) -> (End, End) {
        let pipe = self.insert(framing, Presence::ONE, Presence::ONE);
        let end = |side| End {
            pipe,
            side,
            departed: 0,
        };
        (end(Side::Read), end(Side::Write))
    }

    pub fn create_unopened(&mut self) -> usize {
        self.insert(Framing::Bytes, Presence::default(), Presence::default())
    }

    pub fn join(&mut self, index: usize, side: Side) -> Result<End, Error> {
        let pipe = self.pipe(index)?;
        match side {
            Side::Read => pipe.reading.open += 1,
            Side::Write => pipe.writing.open += 1,
        }
        let departed = pipe.peers(side).departed;
        pipe.pump();
        Ok(End {
            pipe: index,
            side,
            departed,
        })
    }

    pub fn has(&self, index: usize, side: Side) -> bool {
        self.pipes
            .get(index)
            .and_then(Option::as_ref)
            .is_some_and(|p| match side {
                Side::Read => p.reading.is_open(),
                Side::Write => p.writing.is_open(),
            })
    }

    pub fn is_live(&self, index: usize) -> bool {
        self.pipes.get(index).is_some_and(Option::is_some)
    }

    fn pipe(&mut self, index: usize) -> Result<&mut Pipe, Error> {
        self.pipes
            .get_mut(index)
            .and_then(Option::as_mut)
            .ok_or(Error::BadHandle)
    }

    pub fn inode(&self, end: End) -> u64 {
        self.pipes.get(end.pipe).and_then(Option::as_ref).map_or(0, |p| p.inode)
    }

    pub fn buffered(&self, end: End) -> u64 {
        self.pipes
            .get(end.pipe)
            .and_then(Option::as_ref)
            .map_or(0, |p| p.data.len() as u64)
    }

    pub fn read(&mut self, end: End, caller: &Caller, count: u32, wait: Wait) -> Result<Bytes<IO_BYTES>, Error> {
        let pipe = self.pipe(end.pipe)?;
        if count == 0 {
            return Ok(Bytes::new());
        }
        if pipe.readers.is_empty() && (!pipe.is_empty() || !pipe.writing.is_open()) {
            let data = pipe.take(count as usize);
            pipe.pump();
            return Ok(data);
        }
        if wait == Wait::Never {
            return Err(Error::WouldBlock);
        }
        let reader = caller.defer().ok_or(Error::NoMemory)?;
        pipe.readers.push_back((reader, count as usize));
        pipe.pump();
        Ok(Bytes::new())
    }

    pub fn waiting(&mut self, end: End) -> usize {
        self.pipe(end.pipe).map_or(0, |pipe| match end.side {
            Side::Read => match pipe.framing {
                Framing::Bytes => pipe.data.len(),
                _ => pipe.packets.front().map_or(0, |packet| packet.length),
            },
            Side::Write => pipe.capacity().saturating_sub(pipe.data.len()),
        })
    }

    pub fn peek(&mut self, end: End, offset: u32, count: u32) -> Result<Bytes<IO_BYTES>, Error> {
        let pipe = self.pipe(end.pipe)?;
        if pipe.is_empty() && pipe.writing.is_open() {
            return Err(Error::WouldBlock);
        }
        let count = (count as usize).min(IO_BYTES);
        let seen: Vec<u8> = pipe.data.iter().skip(offset as usize).take(count).copied().collect();
        Ok(Bytes::from_slice(&seen).unwrap_or_default())
    }

    pub fn receive(&mut self, end: End, keep: bool) -> Result<Message, Error> {
        let pipe = self.pipe(end.pipe)?;
        if pipe.framing == Framing::Bytes {
            return Err(Error::Unsupported);
        }
        if !pipe.readers.is_empty() {
            return Err(Error::WouldBlock);
        }
        let message = match pipe.message(keep) {
            Some(message) => message,
            None if pipe.writing.is_open() => return Err(Error::WouldBlock),
            None => Message {
                data: Vec::new(),
                sender: LocalName::new(),
            },
        };
        if !keep {
            pipe.pump();
        }
        Ok(message)
    }

    pub fn write(
        &mut self,
        end: End,
        caller: &Caller,
        data: &[u8],
        sender: LocalName,
        wait: Wait,
    ) -> Result<u32, Error> {
        let pipe = self.pipe(end.pipe)?;
        if !pipe.reading.is_open() {
            return Err(pipe.unread());
        }
        let len = data.len();
        if len == 0 && pipe.framing == Framing::Bytes {
            return Ok(0);
        }
        if len > pipe.capacity() {
            return Err(Error::MessageTooLong);
        }
        if pipe.writers.is_empty() && pipe.admits(len) {
            pipe.store(data, sender)?;
            pipe.pump();
            return Ok(len as u32);
        }
        if wait == Wait::Never {
            return Err(Error::WouldBlock);
        }
        let mut copy = Vec::new();
        copy.try_reserve_exact(len).map_err(|_| Error::NoMemory)?;
        copy.extend_from_slice(data);
        let writer = caller.defer().ok_or(Error::NoMemory)?;
        let message = Message { data: copy, sender };
        pipe.writers.push_back((writer, message));
        pipe.pump();
        Ok(0)
    }

    pub fn poll(&mut self, end: End, events: u16, watcher: Option<Watcher>) -> Result<u16, Error> {
        let pipe = match self.pipe(end.pipe) {
            Ok(p) => p,
            Err(e) => {
                watcher.into_iter().for_each(Watcher::discard);
                return Err(e);
            }
        };
        let ready = pipe.ready(end) & (events | READY_ERROR | READY_HANGUP);
        match (ready, watcher) {
            (0, Some(w)) => pipe.watchers.add(w),
            (_, Some(w)) => w.discard(),
            (_, None) => {}
        }
        Ok(ready)
    }

    pub fn close(&mut self, end: End) {
        let Ok(pipe) = self.pipe(end.pipe) else { return };
        match end.side {
            Side::Read => pipe.reading.leave(),
            Side::Write => pipe.writing.leave(),
        }
        pipe.pump();
        if !pipe.reading.is_open() && !pipe.writing.is_open() {
            pipe.watchers.wake_all();
            self.pipes[end.pipe] = None;
            self.free.push(end.pipe);
        }
    }

    pub fn live(&self) -> usize {
        self.pipes.len() - self.free.len()
    }
}
