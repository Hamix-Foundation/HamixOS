use alloc::vec::Vec;

use hxproto::cred::{Credentials, KEEP_ID};
use hxproto::drafts::{Drafts, Refused};
use hxproto::genuine::leads_to;
use hxproto::pledge::Promises;
use hxproto::proc;
use hxproto::vfs::msg;
use hxproto::vfs::{
    APPEND, Alarm, CREATE, DIRECTORY, DirEntry, EARLY, EVERY_SEAL, EXCLUSIVE, EXECUTE, Error, FileLock, FsStat,
    IO_BYTES, KIND_FIFO, KIND_SOCKET, LocalName, MAY_EXECUTE, MAY_READ, MAY_WRITE, MountOptions, Mounted,
    NANOS_PER_SECOND, NOFOLLOW, OPEN_FLAGS, PATH_BYTES, PERMISSION_BITS, READ, READY_HANGUP, READY_READ, READY_WRITE,
    SEARCH, SEEK_CUR, SEEK_END, SEEK_SET, SET_GROUP_ID, SET_USER_ID, SHUT_READ, SHUT_WRITE, SOCKET_STREAM, Server,
    Stat, Status, TIME_NOW, TIME_OMIT, TRUNCATE, Termios, Time, UNVEIL_ALL, UNVEIL_CREATE, UNVEIL_WRITE, WRITE,
};
use hxproto::vfs::{NODE_CHANGED, NODE_DELETED, NODE_EXTENDED, NODE_LINKED, NODE_RENAMED, NODE_WRITTEN};
use hxproto::watchers::Watcher;
use hxproto::{Bytes, Caller, Cap};
use hxrt::space;
use hxrt::sys::abi::Rights;

use crate::access::{self, LOOKUP, MODIFY_DIRECTORY};
use crate::changes::Changes;
use crate::clock::{self, Times};
use crate::counter::{CounterId, Counters, Purpose};
use crate::fifo::{Fifo, Fifos};
use crate::fs::{Kind, Name, Owner};
use crate::handles::{Access, Description, Event, HANDLE_BADGE, HandleId, Object, Table};
use crate::locks::{Lock, Locks, Owner as LockOwner, Range};
use crate::namespace::{Namespace, Parent, SYMLINK_LIMIT, Vnode};
use crate::pipe::{End, Framing, Pipes, Wait};
use crate::pty::{PtyEnd, Ptys, Side};
use crate::sleepers::{Place, Sleepers};
use crate::socket::{Accepted, SocketId, SocketKind, Sockets};
use crate::view::{View, Viewer, opening_needs};
use crate::windows::{Holder, Windows};

pub struct Devices {
    pub pty_master: Vnode,
    pub pts_mount: usize,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Existing {
    Replace,
    Keep,
}

pub struct Vfs {
    pub namespace: Namespace,
    pub table: Table,
    pub pipes: Pipes,
    pub fifos: Fifos,
    pub ptys: Ptys,
    pub devices: Devices,
    pub windows: Windows,
    pub sockets: Sockets,
    pub counters: Counters,
    pub drafts: Drafts,
    pub locks: Locks,
    pub sleepers: Sleepers,
    pub changes: Changes,
}

type Path = Bytes<PATH_BYTES>;

const COMMON_FILES: &[(Promises, u32, &[&[u8]])] = &[
    (Promises::STDIO, READ | WRITE, &[b"dev/null"]),
    (
        Promises::STDIO,
        READ,
        &[b"dev/zero", b"dev/random", b"dev/urandom", b"etc/localtime"],
    ),
    (Promises::ACCOUNTS, READ, &[b"etc/passwd", b"etc/group"]),
    (
        Promises::NAMES,
        READ,
        &[b"etc/hosts", b"etc/resolv.conf", b"etc/services", b"etc/protocols"],
    ),
];

#[derive(Clone, Copy)]
enum Follow {
    Links,
    NotLast,
}

impl Follow {
    const fn of_open(flags: u32) -> Self {
        match flags & NOFOLLOW {
            0 => Self::Links,
            _ => Self::NotLast,
        }
    }
}

const PIPE_DEVICE: u64 = u64::MAX;
const SOCKET_DEVICE: u64 = u64::MAX - 2;
const COUNTER_DEVICE: u64 = u64::MAX - 3;
const SOCKET_MODE: u16 = 0o777;
const PTY_DEVICE: u64 = u64::MAX - 1;
const PTY_MODE: u16 = 0o620;
const READ_WRITE: Access = Access {
    read: true,
    write: true,
};
const PIPE_MODE: u16 = 0o600;
const PIPE_OWNER: Owner = Owner::ROOT;
const READ_ONLY: Access = Access {
    read: true,
    write: false,
};
const WRITE_ONLY: Access = Access {
    read: false,
    write: true,
};

fn named_handle(handle: Cap) -> Result<usize, Error> {
    match handle {
        Cap::Badge(badge) => Ok(badge),
        Cap::Slot(foreign) => {
            let _ = space::destroy(foreign);
            Err(Error::BadHandle)
        }
    }
}

fn seekable(d: &Description) -> Result<Vnode, Error> {
    match d.object {
        Object::Node(v) => Ok(v),
        Object::Pipe(_) | Object::Fifo(_) | Object::Pty(_) | Object::Socket(_) | Object::Counter(_) => {
            Err(Error::NotSeekable)
        }
    }
}

fn pipe_description(end: End, access: Access) -> Description {
    Description {
        object: Object::Pipe(end),
        access,
        append: false,
        offset: 0,
    }
}

fn is_dot(name: &[u8]) -> bool {
    name == b"." || name == b".."
}

const fn trusted(caller: &Caller) -> bool {
    caller.badge & HANDLE_BADGE == 0
}

fn status_from(stat: Stat, owner: Owner, times: Times, version: u64) -> Status {
    Status {
        device: stat.device,
        inode: stat.inode,
        kind: stat.kind,
        mode: stat.mode,
        links: stat.links,
        size: stat.size,
        blocks: stat.blocks,
        uid: owner.uid,
        gid: owner.gid,
        accessed: times.accessed,
        modified: times.modified,
        changed: times.changed,
        version,
    }
}

fn wanted_time(t: Time, now: Time) -> Result<Option<Time>, Error> {
    match t.nanos {
        TIME_OMIT => Ok(None),
        TIME_NOW => Ok(Some(now)),
        n if n < NANOS_PER_SECOND => Ok(Some(t)),
        _ => Err(Error::Invalid),
    }
}

const fn entry_events(kind: Kind) -> u16 {
    match kind {
        Kind::Directory => NODE_WRITTEN | NODE_LINKED,
        _ => NODE_WRITTEN,
    }
}

const fn waiting(wait: bool) -> Wait {
    match wait {
        true => Wait::Block,
        false => Wait::Never,
    }
}

fn names_now(t: Time) -> bool {
    matches!(t.nanos, TIME_NOW | TIME_OMIT)
}

const COUNTER_BYTES: usize = 8;

impl Vfs {
    fn read_waiting(&mut self, caller: &Caller, count: u32, wait: Wait) -> Result<Bytes<IO_BYTES>, Error> {
        let (h, d) = self.file(caller, READ_ONLY)?;
        let v = match d.object {
            Object::Pipe(end) => return self.pipes.read(end, caller, count, wait),
            Object::Fifo(fifo) => return self.pipes.read(fifo.reader()?, caller, count, wait),
            Object::Pty(end) => return self.ptys.read(end, caller, count, wait),
            Object::Counter(id) => return self.counters.read(id, caller, count, wait),
            Object::Socket(id) => {
                return match self.sockets.incoming(id)? {
                    Some(end) => self.pipes.read(end, caller, count, wait),
                    None => Ok(Bytes::new()),
                };
            }
            Object::Node(v) => v,
        };
        let data = self.read_into(v, d.offset, count)?;
        self.table.description_mut(h)?.offset = d.offset + data.as_slice().len() as u64;
        Ok(data)
    }

    fn write_waiting(&mut self, caller: &Caller, data: Bytes<IO_BYTES>, wait: Wait) -> Result<u32, Error> {
        let (h, d) = self.file(caller, WRITE_ONLY)?;
        let v = match d.object {
            Object::Pipe(end) => return self.write_pipe(end, caller, &data, wait),
            Object::Fifo(fifo) => return self.write_pipe(fifo.writer()?, caller, &data, wait),
            Object::Pty(end) => return self.ptys.write(end, caller, data, wait),
            Object::Counter(id) => return self.counters.write(id, caller, data.as_slice(), wait),
            Object::Socket(id) => {
                let end = self.sockets.outgoing(id)?;
                let sender = self.sockets.name(id, false)?;
                return self.pipes.write(end, caller, data.as_slice(), sender, wait);
            }
            Object::Node(v) => v,
        };
        self.write_onward((h, d.append, d.offset), v, data.as_slice())
    }

    fn write_onward(
        &mut self,
        (h, append, offset): (HandleId, bool, u64),
        v: Vnode,
        data: &[u8],
    ) -> Result<u32, Error> {
        self.drop_set_id(h, v)?;
        let offset = match append {
            true => self.namespace.fs(v).attributes(v.node)?.size,
            false => offset,
        };
        let written = self.write_node(v, offset, data)?;
        self.table.description_mut(h)?.offset = offset + written as u64;
        Ok(written as u32)
    }

    fn with_staged<T>(
        &mut self,
        caller: &Caller,
        count: u32,
        write: impl FnOnce(&mut Self, &[u8]) -> Result<T, Error>,
    ) -> Result<T, Error> {
        let staged = self.windows.stage(caller.badge, count as usize)?;
        let written = write(self, &staged);
        self.windows.unstage(staged);
        written
    }

    fn write_node(&mut self, v: Vnode, offset: u64, data: &[u8]) -> Result<usize, Error> {
        let before = match self.changes.is_watched(v) {
            true => Some(self.namespace.attributes(v)?.size),
            false => None,
        };
        let written = self.namespace.fs_mut(v).write(v.node, offset, data)?;
        if let Some(before) = before.filter(|_| written > 0) {
            let grew = offset + written as u64 > before;
            self.changes
                .note(v, NODE_WRITTEN | if grew { NODE_EXTENDED } else { 0 });
        }
        Ok(written)
    }

    fn cut_node(&mut self, v: Vnode, length: u64) -> Result<(), Error> {
        self.namespace.fs_mut(v).truncate(v.node, length)?;
        self.changes.note(v, NODE_WRITTEN | NODE_CHANGED);
        Ok(())
    }

    fn sealed_node(&mut self, caller: &Caller, need: Access) -> Result<Vnode, Error> {
        match self.file(caller, need)?.1.object {
            Object::Node(v) => Ok(v),
            _ => Err(Error::Invalid),
        }
    }

    fn move_entry(
        &mut self,
        caller: &Caller,
        from: Path,
        to_dir: Cap,
        to: Path,
        existing: Existing,
    ) -> Result<(), Error> {
        let to_base = self.other_directory(to_dir)?;
        let (base, by) = self.context(caller)?;
        let source = self.namespace.walk_parent(&by, base, from.as_slice())?;
        let target = self.namespace.walk_parent(&by, to_base, to.as_slice())?;
        self.namespace.check_change(&by, &source, UNVEIL_CREATE)?;
        self.namespace.check_change(&by, &target, UNVEIL_CREATE)?;
        self.namespace.check_move(&by, &source, &target)?;
        self.removable(&source)?;
        self.removable(&target)?;
        if source.dir.mount != target.dir.mount {
            return Err(Error::CrossDevice);
        }
        self.writable(source.dir)?;
        self.deletable(&by, &source)?;
        let replaced = self.namespace.child(&target).ok();
        match self.namespace.child(&target) {
            Ok(_) if existing == Existing::Keep => return Err(Error::Exists),
            Ok(_) => self.deletable(&by, &target)?,
            Err(Error::NotFound) => {
                access::check(&by, &self.namespace.attributes(target.dir)?, MODIFY_DIRECTORY)?;
            }
            Err(e) => return Err(e),
        }
        let fs = self.namespace.fs_mut(source.dir);
        let node = fs.lookup(source.dir.node, source.name)?;
        if (source.trailing_slash || target.trailing_slash) && fs.attributes(node)?.kind != Kind::Directory {
            return Err(Error::NotDirectory);
        }
        fs.rename(source.dir.node, source.name, target.dir.node, target.name)?;
        let moved = Vnode {
            mount: source.dir.mount,
            node,
        };
        if let Some(replaced) = replaced.filter(|&v| v != moved) {
            self.changes.note(replaced, NODE_DELETED);
        }
        self.changes.note(moved, NODE_RENAMED);
        self.changes.note(source.dir, NODE_WRITTEN);
        self.changes.note(target.dir, NODE_WRITTEN);
        Ok(())
    }

    fn drop_set_id(&mut self, h: HandleId, v: Vnode) -> Result<(), Error> {
        if self.namespace.options(v).no_set_id {
            return Ok(());
        }
        let mode = self.namespace.attributes(v)?.mode;
        if mode & (SET_USER_ID | SET_GROUP_ID) == 0 || self.table.credentials(h)?.privileged() {
            return Ok(());
        }
        self.namespace
            .fs_mut(v)
            .set_mode(v.node, mode & !(SET_USER_ID | SET_GROUP_ID))
    }

    fn write_pipe(&mut self, end: End, caller: &Caller, data: &Bytes<IO_BYTES>, wait: Wait) -> Result<u32, Error> {
        self.pipes.write(end, caller, data.as_slice(), LocalName::new(), wait)
    }

    fn release(&mut self, closed: impl IntoIterator<Item = Object>) {
        let mut pending: Vec<Object> = closed.into_iter().collect();
        while let Some(object) = pending.pop() {
            match object {
                Object::Node(v) => self.namespace.fs_mut(v).unpin(v.node),
                Object::Pipe(end) => self.pipes.close(end),
                Object::Fifo(fifo) => {
                    self.fifos.close(&mut self.pipes, &fifo);
                    self.namespace.fs_mut(fifo.node).unpin(fifo.node.node);
                }
                Object::Pty(end) => self.ptys.close(end),
                Object::Counter(id) => self.counters.close(id),
                Object::Socket(id) => {
                    let released = self.sockets.close(id, &mut self.pipes);
                    if let Some(v) = released.unbound {
                        self.namespace.fs_mut(v).unpin(v.node);
                    }
                    pending.extend(released.orphans.into_iter().map(Object::Socket));
                    pending.extend(released.rights.into_iter().filter_map(|held| self.table.unhold(held)));
                }
            }
        }
        for view in self.table.take_retired_views() {
            for v in view.directories() {
                self.namespace.fs_mut(v).unpin(v.node);
            }
        }
        self.settle_locks();
    }

    pub fn promises_of(&self, badge: usize) -> Promises {
        match self.table.resolve(badge).and_then(|h| self.table.promises(h)) {
            Ok(promises) => promises,
            Err(_) if badge & HANDLE_BADGE == 0 => Promises::ALL,
            Err(_) => Promises::NONE,
        }
    }

    fn may_open(&self, caller: &Caller, (base, path): (Vnode, &[u8]), flags: u32) -> Result<(), Error> {
        let promises = self.promises_of(caller.badge);
        let held = |flag: u32, needed: Promises| flags & flag == 0 || promises.meets(needed);
        let granted = held(READ, Promises::READ_PATH)
            && held(WRITE | TRUNCATE, Promises::WRITE_PATH)
            && held(CREATE, Promises::CREATE_PATH)
            && held(EXECUTE, Promises::PROGRAMS)
            && held(SEARCH, Promises::ANY_PATH);
        let (from_root, path) = match path.strip_prefix(b"/") {
            Some(rest) => (true, rest),
            None => (base == self.namespace.root(), path),
        };
        let common = |(needed, wanted, names): &(Promises, u32, &[&[u8]])| {
            promises.meets(*needed) && flags & !(wanted | NOFOLLOW) == 0 && names.contains(&path)
        };
        match granted || (from_root && COMMON_FILES.iter().any(common)) {
            true => Ok(()),
            false => Err(Error::NotPermitted),
        }
    }

    fn set_view(&mut self, h: HandleId, view: View) -> Result<(), Error> {
        let directories: Vec<Vnode> = view.directories().collect();
        self.table.set_view(h, view)?;
        directories.into_iter().for_each(|v| self.pin(v));
        self.release([]);
        Ok(())
    }

    fn change_view(
        &mut self,
        caller: &Caller,
        change: impl FnOnce(&Self, &View) -> Result<View, Error>,
    ) -> Result<(), Error> {
        let h = self.table.resolve(caller.badge)?;
        let view = self.table.view(h)?.unwrap_or_default();
        let changed = change(self, &view)?;
        self.set_view(h, changed)
    }

    fn settle_locks(&mut self) {
        let events = self.table.take_events();
        if events.iter().any(|event| matches!(event, Event::HandleClosed(_))) {
            let table = &self.table;
            self.drafts.retain(|badge| table.resolve(badge).is_ok());
        }
        self.sleepers.settle(&events);
        self.changes.settle(&events);
        self.locks.settle(events);
    }

    fn place(&self, caller: &Caller, offset: u64, access: Access) -> Result<(HandleId, Place), Error> {
        let (h, d) = self.file(caller, access)?;
        match d.object {
            Object::Node(node) => Ok((h, Place { node, offset })),
            _ => Err(Error::NotMappable),
        }
    }

    fn lock_owner(&self, h: HandleId, whole: bool) -> Result<LockOwner, Error> {
        match whole {
            true => self.table.description_id(h).map(LockOwner::Description),
            false => self.table.session_of(h).map(LockOwner::Session),
        }
    }

    fn permitted_lock(&self, caller: &Caller, wanted: &FileLock, whole: bool) -> Result<(HandleId, Lock), Error> {
        let (h, lock) = self.lock_request(caller, wanted, whole)?;
        let access = self.table.description(h)?.access;
        let allowed = match (whole, lock.exclusive) {
            (true, _) => access.read || access.write,
            (false, true) => access.write,
            (false, false) => access.read,
        };
        allowed.then_some((h, lock)).ok_or(Error::NoAccess)
    }

    fn lock_request(&self, caller: &Caller, wanted: &FileLock, whole: bool) -> Result<(HandleId, Lock), Error> {
        let (h, d) = self.resolve(caller)?;
        let Object::Node(node) = d.object else {
            return Err(Error::Invalid);
        };
        let range = match whole {
            true => Range::WHOLE,
            false => Range::new(wanted.start, wanted.length)?,
        };
        let lock = Lock {
            node,
            owner: self.lock_owner(h, whole)?,
            range,
            exclusive: wanted.exclusive,
            process: wanted.process,
            uid: self.table.credentials(h)?.uid,
        };
        Ok((h, lock))
    }

    fn reserve(&mut self, owner: HandleId) -> Result<(), Error> {
        let mut closed = Vec::new();
        let reserved = self.table.reserve(owner, &mut closed);
        self.release(closed);
        reserved
    }

    fn close_handle(&mut self, h: HandleId) {
        let closed = self.table.close(h);
        self.release(closed);
    }

    fn resolve(&self, caller: &Caller) -> Result<(HandleId, Description), Error> {
        let h = self.table.resolve(caller.badge)?;
        Ok((h, *self.table.description(h)?))
    }

    fn directory(&self, caller: &Caller) -> Result<Vnode, Error> {
        let (_, d) = self.resolve(caller)?;
        let Object::Node(v) = d.object else {
            return Err(Error::NotDirectory);
        };
        match self.namespace.kind(v)? {
            Kind::Directory => Ok(v),
            Kind::File | Kind::Character | Kind::Socket | Kind::Fifo | Kind::Symlink => Err(Error::NotDirectory),
        }
    }

    fn context(&self, caller: &Caller) -> Result<(Vnode, Viewer), Error> {
        let base = self.directory(caller)?;
        let h = self.table.resolve(caller.badge)?;
        Ok((base, self.table.viewer(h)?))
    }

    fn walk(&self, by: &Viewer, base: Vnode, path: &[u8], follow: Follow) -> Result<Vnode, Error> {
        match follow {
            Follow::Links => self.namespace.walk(by, base, path),
            Follow::NotLast => self.namespace.walk_link(by, base, path),
        }
    }

    fn target(&self, caller: &Caller, path: &[u8], follow: Follow) -> Result<(Vnode, Viewer), Error> {
        let (h, d) = self.resolve(caller)?;
        let by = self.table.viewer(h)?.needing(UNVEIL_WRITE);
        if !path.is_empty() {
            let (base, _) = self.context(caller)?;
            return Ok((self.walk(&by, base, path, follow)?, by));
        }
        match d.object {
            Object::Node(v) | Object::Fifo(Fifo { node: v, .. }) => Ok((v, by)),
            Object::Pipe(_) | Object::Pty(_) | Object::Socket(_) | Object::Counter(_) => Err(Error::Invalid),
        }
    }

    fn check_access(&self, caller: &Caller, path: &Path, wanted: u8, real: bool, follow: Follow) -> Result<(), Error> {
        let (base, by) = self.context(caller)?;
        let by = if real { by.into_real_user() } else { by };
        let by = by.needing(opening_needs(
            wanted & MAY_READ != 0,
            wanted & MAY_WRITE != 0,
            wanted & MAY_EXECUTE != 0,
        ));
        let v = self.walk(&by, base, path.as_slice(), follow)?;
        if wanted & MAY_WRITE != 0 {
            self.writable(v)?;
        }
        access::check(&by, &self.namespace.attributes(v)?, wanted)
    }

    fn writable(&self, v: Vnode) -> Result<(), Error> {
        match self.namespace.fs(v).usage().read_only {
            true => Err(Error::ReadOnly),
            false => Ok(()),
        }
    }

    fn attach_with(&mut self, token: Cap, credentials: Credentials) -> Result<Cap, Error> {
        let Cap::Slot(token) = token else {
            return Err(Error::Invalid);
        };
        let root = self.namespace.root();
        let description = Description {
            object: Object::Node(root),
            access: READ_ONLY,
            append: false,
            offset: 0,
        };
        let mut closed = Vec::new();
        let attached = self.table.attach(token, credentials, description, &mut closed);
        self.release(closed);
        let (cap, _) = attached?;
        self.pin(root);
        Ok(Cap::Slot(cap))
    }

    fn file(&self, caller: &Caller, need: Access) -> Result<(HandleId, Description), Error> {
        self.file_of(caller.badge, need)
    }

    fn file_of(&self, badge: usize, need: Access) -> Result<(HandleId, Description), Error> {
        let h = self.table.resolve(badge)?;
        let d = *self.table.description(h)?;
        if let Object::Node(v) = d.object
            && self.namespace.kind(v)? == Kind::Directory
        {
            return Err(Error::IsDirectory);
        }
        if (need.read && !d.access.read) || (need.write && !d.access.write) {
            return Err(Error::NoAccess);
        }
        Ok((h, d))
    }

    fn status_of(&self, v: Vnode) -> Result<Status, Error> {
        let a = self.namespace.attributes(v)?;
        Ok(status_from(self.stat_of(v)?, a.owner, a.times, a.version))
    }

    fn change_times(&mut self, caller: &Caller, path: &[u8], times: (Time, Time), follow: Follow) -> Result<(), Error> {
        let (accessed, modified) = times;
        let (v, by) = self.target(caller, path, follow)?;
        self.writable(v)?;
        let now = clock::now();
        let (a, m) = (wanted_time(accessed, now)?, wanted_time(modified, now)?);
        access::may_set_times(
            &by,
            &self.namespace.attributes(v)?,
            names_now(accessed) && names_now(modified),
        )?;
        self.namespace.fs_mut(v).set_times(v.node, a, m)?;
        self.changes.note(v, NODE_CHANGED);
        Ok(())
    }

    fn stat_of(&self, v: Vnode) -> Result<Stat, Error> {
        let a = self.namespace.fs(v).attributes(v.node)?;
        Ok(Stat {
            device: self.namespace.device(v),
            inode: v.node.0,
            kind: a.kind.wire(),
            mode: a.mode,
            links: a.links,
            size: a.size,
            blocks: a.blocks(),
        })
    }

    fn stat_of_pty(&self, end: PtyEnd) -> Stat {
        Stat {
            device: PTY_DEVICE,
            inode: end.index as u64 + 1,
            kind: Kind::Character.wire(),
            mode: PTY_MODE,
            links: 1,
            size: self.ptys.buffered(end),
            blocks: 0,
        }
    }

    fn pty_of(&self, caller: &Caller) -> Result<PtyEnd, Error> {
        match self.resolve(caller)?.1.object {
            Object::Pty(end) => Ok(end),
            _ => Err(Error::NotTerminal),
        }
    }

    fn open_pty(&mut self, owner: HandleId, end: Result<PtyEnd, Error>) -> Result<Cap, Error> {
        let end = end?;
        let description = Description {
            object: Object::Pty(end),
            access: READ_WRITE,
            append: false,
            offset: 0,
        };
        match self.table.open(owner, description) {
            Ok((cap, _)) => Ok(Cap::Slot(cap)),
            Err(e) => {
                self.ptys.close(end);
                Err(e)
            }
        }
    }

    fn stat_of_socket(&self, id: SocketId) -> Stat {
        Stat {
            device: SOCKET_DEVICE,
            inode: self.sockets.inode(id),
            kind: KIND_SOCKET,
            mode: SOCKET_MODE,
            links: 1,
            size: 0,
            blocks: 0,
        }
    }

    fn socket_of(&self, cap: Cap) -> Result<SocketId, Error> {
        let Cap::Badge(badge) = cap else {
            if let Cap::Slot(slot) = cap {
                let _ = space::destroy(slot);
            }
            return Err(Error::NotSocket);
        };
        let h = self.table.resolve(badge)?;
        match self.table.description(h)?.object {
            Object::Socket(id) => Ok(id),
            _ => Err(Error::NotSocket),
        }
    }

    fn own_socket(&self, caller: &Caller) -> Result<SocketId, Error> {
        match self.resolve(caller)?.1.object {
            Object::Socket(id) => Ok(id),
            _ => Err(Error::NotSocket),
        }
    }

    fn open_counter(&mut self, caller: &Caller, purpose: Purpose, initial: u64, access: Access) -> Result<Cap, Error> {
        let owner = self.table.resolve(caller.badge)?;
        self.reserve(owner)?;
        let id = self.counters.create(purpose, initial)?;
        let description = Description {
            object: Object::Counter(id),
            access,
            append: false,
            offset: 0,
        };
        let opened = self.table.open(owner, description);
        if opened.is_err() {
            self.counters.close(id);
        }
        opened.map(|(cap, _)| Cap::Slot(cap))
    }

    fn own_counter(&self, caller: &Caller) -> Result<CounterId, Error> {
        match self.resolve(caller)?.1.object {
            Object::Counter(id) => Ok(id),
            _ => Err(Error::Invalid),
        }
    }

    fn open_socket(&mut self, owner: HandleId, id: SocketId) -> Result<Cap, Error> {
        self.open_socket_handle(owner, id).map(|(cap, _)| cap)
    }

    fn open_socket_handle(&mut self, owner: HandleId, id: SocketId) -> Result<(Cap, HandleId), Error> {
        if let Err(e) = self.reserve(owner) {
            self.release([Object::Socket(id)]);
            return Err(e);
        }
        let description = Description {
            object: Object::Socket(id),
            access: READ_WRITE,
            append: false,
            offset: 0,
        };
        match self.table.open(owner, description) {
            Ok((cap, h)) => Ok((Cap::Slot(cap), h)),
            Err(e) => {
                self.release([Object::Socket(id)]);
                Err(e)
            }
        }
    }

    fn poll_socket(&mut self, id: SocketId, events: u16, watcher: Option<Watcher>) -> Result<u16, Error> {
        if self.sockets.is_listening(id) {
            return self.sockets.poll_listener(id, events, watcher);
        }
        let Ok(read) = self.sockets.incoming(id) else {
            watcher.into_iter().for_each(Watcher::discard);
            return Ok(READY_HANGUP);
        };
        let write = match self.sockets.outgoing(id) {
            Ok(end) => Some(end),
            Err(Error::NotConnected) if events & READY_WRITE != 0 => {
                watcher.into_iter().for_each(Watcher::discard);
                let readable = self.poll_ends((read, None), READY_READ, events & !READY_WRITE, None)?;
                return Ok(readable | READY_WRITE);
            }
            Err(_) => None,
        };
        self.poll_ends((read, write), READY_READ, events, watcher)
    }

    fn poll_ends(
        &mut self,
        (read, write): (Option<End>, Option<End>),
        without_reader: u16,
        events: u16,
        watcher: Option<Watcher>,
    ) -> Result<u16, Error> {
        let readable = match read {
            Some(end) => self.pipes.poll(end, events & !READY_WRITE, None)?,
            None => without_reader & events,
        };
        let writable = match write {
            Some(end) => self.pipes.poll(end, events & !READY_READ, None)?,
            None => 0,
        };
        let ready = readable | writable;
        let Some(w) = watcher else {
            return Ok(ready);
        };
        let reading = read.filter(|_| events & !READY_WRITE != 0);
        let writing = write.filter(|_| events & !READY_READ != 0);
        match (ready, reading, writing) {
            (0, Some(r), Some(w_end)) => {
                let Ok(copy) = space::mint(w.cap, Rights::WRITE, 0) else {
                    w.discard();
                    return Err(Error::NoMemory);
                };
                let copy = Watcher { cap: copy, ..w };
                match self.pipes.poll(w_end, events & !READY_READ, Some(copy)) {
                    Ok(_) => self.pipes.poll(r, events & !READY_WRITE, Some(w)),
                    Err(e) => {
                        w.discard();
                        Err(e)
                    }
                }
            }
            (0, Some(r), None) => self.pipes.poll(r, events & !READY_WRITE, Some(w)),
            (0, None, Some(w_end)) => self.pipes.poll(w_end, events & !READY_READ, Some(w)),
            _ => {
                w.discard();
                Ok(ready)
            }
        }
    }

    fn addressed(&self, caller: &Caller, path: &[u8]) -> Result<SocketId, Error> {
        let (base, by) = self.context(caller)?;
        let by = by.needing(UNVEIL_WRITE);
        let v = self.namespace.walk(&by, base, path)?;
        let attributes = self.namespace.attributes(v)?;
        if attributes.kind != Kind::Socket {
            return Err(Error::ConnectionRefused);
        }
        access::check(&by, &attributes, access::wanted(false, true))?;
        self.sockets.bound_at(v).ok_or(Error::ConnectionRefused)
    }

    fn serve_acceptors(&mut self, listener: SocketId) {
        while let Some((acceptor, owner, served)) = self.sockets.next_acceptor(listener) {
            acceptor.reply::<msg::accept>(self.open_socket(owner, served));
        }
    }

    fn stat_of_counter(&self, id: CounterId) -> Stat {
        Stat {
            device: COUNTER_DEVICE,
            inode: self.counters.inode(id),
            kind: KIND_FIFO,
            mode: PIPE_MODE,
            links: 1,
            size: 0,
            blocks: 0,
        }
    }

    fn stat_of_pipe(&self, end: End) -> Stat {
        Stat {
            device: PIPE_DEVICE,
            inode: self.pipes.inode(end),
            kind: KIND_FIFO,
            mode: PIPE_MODE,
            links: 1,
            size: self.pipes.buffered(end),
            blocks: 0,
        }
    }

    fn pin(&mut self, v: Vnode) {
        self.namespace.fs_mut(v).pin(v.node);
    }

    fn new_handle(
        &mut self,
        owner: HandleId,
        v: Vnode,
        access: Access,
        append: bool,
    ) -> Result<(Cap, HandleId), Error> {
        let description = Description {
            object: Object::Node(v),
            access,
            append,
            offset: 0,
        };
        self.pin(v);
        match self.table.open(owner, description) {
            Ok((cap, h)) => Ok((Cap::Slot(cap), h)),
            Err(e) => {
                self.namespace.fs_mut(v).unpin(v.node);
                Err(e)
            }
        }
    }

    fn open_fifo(&mut self, owner: HandleId, v: Vnode, access: Access, early: bool) -> Result<Cap, Error> {
        let fifo = self.fifos.open(&mut self.pipes, v, access, early)?;
        self.pin(v);
        let description = Description {
            object: Object::Fifo(fifo),
            access,
            append: false,
            offset: 0,
        };
        match self.table.open(owner, description) {
            Ok((cap, _)) => Ok(Cap::Slot(cap)),
            Err(e) => {
                self.release([Object::Fifo(fifo)]);
                Err(e)
            }
        }
    }

    fn create_in(&mut self, by: &Viewer, parent: &Parent, kind: Kind, mode: u16) -> Result<Vnode, Error> {
        self.namespace.check_change(by, parent, UNVEIL_CREATE)?;
        let dir = parent.dir;
        self.writable(dir)?;
        let attributes = self.namespace.attributes(dir)?;
        access::check(by, &attributes, MODIFY_DIRECTORY)?;
        let owner = access::created_owner(by, &attributes);
        let node = self
            .namespace
            .fs_mut(dir)
            .create(dir.node, parent.name, kind, mode & PERMISSION_BITS, owner)?;
        self.changes.note(dir, entry_events(kind));
        Ok(Vnode { mount: dir.mount, node })
    }

    fn create_target(
        &mut self,
        by: &Viewer,
        parent: &Parent,
        flags: u32,
        mode: u16,
        links: u32,
    ) -> Result<(Vnode, bool), Error> {
        match self.namespace.child(parent) {
            Ok(_) if flags & EXCLUSIVE != 0 => Err(Error::Exists),
            Ok(v) if flags & NOFOLLOW == 0 && self.namespace.kind(v)? == Kind::Symlink => {
                if links >= SYMLINK_LIMIT {
                    return Err(Error::Loop);
                }
                let target = self.namespace.followed_target(by, parent.dir, v)?;
                let through = self.namespace.walk_parent(by, parent.dir, &target)?;
                self.create_target(by, &through, flags, mode, links + 1)
            }
            Ok(v) => {
                let directory = self.namespace.attributes(parent.dir)?;
                access::may_reuse(by, &directory, &self.namespace.attributes(v)?)?;
                Ok((v, false))
            }
            Err(Error::NotFound) if parent.trailing_slash => Err(Error::IsDirectory),
            Err(Error::NotFound) => self.create_in(by, parent, Kind::File, mode).map(|v| (v, true)),
            Err(e) => Err(e),
        }
    }

    fn deletable(&self, by: &Viewer, parent: &Parent) -> Result<(), Error> {
        let directory = self.namespace.attributes(parent.dir)?;
        let victim = self.namespace.attributes(self.namespace.child(parent)?)?;
        access::may_delete(by, &directory, &victim)
    }

    fn read_through_window(&mut self, caller: &Caller, v: Vnode, offset: u64, count: u32) -> Result<u32, Error> {
        let window = self.windows.bound(caller.badge)?;
        let wanted = (count as usize).min(window.len());
        let got = self.namespace.fs(v).read(v.node, offset, &mut window[..wanted])?;
        Ok(got as u32)
    }

    fn read_into(&self, v: Vnode, offset: u64, count: u32) -> Result<Bytes<IO_BYTES>, Error> {
        let mut buf = [0u8; IO_BYTES];
        let wanted = (count as usize).min(IO_BYTES);
        let got = self.namespace.fs(v).read(v.node, offset, &mut buf[..wanted])?;
        Bytes::from_slice(&buf[..got]).ok_or(Error::Io)
    }

    fn removable(&self, parent: &Parent) -> Result<(), Error> {
        if is_dot(parent.name) {
            return Err(Error::Invalid);
        }
        if self.namespace.is_mount_point(parent.dir, parent.name) {
            return Err(Error::Busy);
        }
        Ok(())
    }

    fn change_owner_of(&mut self, caller: &Caller, path: &[u8], ids: (u32, u32), follow: Follow) -> Result<(), Error> {
        let (uid, gid) = ids;
        let (v, by) = self.target(caller, path, follow)?;
        self.writable(v)?;
        let attributes = self.namespace.attributes(v)?;
        let keep = |wanted: u32, current: u32| if wanted == KEEP_ID { current } else { wanted };
        let wanted = Owner {
            uid: keep(uid, attributes.owner.uid),
            gid: keep(gid, attributes.owner.gid),
        };
        let (owner, mode) = access::new_owner(&by, &attributes, wanted)?;
        self.namespace.fs_mut(v).set_owner(v.node, owner, mode)?;
        self.changes.note(v, NODE_CHANGED);
        Ok(())
    }

    fn hard_link(&mut self, caller: &Caller, names: (Path, Cap, Path), follow: Follow) -> Result<(), Error> {
        let (from, to_dir, to) = names;
        let to_base = self.other_directory(to_dir)?;
        let (base, by) = self.context(caller)?;
        let source = self.walk(&by, base, from.as_slice(), follow)?;
        let target = self.namespace.walk_parent(&by, to_base, to.as_slice())?;
        if by.is_veiled() {
            let named = self.namespace.walk_parent(&by, base, from.as_slice())?;
            self.namespace.check_move(&by, &named, &target)?;
        }
        self.namespace.check_change(&by, &target, UNVEIL_CREATE)?;
        self.removable(&target)?;
        if self.namespace.kind(source)? == Kind::Directory {
            return Err(Error::NotPermitted);
        }
        if source.mount != target.dir.mount {
            return Err(Error::CrossDevice);
        }
        access::may_link(&by, &self.namespace.attributes(source)?)?;
        self.writable(target.dir)?;
        match self.namespace.child(&target) {
            Ok(_) => return Err(Error::Exists),
            Err(Error::NotFound) => {}
            Err(e) => return Err(e),
        }
        access::check(&by, &self.namespace.attributes(target.dir)?, MODIFY_DIRECTORY)?;
        self.namespace
            .fs_mut(source)
            .hard_link(target.dir.node, target.name, source.node)?;
        self.changes.note(source, NODE_LINKED);
        self.changes.note(target.dir, NODE_WRITTEN);
        Ok(())
    }

    fn other_directory(&mut self, to_dir: Cap) -> Result<Vnode, Error> {
        match to_dir {
            Cap::Badge(badge) => self.directory(&Caller::new(badge)),
            Cap::Slot(slot) => {
                let _ = space::destroy(slot);
                Err(Error::BadHandle)
            }
        }
    }
}

impl Server for Vfs {
    fn attach(&mut self, caller: &Caller, token: Cap) -> Result<Cap, Error> {
        self.attach_as(caller, token, Credentials::ROOT)
    }

    fn attach_as(&mut self, caller: &Caller, token: Cap, credentials: Credentials) -> Result<Cap, Error> {
        if !trusted(caller) {
            if let Cap::Slot(slot) = token {
                let _ = space::destroy(slot);
            }
            return Err(Error::NotPermitted);
        }
        self.attach_with(token, credentials)
    }

    fn open_image(&mut self, caller: &Caller, handle: Cap) -> Result<Cap, Error> {
        let badge = match handle {
            Cap::Badge(badge) => badge,
            Cap::Slot(slot) => {
                let _ = space::destroy(slot);
                return Err(Error::BadHandle);
            }
        };
        if !trusted(caller) {
            return Err(Error::NotPermitted);
        }
        let (h, d) = self.resolve(&Caller::new(badge))?;
        let Object::Node(v) = d.object else {
            return Err(Error::Invalid);
        };
        if self.namespace.kind(v)? != Kind::File {
            return Err(Error::Invalid);
        }
        if self.namespace.options(v).no_execute {
            return Err(Error::PermissionDenied);
        }
        access::check(&*self.table.viewer(h)?, &self.namespace.attributes(v)?, LOOKUP)?;
        self.reserve(h)?;
        self.new_handle(h, v, READ_ONLY, false).map(|(cap, _)| cap)
    }

    fn image_status(&mut self, caller: &Caller, handle: Cap) -> Result<Status, Error> {
        let badge = match handle {
            Cap::Badge(badge) => badge,
            Cap::Slot(slot) => {
                let _ = space::destroy(slot);
                return Err(Error::BadHandle);
            }
        };
        if !trusted(caller) {
            return Err(Error::NotPermitted);
        }
        let (_, d) = self.resolve(&Caller::new(badge))?;
        let Object::Node(v) = d.object else {
            return Err(Error::Invalid);
        };
        let mut status = self.status_of(v)?;
        if self.namespace.options(v).no_set_id {
            status.mode &= !(SET_USER_ID | SET_GROUP_ID);
        }
        Ok(status)
    }

    fn set_credentials(&mut self, caller: &Caller, handle: Cap, credentials: Credentials) -> Result<(), Error> {
        let badge = match handle {
            Cap::Badge(badge) => badge,
            Cap::Slot(slot) => {
                let _ = space::destroy(slot);
                return Err(Error::BadHandle);
            }
        };
        if !trusted(caller) {
            return Err(Error::NotPermitted);
        }
        let h = self.table.resolve(badge)?;
        self.table.set_credentials(h, credentials)
    }

    fn restrict(&mut self, caller: &Caller, handle: Cap, promises: u32) -> Result<(), Error> {
        let badge = match handle {
            Cap::Badge(badge) => badge,
            Cap::Slot(slot) => {
                let _ = space::destroy(slot);
                return Err(Error::BadHandle);
            }
        };
        if !trusted(caller) {
            return Err(Error::NotPermitted);
        }
        let promises = Promises::from_bits(promises).ok_or(Error::Invalid)?;
        let h = self.table.resolve(badge)?;
        self.table.restrict(h, promises)
    }

    fn change_root(&mut self, caller: &Caller) -> Result<(), Error> {
        let (root, by) = self.context(caller)?;
        if !by.privileged() {
            return Err(Error::NotPermitted);
        }
        access::check(&by, &self.namespace.attributes(root)?, LOOKUP)?;
        self.change_view(caller, |_, view| Ok(view.with_root(root)))
    }

    fn unveil(&mut self, caller: &Caller, path: Path, permits: u8) -> Result<(), Error> {
        if permits & !UNVEIL_ALL != 0 {
            return Err(Error::Invalid);
        }
        let (base, by) = self.context(caller)?;
        self.change_view(caller, |vfs, view| {
            let place = vfs.namespace.place_of(&by, base, path.as_slice())?;
            view.with_opening(place, permits)
        })
    }

    fn seal_view(&mut self, caller: &Caller) -> Result<(), Error> {
        self.change_view(caller, |_, view| Ok(view.sealed()))
    }

    fn inherit_view(&mut self, caller: &Caller, child: Cap, parent: Cap, forked: bool) -> Result<(), Error> {
        let (Cap::Badge(child), Cap::Badge(parent)) = (child, parent) else {
            for cap in [child, parent] {
                if let Cap::Slot(slot) = cap {
                    let _ = space::destroy(slot);
                }
            }
            return Err(Error::BadHandle);
        };
        if !trusted(caller) {
            return Err(Error::NotPermitted);
        }
        let (child, parent) = (self.table.resolve(child)?, self.table.resolve(parent)?);
        let Some(view) = self.table.view(parent)? else {
            return Ok(());
        };
        let inherited = match forked {
            true => Some((*view).clone()),
            false => view.for_program(),
        };
        let Some(inherited) = inherited else {
            return Ok(());
        };
        if let Some(root) = inherited.root() {
            self.pin(root);
            let given = self.table.description_mut(child)?;
            let before = core::mem::replace(&mut given.object, Object::Node(root));
            self.release([before]);
        }
        self.set_view(child, inherited)
    }

    fn open(&mut self, caller: &Caller, path: Path, flags: u32, mode: u16) -> Result<Cap, Error> {
        let (base, by) = self.context(caller)?;
        self.may_open(caller, (base, path.as_slice()), flags)?;
        let owner = self.table.resolve(caller.badge)?;
        let access = Access {
            read: flags & READ != 0,
            write: flags & WRITE != 0,
        };
        let search = flags & SEARCH != 0;
        let execute = flags & EXECUTE != 0;
        let only =
            |kind: u32| flags & !NOFOLLOW & (READ | WRITE | CREATE | TRUNCATE | DIRECTORY | SEARCH | EXECUTE) == kind;
        let conflicting = (search && !only(SEARCH) && !only(SEARCH | DIRECTORY)) || (execute && !only(EXECUTE));
        if flags & !OPEN_FLAGS != 0 || conflicting || !(access.read || access.write || search || execute) {
            return Err(Error::Invalid);
        }
        if flags & TRUNCATE != 0 && !access.write {
            return Err(Error::NoAccess);
        }
        self.reserve(owner)?;
        let by = by.needing(opening_needs(access.read, access.write, execute));
        let path = path.as_slice();
        let (v, created) = if flags & CREATE != 0 {
            if flags & DIRECTORY != 0 {
                return Err(Error::Invalid);
            }
            let parent = self.namespace.walk_parent(&by, base, path)?;
            self.create_target(&by, &parent, flags, mode, 0)?
        } else {
            (self.walk(&by, base, path, Follow::of_open(flags))?, false)
        };
        if access.write {
            self.writable(v)?;
        }
        let attributes = self.namespace.attributes(v)?;
        match attributes.kind {
            Kind::Directory if access.write => return Err(Error::IsDirectory),
            Kind::Symlink => return Err(Error::Loop),
            Kind::Socket => return Err(Error::Invalid),
            Kind::File | Kind::Character | Kind::Fifo if flags & (DIRECTORY | SEARCH) != 0 => {
                return Err(Error::NotDirectory);
            }
            _ => {}
        }
        if execute && (attributes.kind != Kind::File || self.namespace.options(v).no_execute) {
            return Err(Error::PermissionDenied);
        }
        if search || execute {
            access::check(&by, &attributes, LOOKUP)?;
        } else if !created {
            access::check(&by, &attributes, access::wanted(access.read, access.write))?;
        }
        if v == self.devices.pty_master {
            let created = self.ptys.create(Owner {
                uid: by.uid,
                gid: by.gid,
            });
            return self.open_pty(owner, created);
        }
        if v.mount == self.devices.pts_mount
            && let Some(index) = crate::pts::index_of(v.node)
        {
            let opened = self.ptys.open_slave(index);
            return self.open_pty(owner, opened);
        }
        if attributes.kind == Kind::Fifo && (access.read || access.write) {
            return self.open_fifo(owner, v, access, flags & EARLY != 0);
        }
        let (cap, h) = self.new_handle(owner, v, access, flags & APPEND != 0)?;
        if flags & TRUNCATE != 0
            && let Err(e) = self.drop_set_id(h, v).and_then(|()| self.cut_node(v, 0))
        {
            self.close_handle(h);
            return Err(e);
        }
        Ok(cap)
    }

    fn duplicate(&mut self, caller: &Caller) -> Result<Cap, Error> {
        let h = self.table.resolve(caller.badge)?;
        self.reserve(h)?;
        self.table.duplicate(h).map(|(cap, _)| Cap::Slot(cap))
    }

    fn close(&mut self, caller: &Caller) -> Result<(), Error> {
        let h = self.table.resolve(caller.badge)?;
        self.windows.unbind(caller.badge);
        self.drafts.forget(caller.badge);
        self.close_handle(h);
        Ok(())
    }

    fn read(&mut self, caller: &Caller, count: u32) -> Result<Bytes<IO_BYTES>, Error> {
        self.read_waiting(caller, count, Wait::Block)
    }

    fn read_now(&mut self, caller: &Caller, count: u32) -> Result<Bytes<IO_BYTES>, Error> {
        self.read_waiting(caller, count, Wait::Never)
    }

    fn write(&mut self, caller: &Caller, data: Bytes<IO_BYTES>) -> Result<u32, Error> {
        self.write_waiting(caller, data, Wait::Block)
    }

    fn write_now(&mut self, caller: &Caller, data: Bytes<IO_BYTES>) -> Result<u32, Error> {
        self.write_waiting(caller, data, Wait::Never)
    }

    fn read_at(&mut self, caller: &Caller, offset: u64, count: u32) -> Result<Bytes<IO_BYTES>, Error> {
        let (_, d) = self.file(caller, READ_ONLY)?;
        self.read_into(seekable(&d)?, offset, count)
    }

    fn window_page(&mut self, caller: &Caller, index: u8) -> Result<Cap, Error> {
        let need = match self.resolve(caller)?.1.access.read {
            true => READ_ONLY,
            false => WRITE_ONLY,
        };
        let (h, d) = self.file(caller, need)?;
        seekable(&d)?;
        let session = self.table.session_of(h)?;
        let table = &self.table;
        self.windows
            .page(caller.badge, session, Holder::File, index, |badge| {
                table.resolve(badge).is_ok()
            })
            .map(Cap::Slot)
    }

    fn process_window_page(&mut self, caller: &Caller, index: u8) -> Result<Cap, Error> {
        let (h, _) = self.resolve(caller)?;
        let session = self.table.session_of(h)?;
        let table = &self.table;
        self.windows
            .page(caller.badge, session, Holder::Process, index, |badge| {
                table.resolve(badge).is_ok()
            })
            .map(Cap::Slot)
    }

    fn read_shared(&mut self, caller: &Caller, file: Cap, count: u32) -> Result<u32, Error> {
        let (h, d) = self.file_of(named_handle(file)?, READ_ONLY)?;
        let got = self.read_through_window(caller, seekable(&d)?, d.offset, count)?;
        self.table.description_mut(h)?.offset = d.offset + u64::from(got);
        Ok(got)
    }

    fn read_shared_at(&mut self, caller: &Caller, file: Cap, offset: u64, count: u32) -> Result<u32, Error> {
        let (_, d) = self.file_of(named_handle(file)?, READ_ONLY)?;
        self.read_through_window(caller, seekable(&d)?, offset, count)
    }

    fn read_window_at(&mut self, caller: &Caller, offset: u64, count: u32) -> Result<u32, Error> {
        let (_, d) = self.file(caller, READ_ONLY)?;
        self.read_through_window(caller, seekable(&d)?, offset, count)
    }

    fn read_window(&mut self, caller: &Caller, count: u32) -> Result<u32, Error> {
        let (h, d) = self.file(caller, READ_ONLY)?;
        let got = self.read_through_window(caller, seekable(&d)?, d.offset, count)?;
        self.table.description_mut(h)?.offset = d.offset + u64::from(got);
        Ok(got)
    }

    fn write_window(&mut self, caller: &Caller, count: u32) -> Result<u32, Error> {
        let (h, d) = self.file(caller, WRITE_ONLY)?;
        let v = seekable(&d)?;
        self.with_staged(caller, count, |vfs, data| {
            vfs.write_onward((h, d.append, d.offset), v, data)
        })
    }

    fn write_window_at(&mut self, caller: &Caller, offset: u64, count: u32) -> Result<u32, Error> {
        let (h, d) = self.file(caller, WRITE_ONLY)?;
        let v = seekable(&d)?;
        self.drop_set_id(h, v)?;
        self.with_staged(caller, count, |vfs, data| {
            vfs.write_node(v, offset, data).map(|written| written as u32)
        })
    }

    fn write_at(&mut self, caller: &Caller, offset: u64, data: Bytes<IO_BYTES>) -> Result<u32, Error> {
        let (h, d) = self.file(caller, WRITE_ONLY)?;
        let v = seekable(&d)?;
        self.drop_set_id(h, v)?;
        let written = self.write_node(v, offset, data.as_slice())?;
        Ok(written as u32)
    }

    fn seek(&mut self, caller: &Caller, offset: i64, whence: u8) -> Result<u64, Error> {
        let (h, d) = self.resolve(caller)?;
        let v = seekable(&d)?;
        let base = match whence {
            SEEK_SET => 0,
            SEEK_CUR => d.offset,
            SEEK_END => self.namespace.fs(v).attributes(v.node)?.size,
            _ => return Err(Error::Invalid),
        };
        let target = i128::from(base) + i128::from(offset);
        let target = u64::try_from(target)
            .ok()
            .filter(|&t| t <= i64::MAX as u64)
            .ok_or(Error::Invalid)?;
        self.table.description_mut(h)?.offset = target;
        Ok(target)
    }

    fn stat(&mut self, caller: &Caller) -> Result<Stat, Error> {
        let (_, d) = self.resolve(caller)?;
        match d.object {
            Object::Node(v) | Object::Fifo(Fifo { node: v, .. }) => self.stat_of(v),
            Object::Pipe(end) => Ok(self.stat_of_pipe(end)),
            Object::Pty(end) => Ok(self.stat_of_pty(end)),
            Object::Socket(id) => Ok(self.stat_of_socket(id)),
            Object::Counter(id) => Ok(self.stat_of_counter(id)),
        }
    }

    fn stat_at(&mut self, caller: &Caller, path: Path) -> Result<Stat, Error> {
        let (base, by) = self.context(caller)?;
        let v = self.namespace.walk(&by, base, path.as_slice())?;
        self.stat_of(v)
    }

    fn status(&mut self, caller: &Caller) -> Result<Status, Error> {
        let (_, d) = self.resolve(caller)?;
        match d.object {
            Object::Node(v) | Object::Fifo(Fifo { node: v, .. }) => self.status_of(v),
            Object::Pipe(end) => Ok(status_from(self.stat_of_pipe(end), PIPE_OWNER, Times::default(), 0)),
            Object::Pty(end) => Ok(status_from(self.stat_of_pty(end), PIPE_OWNER, Times::default(), 0)),
            Object::Socket(id) => Ok(status_from(self.stat_of_socket(id), PIPE_OWNER, Times::default(), 0)),
            Object::Counter(id) => Ok(status_from(self.stat_of_counter(id), PIPE_OWNER, Times::default(), 0)),
        }
    }

    fn status_at(&mut self, caller: &Caller, path: Path) -> Result<Status, Error> {
        let (base, by) = self.context(caller)?;
        let v = self.namespace.walk(&by, base, path.as_slice())?;
        self.status_of(v)
    }

    fn map_page(&mut self, caller: &Caller, index: u64, writable: bool) -> Result<Cap, Error> {
        let need = Access {
            read: true,
            write: writable,
        };
        let (h, d) = self.file(caller, need)?;
        let Object::Node(v) = d.object else {
            return Err(Error::NotMappable);
        };
        if writable {
            self.drop_set_id(h, v)?;
        }
        self.namespace
            .fs_mut(v)
            .lend_page(v.node, index, writable)
            .map(Cap::Slot)
    }

    fn seals(&mut self, caller: &Caller) -> Result<u8, Error> {
        match self.resolve(caller)?.1.object {
            Object::Node(v) => self.namespace.fs(v).seals(v.node),
            _ => Err(Error::Invalid),
        }
    }

    fn add_seals(&mut self, caller: &Caller, seals: u8) -> Result<(), Error> {
        if seals & !EVERY_SEAL != 0 {
            return Err(Error::Invalid);
        }
        let v = self.sealed_node(caller, WRITE_ONLY)?;
        self.namespace.fs_mut(v).add_seals(v.node, seals)
    }

    fn permit_seals(&mut self, caller: &Caller) -> Result<(), Error> {
        let v = self.sealed_node(caller, READ_WRITE)?;
        self.namespace.fs_mut(v).permit_seals(v.node)
    }

    fn hold_size(&mut self, caller: &Caller) -> Result<(), Error> {
        let v = self.sealed_node(caller, READ_ONLY)?;
        self.namespace.fs_mut(v).hold_size(v.node)
    }

    fn sync(&mut self, caller: &Caller) -> Result<(), Error> {
        let (_, d) = self.resolve(caller)?;
        match d.object {
            Object::Node(v) => self.namespace.fs_mut(v).sync(v.node),
            Object::Pipe(_) | Object::Fifo(_) | Object::Pty(_) | Object::Socket(_) | Object::Counter(_) => {
                Err(Error::Invalid)
            }
        }
    }

    fn sync_all(&mut self, caller: &Caller) -> Result<(), Error> {
        self.resolve(caller)?;
        self.namespace.sync_all()
    }

    fn set_times(&mut self, caller: &Caller, accessed: Time, modified: Time) -> Result<(), Error> {
        self.change_times(caller, b"", (accessed, modified), Follow::Links)
    }

    fn set_times_at(&mut self, caller: &Caller, path: Path, accessed: Time, modified: Time) -> Result<(), Error> {
        if path.as_slice().is_empty() {
            return Err(Error::NotFound);
        }
        self.change_times(caller, path.as_slice(), (accessed, modified), Follow::Links)
    }

    fn set_times_link(&mut self, caller: &Caller, path: Path, accessed: Time, modified: Time) -> Result<(), Error> {
        if path.as_slice().is_empty() {
            return Err(Error::NotFound);
        }
        self.change_times(caller, path.as_slice(), (accessed, modified), Follow::NotLast)
    }

    fn change_mode(&mut self, caller: &Caller, path: Path, mode: u16) -> Result<(), Error> {
        let (v, by) = self.target(caller, path.as_slice(), Follow::Links)?;
        self.writable(v)?;
        let attributes = self.namespace.attributes(v)?;
        let mode = access::new_mode(&by, &attributes, mode & PERMISSION_BITS)?;
        self.namespace.fs_mut(v).set_mode(v.node, mode)?;
        self.changes.note(v, NODE_CHANGED);
        Ok(())
    }

    fn change_owner(&mut self, caller: &Caller, path: Path, uid: u32, gid: u32) -> Result<(), Error> {
        self.change_owner_of(caller, path.as_slice(), (uid, gid), Follow::Links)
    }

    fn change_owner_link(&mut self, caller: &Caller, path: Path, uid: u32, gid: u32) -> Result<(), Error> {
        if path.as_slice().is_empty() {
            return Err(Error::NotFound);
        }
        self.change_owner_of(caller, path.as_slice(), (uid, gid), Follow::NotLast)
    }

    fn access(&mut self, caller: &Caller, path: Path, wanted: u8, real: bool) -> Result<(), Error> {
        self.check_access(caller, &path, wanted, real, Follow::Links)
    }

    fn access_link(&mut self, caller: &Caller, path: Path, wanted: u8, real: bool) -> Result<(), Error> {
        self.check_access(caller, &path, wanted, real, Follow::NotLast)
    }

    fn truncate(&mut self, caller: &Caller, length: u64) -> Result<(), Error> {
        let (h, d) = self.file(caller, WRITE_ONLY)?;
        let Object::Node(v) = d.object else {
            return Err(Error::Invalid);
        };
        if length > i64::MAX as u64 {
            return Err(Error::Invalid);
        }
        self.drop_set_id(h, v)?;
        self.cut_node(v, length)
    }

    fn read_dir(&mut self, caller: &Caller, cookie: u64) -> Result<Option<DirEntry>, Error> {
        let dir = self.directory(caller)?;
        let (_, d) = self.resolve(caller)?;
        if !d.access.read {
            return Err(Error::NoAccess);
        }
        let dot = |name: &[u8], v: Vnode, next: u64| DirEntry {
            inode: v.node.0,
            kind: Kind::Directory.wire(),
            name: Name::from_slice(name).unwrap_or_default(),
            next,
        };
        match cookie {
            0 => Ok(Some(dot(b".", dir, 1))),
            1 => Ok(Some(dot(b"..", self.namespace.parent(dir)?, 2))),
            _ => Ok(self.namespace.fs(dir).entry(dir.node, cookie - 2)?.map(|e| DirEntry {
                inode: e.node.0,
                kind: e.kind.wire(),
                name: e.name,
                next: e.next + 2,
            })),
        }
    }

    fn make_dir(&mut self, caller: &Caller, path: Path, mode: u16) -> Result<(), Error> {
        let (base, by) = self.context(caller)?;
        let parent = self.namespace.walk_parent(&by, base, path.as_slice())?;
        if is_dot(parent.name) || self.namespace.child(&parent).is_ok() {
            return Err(Error::Exists);
        }
        self.create_in(&by, &parent, Kind::Directory, mode).map(|_| ())
    }

    fn make_fifo(&mut self, caller: &Caller, path: Path, mode: u16) -> Result<(), Error> {
        let (base, by) = self.context(caller)?;
        let parent = self.namespace.walk_parent(&by, base, path.as_slice())?;
        if is_dot(parent.name) || self.namespace.child(&parent).is_ok() {
            return Err(Error::Exists);
        }
        if parent.trailing_slash {
            return Err(Error::NotFound);
        }
        self.create_in(&by, &parent, Kind::Fifo, mode).map(|_| ())
    }

    fn remove(&mut self, caller: &Caller, path: Path, directory: bool) -> Result<(), Error> {
        let (base, by) = self.context(caller)?;
        let parent = self.namespace.walk_parent(&by, base, path.as_slice())?;
        self.namespace.check_change(&by, &parent, UNVEIL_CREATE)?;
        self.removable(&parent)?;
        self.writable(parent.dir)?;
        self.deletable(&by, &parent)?;
        let dir = parent.dir;
        let fs = self.namespace.fs_mut(dir);
        let node = fs.lookup(dir.node, parent.name)?;
        let kind = fs.attributes(node)?.kind;
        match (kind, directory) {
            (Kind::File | Kind::Character | Kind::Socket | Kind::Symlink, true) => return Err(Error::NotDirectory),
            (Kind::File | Kind::Character | Kind::Socket | Kind::Symlink, false) if parent.trailing_slash => {
                return Err(Error::NotDirectory);
            }
            (Kind::Directory, false) => return Err(Error::IsDirectory),
            _ => {}
        }
        fs.remove(dir.node, parent.name)?;
        self.changes.note(Vnode { mount: dir.mount, node }, NODE_DELETED);
        self.changes.note(dir, entry_events(kind));
        Ok(())
    }

    fn rename(&mut self, caller: &Caller, from: Path, to_dir: Cap, to: Path) -> Result<(), Error> {
        self.move_entry(caller, from, to_dir, to, Existing::Replace)
    }

    fn rename_new(&mut self, caller: &Caller, from: Path, to_dir: Cap, to: Path) -> Result<(), Error> {
        self.move_entry(caller, from, to_dir, to, Existing::Keep)
    }

    fn link(&mut self, caller: &Caller, from: Path, to_dir: Cap, to: Path) -> Result<(), Error> {
        self.hard_link(caller, (from, to_dir, to), Follow::NotLast)
    }

    fn link_resolved(&mut self, caller: &Caller, from: Path, to_dir: Cap, to: Path) -> Result<(), Error> {
        self.hard_link(caller, (from, to_dir, to), Follow::Links)
    }

    fn symlink(&mut self, caller: &Caller, target: Path, path: Path) -> Result<(), Error> {
        let (base, by) = self.context(caller)?;
        let parent = self.namespace.walk_parent(&by, base, path.as_slice())?;
        if is_dot(parent.name) || self.namespace.child(&parent).is_ok() {
            return Err(Error::Exists);
        }
        if parent.trailing_slash {
            return Err(Error::NotFound);
        }
        self.namespace.check_change(&by, &parent, UNVEIL_CREATE)?;
        let dir = parent.dir;
        self.writable(dir)?;
        let attributes = self.namespace.attributes(dir)?;
        access::check(&by, &attributes, MODIFY_DIRECTORY)?;
        let owner = access::created_owner(&by, &attributes);
        self.namespace
            .fs_mut(dir)
            .symlink(dir.node, parent.name, target.as_slice(), owner)?;
        self.changes.note(dir, NODE_WRITTEN);
        Ok(())
    }

    fn read_link(&mut self, caller: &Caller, path: Path) -> Result<Path, Error> {
        let (base, by) = self.context(caller)?;
        let v = self.namespace.walk_link(&by, base, path.as_slice())?;
        let target = self.namespace.link_target(v)?;
        Path::from_slice(&target).ok_or(Error::NameTooLong)
    }

    fn status_link(&mut self, caller: &Caller, path: Path) -> Result<Status, Error> {
        let (base, by) = self.context(caller)?;
        let v = self.namespace.walk_link(&by, base, path.as_slice())?;
        self.status_of(v)
    }

    fn fs_stat(&mut self, caller: &Caller) -> Result<FsStat, Error> {
        let (_, d) = self.resolve(caller)?;
        let Object::Node(v) = d.object else {
            return Err(Error::Invalid);
        };
        Ok(self.namespace.fs(v).usage())
    }

    fn mounted(&mut self, caller: &Caller, index: u32) -> Result<Option<Mounted>, Error> {
        self.resolve(caller)?;
        Ok(self.namespace.mounted(index as usize))
    }

    fn lock(&mut self, caller: &Caller, wanted: FileLock, whole: bool, wait: bool) -> Result<(), Error> {
        let (h, lock) = self.permitted_lock(caller, &wanted, whole)?;
        let wait = if wait { Wait::Block } else { Wait::Never };
        self.locks.acquire(caller, h, lock, wait)
    }

    fn await_lock(
        &mut self,
        caller: &Caller,
        wanted: FileLock,
        whole: bool,
        ticket: u64,
        signal: Cap,
    ) -> Result<bool, Error> {
        let Cap::Slot(signal) = signal else {
            return Err(Error::Invalid);
        };
        match self.permitted_lock(caller, &wanted, whole) {
            Ok((h, lock)) => self.locks.acquire_later(h, lock, ticket, signal),
            Err(e) => {
                let _ = space::destroy(signal);
                Err(e)
            }
        }
    }

    fn leave_lock(&mut self, caller: &Caller, ticket: u64) -> Result<bool, Error> {
        let h = self.table.resolve(caller.badge)?;
        Ok(self.locks.leave(h, ticket))
    }

    fn unlock(&mut self, caller: &Caller, start: u64, length: u64, whole: bool) -> Result<(), Error> {
        let wanted = FileLock {
            start,
            length,
            ..FileLock::default()
        };
        let (_, lock) = self.lock_request(caller, &wanted, whole)?;
        self.locks.release(lock.node, lock.owner, lock.range);
        Ok(())
    }

    fn lock_obstacle(&mut self, caller: &Caller, wanted: FileLock) -> Result<Option<FileLock>, Error> {
        let (_, lock) = self.lock_request(caller, &wanted, false)?;
        Ok(self.locks.obstacle(&lock))
    }

    fn sleep(&mut self, caller: &Caller, offset: u64, ticket: u64, signal: Cap) -> Result<(), Error> {
        let Cap::Slot(signal) = signal else {
            return Err(Error::Invalid);
        };
        let sleeper = self
            .place(caller, offset, READ_ONLY)
            .and_then(|(h, place)| Ok((place, (h, self.table.credentials(h)?.uid))));
        match sleeper {
            Ok((place, by)) => self.sleepers.enter(place, by, ticket, signal),
            Err(e) => {
                let _ = space::destroy(signal);
                Err(e)
            }
        }
    }

    fn leave(&mut self, caller: &Caller, ticket: u64) -> Result<bool, Error> {
        let h = self.table.resolve(caller.badge)?;
        Ok(self.sleepers.leave(h, ticket))
    }

    fn wake(&mut self, caller: &Caller, offset: u64, limit: u32) -> Result<u32, Error> {
        let (_, place) = self.place(caller, offset, READ_ONLY)?;
        Ok(self.sleepers.wake(place, limit))
    }

    fn mount_options(&mut self, caller: &Caller) -> Result<MountOptions, Error> {
        let (_, d) = self.resolve(caller)?;
        match d.object {
            Object::Node(v) | Object::Fifo(Fifo { node: v, .. }) => Ok(self.namespace.options(v)),
            _ => Err(Error::Invalid),
        }
    }

    fn claim(&mut self, caller: &Caller, handle: Cap) -> Result<(), Error> {
        let by = self.table.resolve(caller.badge)?;
        match handle {
            Cap::Badge(badge) => {
                let h = self.table.resolve(badge)?;
                self.table.claim(h, by)?;
                self.settle_locks();
                Ok(())
            }
            Cap::Slot(slot) => {
                let _ = space::destroy(slot);
                Err(Error::BadHandle)
            }
        }
    }

    fn terminal_get(&mut self, caller: &Caller) -> Result<Termios, Error> {
        let end = self.pty_of(caller)?;
        self.ptys.attributes(end)
    }

    fn terminal_set(&mut self, caller: &Caller, attributes: Termios, flush: bool) -> Result<(), Error> {
        let end = self.pty_of(caller)?;
        self.ptys.configure(end, attributes, flush)
    }

    fn terminal_size(&mut self, caller: &Caller) -> Result<(u16, u16), Error> {
        let end = self.pty_of(caller)?;
        self.ptys.size(end)
    }

    fn terminal_attach(&mut self, caller: &Caller, signaler: Cap) -> Result<(), Error> {
        let Cap::Slot(slot) = signaler else {
            return Err(Error::Invalid);
        };
        match self.pty_of(caller) {
            Ok(end) if end.side == Side::Slave && leads_to(slot, proc::SERVICE) => self.ptys.attach(end, slot),
            Ok(end) if end.side == Side::Slave => {
                let _ = space::destroy(slot);
                Err(Error::NotPermitted)
            }
            other => {
                let _ = space::destroy(slot);
                other.and(Err(Error::NotTerminal))
            }
        }
    }

    fn terminal_set_group(&mut self, caller: &Caller, group: u64) -> Result<(), Error> {
        let end = self.pty_of(caller)?;
        self.ptys.set_foreground(end, group)
    }

    fn terminal_group(&mut self, caller: &Caller) -> Result<u64, Error> {
        let end = self.pty_of(caller)?;
        self.ptys.foreground(end)
    }

    fn terminal_resize(&mut self, caller: &Caller, rows: u16, columns: u16) -> Result<(), Error> {
        let end = self.pty_of(caller)?;
        self.ptys.resize(end, rows, columns)
    }

    fn terminal_number(&mut self, caller: &Caller) -> Result<u32, Error> {
        Ok(self.pty_of(caller)?.index as u32)
    }

    fn reap(&mut self, _: &Caller) -> Result<u32, Error> {
        let mut closed = Vec::new();
        let ended = self.table.reap(&mut closed);
        self.release(closed);
        Ok(ended as u32)
    }

    fn poll(&mut self, caller: &Caller, events: u16, signal: Option<Cap>) -> Result<u16, Error> {
        let watcher = match signal {
            Some(Cap::Slot(cap)) => Some(Watcher {
                owner: caller.badge,
                cap,
            }),
            Some(Cap::Badge(_)) => return Err(Error::Invalid),
            None => None,
        };
        let described = self.resolve(caller);
        match described.map(|(_, d)| d) {
            Ok(Description {
                object: Object::Pipe(end),
                ..
            }) => self.pipes.poll(end, events, watcher),
            Ok(Description {
                object: Object::Fifo(fifo),
                ..
            }) => self.poll_ends((fifo.read, fifo.write), 0, events, watcher),
            Ok(Description {
                object: Object::Pty(end),
                ..
            }) => self.ptys.poll(end, events, watcher),
            Ok(Description {
                object: Object::Socket(id),
                ..
            }) => self.poll_socket(id, events, watcher),
            Ok(Description {
                object: Object::Counter(id),
                ..
            }) => self.counters.poll(id, events, watcher),
            other => {
                watcher.into_iter().for_each(Watcher::discard);
                let d = other?;
                let readable = if d.access.read { READY_READ } else { 0 };
                let writable = if d.access.write { READY_WRITE } else { 0 };
                Ok((readable | writable) & events)
            }
        }
    }

    fn waiting(&mut self, caller: &Caller) -> Result<(u32, u32), Error> {
        let (_, d) = self.resolve(caller)?;
        let mut held = |end: Option<End>| end.map_or(0, |end| self.pipes.waiting(end));
        let (readable, writable) = match d.object {
            Object::Pipe(end) => match end.side {
                crate::pipe::Side::Read => (held(Some(end)), 0),
                crate::pipe::Side::Write => (0, held(Some(end))),
            },
            Object::Fifo(fifo) => (held(fifo.read), held(fifo.write)),
            Object::Socket(id) => match self.sockets.backlog(id) {
                Some(connections) => (connections, 0),
                None => (
                    held(self.sockets.incoming(id).ok().flatten()),
                    held(self.sockets.outgoing(id).ok()),
                ),
            },
            Object::Pty(end) => self.ptys.waiting(end)?,
            Object::Counter(id) => match self.counters.poll(id, READY_READ, None)? {
                0 => (0, COUNTER_BYTES),
                _ => (COUNTER_BYTES, COUNTER_BYTES),
            },
            Object::Node(v) => {
                let left = self.namespace.attributes(v)?.size.saturating_sub(d.offset);
                (usize::try_from(left).unwrap_or(usize::MAX), IO_BYTES)
            }
        };
        let shown = |count: usize| u32::try_from(count).unwrap_or(i32::MAX as u32);
        Ok((shown(readable), shown(writable)))
    }

    fn node_events(
        &mut self,
        caller: &Caller,
        since: u64,
        wanted: u16,
        signal: Option<Cap>,
    ) -> Result<(u64, u16), Error> {
        let watcher = match signal {
            Some(Cap::Slot(cap)) => Some(Watcher {
                owner: caller.badge,
                cap,
            }),
            Some(Cap::Badge(_)) => return Err(Error::Invalid),
            None => None,
        };
        let watched = self.resolve(caller).and_then(|(h, d)| match d.object {
            Object::Node(v) => Ok(((v, self.table.description_id(h)?), self.table.credentials(h)?.uid)),
            _ => Err(Error::Unsupported),
        });
        match watched {
            Ok((watched, uid)) => self.changes.poll(watched, uid, since, wanted, watcher),
            Err(e) => {
                watcher.into_iter().for_each(Watcher::discard);
                Err(e)
            }
        }
    }

    fn pipe(&mut self, caller: &Caller) -> Result<(Cap, Cap), Error> {
        let owner = self.table.resolve(caller.badge)?;
        self.reserve(owner)?;
        let (read, write) = self.pipes.create(Framing::Bytes);
        let reader = match self.table.open(owner, pipe_description(read, READ_ONLY)) {
            Ok((cap, h)) => (cap, h),
            Err(e) => {
                self.pipes.close(read);
                self.pipes.close(write);
                return Err(e);
            }
        };
        self.reserve(owner)
            .and_then(|_| self.table.open(owner, pipe_description(write, WRITE_ONLY)))
            .map(|(cap, _)| (Cap::Slot(reader.0), Cap::Slot(cap)))
            .inspect_err(|_| {
                self.close_handle(reader.1);
                self.pipes.close(write);
            })
    }

    fn socket_pair(&mut self, caller: &Caller) -> Result<(Cap, Cap), Error> {
        self.socket_pair_of_kind(caller, SOCKET_STREAM)
    }

    fn socket_pair_of_kind(&mut self, caller: &Caller, kind: u8) -> Result<(Cap, Cap), Error> {
        let kind = SocketKind::from_wire(kind)?;
        let owner = self.table.resolve(caller.badge)?;
        let own = self.table.credentials(owner)?;
        let (a, b) = self.sockets.pair(kind, &mut self.pipes, [own, own]);
        let (first, first_handle) = match self.open_socket_handle(owner, a) {
            Ok(opened) => opened,
            Err(e) => {
                self.release([Object::Socket(b)]);
                return Err(e);
            }
        };
        match self.open_socket(owner, b) {
            Ok(second) => Ok((first, second)),
            Err(e) => {
                self.close_handle(first_handle);
                Err(e)
            }
        }
    }

    fn socket(&mut self, caller: &Caller) -> Result<Cap, Error> {
        self.socket_of_kind(caller, SOCKET_STREAM)
    }

    fn socket_of_kind(&mut self, caller: &Caller, kind: u8) -> Result<Cap, Error> {
        let kind = SocketKind::from_wire(kind)?;
        let owner = self.table.resolve(caller.badge)?;
        let id = self.sockets.create(kind, &mut self.pipes);
        self.open_socket(owner, id)
    }

    fn make_counter(&mut self, caller: &Caller, initial: u64, semaphore: bool) -> Result<Cap, Error> {
        let purpose = match semaphore {
            true => Purpose::Semaphore,
            false => Purpose::Sum,
        };
        self.open_counter(caller, purpose, initial, READ_WRITE)
    }

    fn make_timer(&mut self, caller: &Caller, realtime: bool) -> Result<Cap, Error> {
        self.open_counter(caller, Purpose::Timer { realtime }, 0, READ_ONLY)
    }

    fn set_alarm(&mut self, caller: &Caller, alarm: Alarm) -> Result<Alarm, Error> {
        let id = self.own_counter(caller)?;
        self.counters.set_alarm(id, alarm)
    }

    fn alarm(&mut self, caller: &Caller) -> Result<(Alarm, bool), Error> {
        let id = self.own_counter(caller)?;
        self.counters.alarm(id)
    }

    fn set_append(&mut self, caller: &Caller, enabled: bool) -> Result<(), Error> {
        let (h, _) = self.resolve(caller)?;
        self.table.description_mut(h)?.append = enabled;
        Ok(())
    }

    fn socket_kind(&mut self, caller: &Caller) -> Result<(u8, bool), Error> {
        let id = self.own_socket(caller)?;
        Ok((self.sockets.kind(id)?.wire(), self.sockets.is_listening(id)))
    }

    fn socket_name(&mut self, caller: &Caller, peer: bool) -> Result<LocalName, Error> {
        let id = self.own_socket(caller)?;
        self.sockets.name(id, peer)
    }

    fn peek(&mut self, caller: &Caller, offset: u32, count: u32) -> Result<Bytes<IO_BYTES>, Error> {
        let id = self.own_socket(caller)?;
        match self.sockets.incoming(id)? {
            Some(end) => self.pipes.peek(end, offset, count),
            None => Ok(Bytes::new()),
        }
    }

    fn stage_message(&mut self, caller: &Caller, part: Bytes<IO_BYTES>, first: bool) -> Result<(), Error> {
        self.own_socket(caller)?;
        self.drafts.stage(caller.badge, part.as_slice(), first).map_err(refused)
    }

    fn send_message(&mut self, caller: &Caller, last: Bytes<IO_BYTES>, staged: bool, wait: bool) -> Result<u32, Error> {
        let id = self.own_socket(caller)?;
        let message = self
            .drafts
            .finish(caller.badge, last.as_slice(), staged)
            .map_err(refused)?;
        let end = self.sockets.outgoing(id)?;
        let sender = self.sockets.name(id, false)?;
        self.pipes.write(end, caller, &message, sender, waiting(wait))
    }

    fn send_message_to(
        &mut self,
        caller: &Caller,
        socket: Cap,
        path: LocalName,
        last: Bytes<IO_BYTES>,
        staged: bool,
        wait: bool,
    ) -> Result<u32, Error> {
        let id = self.socket_of(socket)?;
        let Cap::Badge(owner) = socket else {
            return Err(Error::NotSocket);
        };
        let message = self.drafts.finish(owner, last.as_slice(), staged).map_err(refused)?;
        if self.sockets.kind(id)? != SocketKind::Datagram {
            return Err(Error::AlreadyConnected);
        }
        let target = self.addressed(caller, path.as_slice())?;
        let end = self.sockets.inbox_of(target)?;
        let sender = self.sockets.name(id, false)?;
        self.pipes.write(end, caller, &message, sender, waiting(wait))
    }

    fn receive_message(
        &mut self,
        caller: &Caller,
        count: u32,
        keep: bool,
    ) -> Result<(Bytes<IO_BYTES>, u32, LocalName), Error> {
        let id = self.own_socket(caller)?;
        let Some(end) = self.sockets.incoming(id)? else {
            return Ok((Bytes::new(), 0, LocalName::new()));
        };
        let message = self.pipes.receive(end, keep)?;
        let first = self.drafts.hand_out(caller.badge, &message.data, count as usize);
        Ok((first, message.data.len() as u32, message.sender))
    }

    fn message_rest(&mut self, caller: &Caller) -> Result<Bytes<IO_BYTES>, Error> {
        self.own_socket(caller)?;
        Ok(self.drafts.rest(caller.badge))
    }

    fn bind_socket(&mut self, caller: &Caller, socket: Cap, path: Path, mode: u16) -> Result<(), Error> {
        let id = self.socket_of(socket)?;
        if !self.sockets.is_bindable(id)? {
            return Err(Error::Invalid);
        }
        let (base, by) = self.context(caller)?;
        let parent = self.namespace.walk_parent(&by, base, path.as_slice())?;
        if is_dot(parent.name) || self.namespace.child(&parent).is_ok() {
            return Err(Error::AddressInUse);
        }
        let v = self.create_in(&by, &parent, Kind::Socket, mode)?;
        let name = LocalName::from_slice(path.as_slice()).unwrap_or_default();
        match self.sockets.bind(id, v, name) {
            Ok(()) => {
                self.pin(v);
                Ok(())
            }
            Err(e) => {
                let _ = self.namespace.fs_mut(parent.dir).remove(parent.dir.node, parent.name);
                Err(e)
            }
        }
    }

    fn listen(&mut self, caller: &Caller, backlog: u32) -> Result<(), Error> {
        let id = self.own_socket(caller)?;
        let credentials = self.table.credentials(self.table.resolve(caller.badge)?)?;
        self.sockets.listen(id, backlog, credentials)
    }

    fn peer_credentials(&mut self, caller: &Caller) -> Result<Credentials, Error> {
        let id = self.own_socket(caller)?;
        self.sockets.peer_credentials(id)
    }

    fn accept(&mut self, caller: &Caller, wait: bool) -> Result<Cap, Error> {
        let id = self.own_socket(caller)?;
        let owner = self.table.resolve(caller.badge)?;
        match self.sockets.accept(id, caller, owner, wait)? {
            Accepted::Ready(served) => self.open_socket(owner, served),
            Accepted::Waiting => Ok(Cap::Badge(0)),
        }
    }

    fn connect_socket(&mut self, caller: &Caller, socket: Cap, path: Path) -> Result<(), Error> {
        let id = self.socket_of(socket)?;
        let listener = self.addressed(caller, path.as_slice())?;
        if self.sockets.kind(id)? == SocketKind::Datagram {
            return self.sockets.direct(id, listener, &mut self.pipes);
        }
        let (_, by) = self.context(caller)?;
        self.sockets.connect(id, listener, *by, &mut self.pipes)?;
        self.serve_acceptors(listener);
        Ok(())
    }

    fn send_right(&mut self, caller: &Caller, right: Cap) -> Result<(), Error> {
        let id = self.own_socket(caller)?;
        let badge = match right {
            Cap::Badge(badge) => badge,
            Cap::Slot(slot) => {
                let _ = space::destroy(slot);
                return Err(Error::Invalid);
            }
        };
        let h = self.table.resolve(badge)?;
        let held = self.table.hold(h)?;
        match self.sockets.send_right(id, held) {
            Ok(()) => Ok(()),
            Err(back) => {
                let closed = self.table.unhold(back);
                self.release(closed);
                Err(Error::NotConnected)
            }
        }
    }

    fn take_right(&mut self, caller: &Caller) -> Result<Option<Cap>, Error> {
        let id = self.own_socket(caller)?;
        let owner = self.table.resolve(caller.badge)?;
        self.reserve(owner)?;
        let Some(held) = self.sockets.take_right(id)? else {
            return Ok(None);
        };
        match self.table.adopt(owner, held) {
            Ok((cap, _)) => Ok(Some(Cap::Slot(cap))),
            Err((e, held)) => {
                let closed = self.table.unhold(held);
                self.release(closed);
                Err(e)
            }
        }
    }

    fn shutdown(&mut self, caller: &Caller, how: u8) -> Result<(), Error> {
        let id = self.own_socket(caller)?;
        if how == 0 || how & !(SHUT_READ | SHUT_WRITE) != 0 {
            return Err(Error::Invalid);
        }
        self.sockets
            .shutdown(id, how & SHUT_READ != 0, how & SHUT_WRITE != 0, &mut self.pipes)
    }
}

fn refused(why: Refused) -> Error {
    match why {
        Refused::Oversized => Error::MessageTooLong,
        Refused::NoMemory => Error::NoMemory,
    }
}
