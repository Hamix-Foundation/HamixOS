use alloc::collections::{BTreeMap, VecDeque};
use alloc::vec::Vec;

use hxproto::cred::Credentials;
use hxproto::vfs::{Error, LocalName, READY_READ, SOCKET_BACKLOG_MAX, SOCKET_DATAGRAM, SOCKET_PACKET, SOCKET_STREAM};
use hxproto::waiters::Waiters;
use hxproto::watchers::{Watcher, Watchers};
use hxproto::{Caller, Deferred};

use crate::handles::{HandleId, Held};
use crate::namespace::Vnode;
use crate::pipe::{End, Framing, Pipes, Side};

const RIGHTS_PER_SOCKET: usize = 253;

pub type SocketId = usize;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SocketKind {
    Stream,
    Packet,
    Datagram,
}

impl SocketKind {
    pub fn from_wire(kind: u8) -> Result<Self, Error> {
        match kind {
            SOCKET_STREAM => Ok(Self::Stream),
            SOCKET_PACKET => Ok(Self::Packet),
            SOCKET_DATAGRAM => Ok(Self::Datagram),
            _ => Err(Error::Unsupported),
        }
    }

    pub const fn wire(self) -> u8 {
        match self {
            Self::Stream => SOCKET_STREAM,
            Self::Packet => SOCKET_PACKET,
            Self::Datagram => SOCKET_DATAGRAM,
        }
    }

    const fn framing(self) -> Framing {
        match self {
            Self::Stream => Framing::Bytes,
            Self::Packet | Self::Datagram => Framing::Packets,
        }
    }
}

struct Inbox {
    read: End,
    keeper: End,
    peer: Option<(End, LocalName)>,
}

pub struct Stream {
    pub read: Option<End>,
    pub write: Option<End>,
    peer: Option<SocketId>,
    peer_credentials: Credentials,
    peer_name: LocalName,
    rights: VecDeque<Held>,
}

pub struct Listener {
    backlog: VecDeque<SocketId>,
    limit: usize,
    credentials: Credentials,
    acceptors: Waiters<(Deferred, HandleId)>,
    watchers: Watchers,
}

enum State {
    Fresh,
    Listening(Listener),
    Connected(Stream),
    Unconnected(Inbox),
}

struct Socket {
    kind: SocketKind,
    state: State,
    bound: Option<Vnode>,
    name: LocalName,
    inode: u64,
}

pub struct Released {
    pub rights: Vec<Held>,
    pub unbound: Option<Vnode>,
    pub orphans: Vec<SocketId>,
}

pub struct Sockets {
    sockets: Vec<Option<Socket>>,
    free: Vec<usize>,
    bindings: BTreeMap<(usize, u64), SocketId>,
    next_inode: u64,
}

pub enum Accepted {
    Ready(SocketId),
    Waiting,
}

impl Sockets {
    pub const fn new() -> Self {
        Self {
            sockets: Vec::new(),
            free: Vec::new(),
            bindings: BTreeMap::new(),
            next_inode: 1,
        }
    }

    fn insert(&mut self, kind: SocketKind, state: State) -> SocketId {
        let socket = Socket {
            kind,
            state,
            bound: None,
            name: LocalName::new(),
            inode: self.next_inode,
        };
        self.next_inode += 1;
        match self.free.pop() {
            Some(i) => {
                self.sockets[i] = Some(socket);
                i
            }
            None => {
                self.sockets.push(Some(socket));
                self.sockets.len() - 1
            }
        }
    }

    fn socket(&mut self, id: SocketId) -> Result<&mut Socket, Error> {
        self.sockets
            .get_mut(id)
            .and_then(Option::as_mut)
            .ok_or(Error::BadHandle)
    }

    pub fn create(&mut self, kind: SocketKind, pipes: &mut Pipes) -> SocketId {
        let state = match kind {
            SocketKind::Stream | SocketKind::Packet => State::Fresh,
            SocketKind::Datagram => {
                let (read, keeper) = pipes.create(Framing::Datagrams);
                State::Unconnected(Inbox {
                    read,
                    keeper,
                    peer: None,
                })
            }
        };
        self.insert(kind, state)
    }

    pub fn kind(&mut self, id: SocketId) -> Result<SocketKind, Error> {
        self.socket(id).map(|s| s.kind)
    }

    pub fn name(&mut self, id: SocketId, peer: bool) -> Result<LocalName, Error> {
        let socket = self.socket(id)?;
        match (peer, &socket.state) {
            (false, _) => Ok(socket.name),
            (true, State::Connected(s)) => Ok(s.peer_name),
            (true, State::Unconnected(Inbox { peer: Some((_, n)), .. })) => Ok(*n),
            (true, _) => Err(Error::NotConnected),
        }
    }

    pub fn incoming(&mut self, id: SocketId) -> Result<Option<End>, Error> {
        match &self.socket(id)?.state {
            State::Connected(s) => Ok(s.read),
            State::Unconnected(inbox) => Ok(Some(inbox.read)),
            _ => Err(Error::NotConnected),
        }
    }

    pub fn outgoing(&mut self, id: SocketId) -> Result<End, Error> {
        match &self.socket(id)?.state {
            State::Connected(s) => s.write.ok_or(Error::BrokenPipe),
            State::Unconnected(inbox) => inbox.peer.map(|(end, _)| end).ok_or(Error::NotConnected),
            _ => Err(Error::NotConnected),
        }
    }

    pub fn inbox_of(&mut self, id: SocketId) -> Result<End, Error> {
        match &self.socket(id)?.state {
            State::Unconnected(inbox) => Ok(End::writer_of(inbox.read)),
            _ => Err(Error::WrongSocketType),
        }
    }

    pub fn direct(&mut self, id: SocketId, target: SocketId, pipes: &mut Pipes) -> Result<(), Error> {
        let name = self.name(target, false)?;
        let inbox = self.inbox_of(target)?;
        let State::Unconnected(own) = &mut self.socket(id)?.state else {
            return Err(Error::WrongSocketType);
        };
        let end = pipes.join(inbox.pipe, Side::Write)?;
        if let Some((old, _)) = own.peer.replace((end, name)) {
            pipes.close(old);
        }
        Ok(())
    }

    pub fn pair(
        &mut self,
        kind: SocketKind,
        pipes: &mut Pipes,
        [first, second]: [Credentials; 2],
    ) -> (SocketId, SocketId) {
        let (a_in, b_out) = pipes.create(kind.framing());
        let (b_in, a_out) = pipes.create(kind.framing());
        let stream = |read, write, peer_credentials| Stream {
            read: Some(read),
            write: Some(write),
            peer: None,
            peer_credentials,
            peer_name: LocalName::new(),
            rights: VecDeque::new(),
        };
        let a = self.insert(kind, State::Connected(stream(a_in, a_out, second)));
        let b = self.insert(kind, State::Connected(stream(b_in, b_out, first)));
        self.link(a, b);
        (a, b)
    }

    fn link(&mut self, a: SocketId, b: SocketId) {
        for (one, other) in [(a, b), (b, a)] {
            if let Ok(Socket {
                state: State::Connected(s),
                ..
            }) = self.socket(one)
            {
                s.peer = Some(other);
            }
        }
    }

    pub fn inode(&self, id: SocketId) -> u64 {
        self.sockets.get(id).and_then(Option::as_ref).map_or(0, |s| s.inode)
    }

    pub fn stream(&mut self, id: SocketId) -> Result<&mut Stream, Error> {
        match &mut self.socket(id)?.state {
            State::Connected(s) => Ok(s),
            _ => Err(Error::NotConnected),
        }
    }

    pub fn peer_credentials(&mut self, id: SocketId) -> Result<Credentials, Error> {
        Ok(self.stream(id)?.peer_credentials)
    }

    pub fn is_fresh(&mut self, id: SocketId) -> Result<bool, Error> {
        Ok(matches!(self.socket(id)?.state, State::Fresh))
    }

    pub fn is_bindable(&mut self, id: SocketId) -> Result<bool, Error> {
        let socket = self.socket(id)?;
        Ok(socket.bound.is_none() && matches!(socket.state, State::Fresh | State::Unconnected(_)))
    }

    pub fn bind(&mut self, id: SocketId, at: Vnode, name: LocalName) -> Result<(), Error> {
        let socket = self.socket(id)?;
        if socket.bound.is_some() {
            return Err(Error::Invalid);
        }
        socket.bound = Some(at);
        socket.name = name;
        self.bindings.insert((at.mount, at.node.0), id);
        Ok(())
    }

    pub fn listen(&mut self, id: SocketId, backlog: u32, credentials: Credentials) -> Result<(), Error> {
        let socket = self.socket(id)?;
        let limit = backlog.clamp(1, SOCKET_BACKLOG_MAX) as usize;
        match &mut socket.state {
            State::Fresh if socket.bound.is_some() => {
                socket.state = State::Listening(Listener {
                    backlog: VecDeque::new(),
                    limit,
                    credentials,
                    acceptors: Waiters::new(),
                    watchers: Watchers::new(),
                });
                Ok(())
            }
            State::Listening(l) => {
                l.limit = limit;
                l.credentials = credentials;
                Ok(())
            }
            State::Fresh => Err(Error::Invalid),
            State::Connected(_) => Err(Error::AlreadyConnected),
            State::Unconnected(_) => Err(Error::Unsupported),
        }
    }

    pub fn bound_at(&self, at: Vnode) -> Option<SocketId> {
        self.bindings.get(&(at.mount, at.node.0)).copied()
    }

    fn listener(&mut self, id: SocketId) -> Result<&mut Listener, Error> {
        match &mut self.socket(id)?.state {
            State::Listening(l) => Ok(l),
            _ => Err(Error::Invalid),
        }
    }

    pub fn connect(
        &mut self,
        client: SocketId,
        listener: SocketId,
        credentials: Credentials,
        pipes: &mut Pipes,
    ) -> Result<SocketId, Error> {
        if !self.is_fresh(client)? {
            return Err(Error::AlreadyConnected);
        }
        let kind = self.kind(client)?;
        if self.kind(listener)? != kind {
            return Err(Error::WrongSocketType);
        }
        let names = [self.name(client, false)?, self.name(listener, false)?];
        let l = self.listener(listener).map_err(|_| Error::ConnectionRefused)?;
        if l.backlog.len() >= l.limit {
            return Err(Error::WouldBlock);
        }
        let server = l.credentials;
        let (served, ours) = self.pair(kind, pipes, [server, credentials]);
        let state = core::mem::replace(&mut self.socket(ours)?.state, State::Fresh);
        self.socket(client)?.state = state;
        self.free_slot(ours);
        self.link(client, served);
        self.stream(client)?.peer_name = names[1];
        self.stream(served)?.peer_name = names[0];
        self.socket(served)?.name = names[1];
        let l = self.listener(listener)?;
        l.backlog.push_back(served);
        l.watchers.wake_all();
        Ok(served)
    }

    fn free_slot(&mut self, id: SocketId) {
        if let Some(slot) = self.sockets.get_mut(id) {
            *slot = None;
            self.free.push(id);
        }
    }

    pub fn accept(&mut self, id: SocketId, caller: &Caller, owner: HandleId, wait: bool) -> Result<Accepted, Error> {
        let l = self.listener(id)?;
        if let Some(ready) = l.backlog.pop_front() {
            return Ok(Accepted::Ready(ready));
        }
        if !wait {
            return Err(Error::WouldBlock);
        }
        let acceptor = caller.defer().ok_or(Error::NoMemory)?;
        l.acceptors.push_back((acceptor, owner));
        Ok(Accepted::Waiting)
    }

    pub fn next_acceptor(&mut self, id: SocketId) -> Option<(Deferred, HandleId, SocketId)> {
        let l = self.listener(id).ok()?;
        if l.acceptors.is_empty() || l.backlog.is_empty() {
            return None;
        }
        let (acceptor, owner) = l.acceptors.pop_front()?;
        let served = l.backlog.pop_front()?;
        Some((acceptor, owner, served))
    }

    pub fn poll_listener(&mut self, id: SocketId, events: u16, watcher: Option<Watcher>) -> Result<u16, Error> {
        let l = match self.listener(id) {
            Ok(l) => l,
            Err(e) => {
                watcher.into_iter().for_each(Watcher::discard);
                return Err(e);
            }
        };
        let ready = if l.backlog.is_empty() { 0 } else { READY_READ } & events;
        match (ready, watcher) {
            (0, Some(w)) => l.watchers.add(w),
            (_, Some(w)) => w.discard(),
            (_, None) => {}
        }
        Ok(ready)
    }

    pub fn backlog(&mut self, id: SocketId) -> Option<usize> {
        self.listener(id).ok().map(|l| l.backlog.len())
    }

    pub fn is_listening(&mut self, id: SocketId) -> bool {
        self.listener(id).is_ok()
    }

    pub fn send_right(&mut self, id: SocketId, right: Held) -> Result<(), Held> {
        let Ok(peer) = self.stream(id).map(|s| s.peer) else {
            return Err(right);
        };
        match peer.map(|p| self.stream(p)) {
            Some(Ok(s)) if s.rights.len() < RIGHTS_PER_SOCKET => {
                s.rights.push_back(right);
                Ok(())
            }
            _ => Err(right),
        }
    }

    pub fn take_right(&mut self, id: SocketId) -> Result<Option<Held>, Error> {
        Ok(self.stream(id)?.rights.pop_front())
    }

    pub fn shutdown(&mut self, id: SocketId, read: bool, write: bool, pipes: &mut Pipes) -> Result<(), Error> {
        if let State::Unconnected(inbox) = &mut self.socket(id)?.state {
            let (peer, _) = inbox.peer.ok_or(Error::NotConnected)?;
            if write {
                inbox.peer = None;
                pipes.close(peer);
            }
            return Ok(());
        }
        let stream = self.stream(id)?;
        if read && let Some(end) = stream.read.take() {
            pipes.close(end);
        }
        if write && let Some(end) = stream.write.take() {
            pipes.close(end);
        }
        Ok(())
    }

    pub fn close(&mut self, id: SocketId, pipes: &mut Pipes) -> Released {
        let mut released = Released {
            rights: Vec::new(),
            unbound: None,
            orphans: Vec::new(),
        };
        let Some(socket) = self.sockets.get_mut(id).and_then(Option::take) else {
            return released;
        };
        self.free.push(id);
        if let Some(at) = socket.bound {
            self.bindings.remove(&(at.mount, at.node.0));
            released.unbound = Some(at);
        }
        match socket.state {
            State::Fresh => {}
            State::Unconnected(inbox) => {
                let ends = [inbox.read, inbox.keeper];
                let peer = inbox.peer.map(|(end, _)| end);
                ends.into_iter().chain(peer).for_each(|end| pipes.close(end));
            }
            State::Listening(mut l) => {
                for (acceptor, _) in l.acceptors.drain() {
                    acceptor.reply::<hxproto::vfs::msg::accept>(Err(Error::BadHandle));
                }
                l.watchers.wake_all();
                released.orphans.extend(l.backlog);
            }
            State::Connected(s) => {
                s.read.into_iter().chain(s.write).for_each(|end| pipes.close(end));
                if let Some(peer) = s.peer
                    && let Ok(other) = self.stream(peer)
                {
                    other.peer = None;
                }
                released.rights.extend(s.rights);
            }
        }
        released
    }

    pub fn live(&self) -> usize {
        self.sockets.len() - self.free.len()
    }
}
