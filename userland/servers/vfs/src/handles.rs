use alloc::sync::Arc;
use alloc::vec::Vec;

use hxproto::cred::Credentials;
use hxproto::pledge::Promises;
use hxproto::vfs::Error;
use hxrt::ipc::Endpoint;
use hxrt::space;
use hxrt::sys::abi::{CPtr, Rights};
use hxrt::sys::invoke::{cnode_copy, cnode_delete};

use crate::counter::CounterId;
use crate::fifo::Fifo;
use crate::namespace::Vnode;
use crate::pipe::End;
use crate::pty::PtyEnd;
use crate::socket::SocketId;
use crate::view::{View, Viewer};

pub const HANDLE_BADGE: usize = 1 << 62;
const INDEX_BITS: u32 = 24;
const INDEX_MASK: usize = (1 << INDEX_BITS) - 1;
const ROOT: u32 = 0;
const USER_SHARE: usize = 2;
const CPTR_DEPTH: usize = usize::BITS as usize;
const CLIENT_RIGHTS: Rights = Rights::WRITE.union(Rights::GRANT).union(Rights::GRANT_REPLY);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Access {
    pub read: bool,
    pub write: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Object {
    Node(Vnode),
    Pipe(End),
    Pty(PtyEnd),
    Socket(SocketId),
    Fifo(Fifo),
    Counter(CounterId),
}

#[derive(Clone, Copy, Debug)]
pub struct Description {
    pub object: Object,
    pub access: Access,
    pub append: bool,
    pub offset: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    HandleClosed(HandleId),
    DescriptionFreed(usize),
    SessionEnded(usize),
}

struct Shared {
    description: Description,
    refs: u32,
}

struct Handle {
    description: usize,
    session: usize,
    cap: CPtr,
}

struct Session {
    token: CPtr,
    handles: u32,
    credentials: Credentials,
    promises: Promises,
    view: Option<Arc<View>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HandleId(usize);

#[derive(Debug, PartialEq, Eq)]
pub struct Held(usize);

struct Slab<T> {
    items: Vec<Option<T>>,
    free: Vec<usize>,
}

impl<T> Slab<T> {
    const fn new() -> Self {
        Self {
            items: Vec::new(),
            free: Vec::new(),
        }
    }

    fn insert(&mut self, item: T) -> usize {
        match self.free.pop() {
            Some(i) => {
                self.items[i] = Some(item);
                i
            }
            None => {
                self.items.push(Some(item));
                self.items.len() - 1
            }
        }
    }

    fn remove(&mut self, i: usize) -> Option<T> {
        let item = self.items.get_mut(i)?.take()?;
        self.free.push(i);
        Some(item)
    }

    fn get(&self, i: usize) -> Option<&T> {
        self.items.get(i)?.as_ref()
    }

    fn get_mut(&mut self, i: usize) -> Option<&mut T> {
        self.items.get_mut(i)?.as_mut()
    }

    fn live(&self) -> usize {
        self.items.len() - self.free.len()
    }
}

pub struct Table {
    endpoint: Endpoint,
    handles: Slab<Handle>,
    generations: Vec<u32>,
    descriptions: Slab<Shared>,
    sessions: Slab<Session>,
    limit: usize,
    probe: CPtr,
    ended: usize,
    events: Vec<Event>,
    retired: Vec<Arc<View>>,
}

fn alive(probe: CPtr, token: CPtr) -> bool {
    let cnode = space::cnode();
    cnode_copy(cnode, probe, CPTR_DEPTH, cnode, token, CPTR_DEPTH, Rights::NONE).is_ok()
        && cnode_delete(cnode, probe, CPTR_DEPTH).is_ok()
}

impl Table {
    pub fn new(endpoint: Endpoint, limit: usize) -> Result<Self, Error> {
        Ok(Self {
            endpoint,
            handles: Slab::new(),
            generations: Vec::new(),
            descriptions: Slab::new(),
            sessions: Slab::new(),
            limit: limit.min(INDEX_MASK),
            probe: space::alloc_slot().map_err(|_| Error::NoMemory)?,
            ended: 0,
            events: Vec::new(),
            retired: Vec::new(),
        })
    }

    pub fn take_events(&mut self) -> Vec<Event> {
        core::mem::take(&mut self.events)
    }

    pub fn description_id(&self, h: HandleId) -> Result<usize, Error> {
        self.handle(h).map(|handle| handle.description)
    }

    pub fn ended_sessions(&self) -> usize {
        self.ended
    }

    pub fn live_handles(&self) -> usize {
        self.handles.live()
    }

    pub fn live_sessions(&self) -> usize {
        self.sessions.live()
    }

    pub fn resolve(&self, badge: usize) -> Result<HandleId, Error> {
        if badge & HANDLE_BADGE == 0 {
            return Err(Error::BadHandle);
        }
        let index = badge & INDEX_MASK;
        let generation = (badge & !HANDLE_BADGE) >> INDEX_BITS;
        match (self.handles.get(index), self.generations.get(index)) {
            (Some(_), Some(&g)) if g as usize == generation => Ok(HandleId(index)),
            _ => Err(Error::BadHandle),
        }
    }

    fn handle(&self, h: HandleId) -> Result<&Handle, Error> {
        self.handles.get(h.0).ok_or(Error::BadHandle)
    }

    pub fn session_of(&self, h: HandleId) -> Result<usize, Error> {
        self.handle(h).map(|handle| handle.session)
    }

    pub fn description(&self, h: HandleId) -> Result<&Description, Error> {
        let index = self.handle(h)?.description;
        self.descriptions
            .get(index)
            .map(|s| &s.description)
            .ok_or(Error::BadHandle)
    }

    pub fn description_mut(&mut self, h: HandleId) -> Result<&mut Description, Error> {
        let index = self.handle(h)?.description;
        self.descriptions
            .get_mut(index)
            .map(|s| &mut s.description)
            .ok_or(Error::BadHandle)
    }

    pub fn credentials(&self, h: HandleId) -> Result<Credentials, Error> {
        let session = self.handle(h)?.session;
        self.sessions
            .get(session)
            .map(|s| s.credentials)
            .ok_or(Error::BadHandle)
    }

    fn session(&self, h: HandleId) -> Result<&Session, Error> {
        self.sessions.get(self.handle(h)?.session).ok_or(Error::BadHandle)
    }

    pub fn promises(&self, h: HandleId) -> Result<Promises, Error> {
        self.session(h).map(|s| s.promises)
    }

    pub fn restrict(&mut self, h: HandleId, promises: Promises) -> Result<(), Error> {
        let session = self.handle(h)?.session;
        self.sessions.get_mut(session).ok_or(Error::BadHandle)?.promises = promises;
        Ok(())
    }

    pub fn viewer(&self, h: HandleId) -> Result<Viewer, Error> {
        self.session(h).map(|s| Viewer::new(s.credentials, s.view.clone()))
    }

    pub fn view(&self, h: HandleId) -> Result<Option<Arc<View>>, Error> {
        self.session(h).map(|s| s.view.clone())
    }

    pub fn set_view(&mut self, h: HandleId, view: View) -> Result<(), Error> {
        let session = self.handle(h)?.session;
        let s = self.sessions.get_mut(session).ok_or(Error::BadHandle)?;
        self.retired.extend(s.view.replace(Arc::new(view)));
        Ok(())
    }

    pub fn take_retired_views(&mut self) -> Vec<Arc<View>> {
        core::mem::take(&mut self.retired)
    }

    pub fn set_credentials(&mut self, h: HandleId, credentials: Credentials) -> Result<(), Error> {
        let session = self.handle(h)?.session;
        let s = self.sessions.get_mut(session).ok_or(Error::BadHandle)?;
        s.credentials = credentials;
        Ok(())
    }

    fn has_room(&self, session: usize) -> bool {
        self.handles.live() < self.limit && self.has_share(session)
    }

    pub fn reserve(&mut self, owner: HandleId, closed: &mut Vec<Object>) -> Result<(), Error> {
        let session = self.handle(owner)?.session;
        if !self.has_room(session) {
            self.reap(closed);
        }
        match self.has_room(session) {
            true => Ok(()),
            false => Err(Error::TooManyHandles),
        }
    }

    fn has_share(&self, session: usize) -> bool {
        let owner = |s: &Session| s.credentials.uid;
        match self.sessions.get(session).map(owner) {
            None | Some(ROOT) => true,
            Some(uid) => {
                let sessions = self.sessions.items.iter().flatten();
                let held: u32 = sessions.filter(|s| owner(s) == uid).map(|s| s.handles).sum();
                (held as usize) < self.limit / USER_SHARE
            }
        }
    }

    pub fn attach(
        &mut self,
        token: CPtr,
        credentials: Credentials,
        root: Description,
        closed: &mut Vec<Object>,
    ) -> Result<(CPtr, HandleId), Error> {
        self.reap(closed);
        if self.handles.live() >= self.limit {
            let _ = space::destroy(token);
            return Err(Error::TooManyHandles);
        }
        let session = self.sessions.insert(Session {
            token,
            handles: 0,
            credentials,
            promises: Promises::ALL,
            view: None,
        });
        let description = self.descriptions.insert(Shared {
            description: root,
            refs: 0,
        });
        self.add_handle(session, description).inspect_err(|_| {
            self.descriptions.remove(description);
            self.end_session(session);
        })
    }

    pub fn open(&mut self, owner: HandleId, description: Description) -> Result<(CPtr, HandleId), Error> {
        let session = self.handle(owner)?.session;
        let index = self.descriptions.insert(Shared { description, refs: 0 });
        self.add_handle(session, index).inspect_err(|_| {
            self.descriptions.remove(index);
        })
    }

    pub fn duplicate(&mut self, h: HandleId) -> Result<(CPtr, HandleId), Error> {
        let handle = self.handle(h)?;
        let (session, description) = (handle.session, handle.description);
        self.add_handle(session, description)
    }

    fn add_handle(&mut self, session: usize, description: usize) -> Result<(CPtr, HandleId), Error> {
        if !self.has_share(session) {
            return Err(Error::TooManyHandles);
        }
        let index = self.handles.insert(Handle {
            description,
            session,
            cap: 0,
        });
        if index > INDEX_MASK {
            self.handles.remove(index);
            return Err(Error::TooManyHandles);
        }
        if self.generations.len() <= index {
            self.generations.resize(index + 1, 0);
        }
        let badge = HANDLE_BADGE | (self.generations[index] as usize) << INDEX_BITS | index;
        let cap = match self.endpoint.mint(CLIENT_RIGHTS, badge) {
            Ok(ep) => ep.0,
            Err(_) => {
                self.handles.remove(index);
                return Err(Error::NoMemory);
            }
        };
        if let Some(h) = self.handles.get_mut(index) {
            h.cap = cap;
        }
        if let Some(d) = self.descriptions.get_mut(description) {
            d.refs += 1;
        }
        if let Some(s) = self.sessions.get_mut(session) {
            s.handles += 1;
        }
        Ok((cap, HandleId(index)))
    }

    pub fn close(&mut self, h: HandleId) -> Option<Object> {
        let handle = self.handles.remove(h.0)?;
        self.generations[h.0] = self.generations[h.0].wrapping_add(1);
        let _ = space::revoke_and_destroy(handle.cap);
        self.events.push(Event::HandleClosed(h));
        let last_session_handle = self.sessions.get_mut(handle.session).is_some_and(|s| {
            s.handles -= 1;
            s.handles == 0
        });
        if last_session_handle {
            self.end_session(handle.session);
        }
        self.drop_reference(handle.description)
    }

    fn drop_reference(&mut self, description: usize) -> Option<Object> {
        let shared = self.descriptions.get_mut(description)?;
        shared.refs -= 1;
        if shared.refs != 0 {
            return None;
        }
        self.events.push(Event::DescriptionFreed(description));
        self.descriptions.remove(description).map(|s| s.description.object)
    }

    pub fn hold(&mut self, h: HandleId) -> Result<Held, Error> {
        let index = self.handle(h)?.description;
        let shared = self.descriptions.get_mut(index).ok_or(Error::BadHandle)?;
        shared.refs += 1;
        Ok(Held(index))
    }

    pub fn unhold(&mut self, held: Held) -> Option<Object> {
        self.drop_reference(held.0)
    }

    pub fn adopt(&mut self, owner: HandleId, held: Held) -> Result<(CPtr, HandleId), (Error, Held)> {
        let session = match self.handle(owner) {
            Ok(h) => h.session,
            Err(e) => return Err((e, held)),
        };
        match self.add_handle(session, held.0) {
            Ok(added) => {
                if let Some(shared) = self.descriptions.get_mut(held.0) {
                    shared.refs -= 1;
                }
                Ok(added)
            }
            Err(e) => Err((e, held)),
        }
    }

    pub fn claim(&mut self, h: HandleId, by: HandleId) -> Result<(), Error> {
        let to = self.handle(by)?.session;
        let from = self.handle(h)?.session;
        if from == to {
            return Ok(());
        }
        if let Some(handle) = self.handles.get_mut(h.0) {
            handle.session = to;
        }
        if let Some(s) = self.sessions.get_mut(to) {
            s.handles += 1;
        }
        let emptied = self.sessions.get_mut(from).is_some_and(|s| {
            s.handles -= 1;
            s.handles == 0
        });
        if emptied {
            self.end_session(from);
        }
        Ok(())
    }

    fn end_session(&mut self, session: usize) {
        if let Some(s) = self.sessions.remove(session) {
            let _ = space::destroy(s.token);
            self.retired.extend(s.view);
            self.events.push(Event::SessionEnded(session));
            self.ended += 1;
        }
    }

    pub fn reap(&mut self, closed: &mut Vec<Object>) -> usize {
        let dead: Vec<usize> = (0..self.sessions.items.len())
            .filter(|&i| self.sessions.get(i).is_some_and(|s| !alive(self.probe, s.token)))
            .collect();
        let dead_count = dead.len();
        for session in dead {
            let owned: Vec<usize> = (0..self.handles.items.len())
                .filter(|&i| self.handles.get(i).is_some_and(|h| h.session == session))
                .collect();
            for index in owned {
                closed.extend(self.close(HandleId(index)));
            }
            self.end_session(session);
        }
        dead_count
    }
}
