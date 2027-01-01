use crate::cred::Credentials;
use crate::{Bytes, Cap};

pub const PATH_BYTES: usize = 256;
pub const LONGEST_PATH: usize = 1024;
pub const LOCAL_NAME_BYTES: usize = 104;
pub const LOCAL_MESSAGE_BYTES: usize = 65536;
pub const SOCKET_STREAM: u8 = 1;
pub const SOCKET_DATAGRAM: u8 = 2;
pub const SOCKET_PACKET: u8 = 5;
pub type LocalName = Bytes<LOCAL_NAME_BYTES>;
pub const NAME_BYTES: usize = 255;
pub const KIND_BYTES: usize = 16;
pub const IO_BYTES: usize = 768;

pub const READ: u32 = 1;
pub const WRITE: u32 = 2;
pub const CREATE: u32 = 4;
pub const EXCLUSIVE: u32 = 8;
pub const TRUNCATE: u32 = 16;
pub const APPEND: u32 = 32;
pub const DIRECTORY: u32 = 64;
pub const SEARCH: u32 = 128;
pub const EXECUTE: u32 = 256;
pub const NOFOLLOW: u32 = 512;
pub const EARLY: u32 = 1024;
pub const OPEN_FLAGS: u32 =
    READ | WRITE | CREATE | EXCLUSIVE | TRUNCATE | APPEND | DIRECTORY | SEARCH | EXECUTE | NOFOLLOW | EARLY;

pub const UNVEIL_READ: u8 = 1;
pub const UNVEIL_WRITE: u8 = 2;
pub const UNVEIL_EXECUTE: u8 = 4;
pub const UNVEIL_CREATE: u8 = 8;
pub const UNVEIL_ALL: u8 = UNVEIL_READ | UNVEIL_WRITE | UNVEIL_EXECUTE | UNVEIL_CREATE;

pub const SEEK_SET: u8 = 0;
pub const SEEK_CUR: u8 = 1;
pub const SEEK_END: u8 = 2;

pub const KIND_FILE: u8 = 1;
pub const KIND_DIRECTORY: u8 = 2;
pub const KIND_CHARACTER: u8 = 3;
pub const KIND_FIFO: u8 = 4;
pub const KIND_SOCKET: u8 = 5;
pub const KIND_SYMLINK: u8 = 6;

pub const SHUT_READ: u8 = 1;
pub const SHUT_WRITE: u8 = 2;
pub const SOCKET_BACKLOG_MAX: u32 = 128;

pub const PIPE_BYTES: usize = 16384;

pub const SEAL_SEALS: u8 = 0x1;
pub const SEAL_SHRINK: u8 = 0x2;
pub const SEAL_GROW: u8 = 0x4;
pub const SEAL_WRITE: u8 = 0x8;
pub const EVERY_SEAL: u8 = SEAL_SEALS | SEAL_SHRINK | SEAL_GROW | SEAL_WRITE;

pub const READY_READ: u16 = 0x1;
pub const READY_WRITE: u16 = 0x4;
pub const READY_ERROR: u16 = 0x8;
pub const READY_HANGUP: u16 = 0x10;
pub const READY_PEER: u16 = 0x20;
pub const READY_EVENTS: u16 = READY_READ | READY_WRITE;

pub const PERMISSION_BITS: u16 = 0o7777;
pub const SET_USER_ID: u16 = 0o4000;
pub const SET_GROUP_ID: u16 = 0o2000;
pub const STICKY: u16 = 0o1000;
pub const MAY_READ: u8 = 4;
pub const MAY_WRITE: u8 = 2;
pub const MAY_EXECUTE: u8 = 1;
pub const ROOT_HANDLE: &str = "/vfs/root";
pub const PTY_MASTER: &str = "/dev/ptmx";
pub const PTY_DIRECTORY: &str = "/dev/pts";
pub const DIRECTORY_HANDLE: &str = "/vfs/cwd";

pub const NCCS: usize = 20;
pub const VEOF: usize = 0;
pub const VEOL: usize = 1;
pub const VERASE: usize = 3;
pub const VERASE2: usize = 7;
pub const VWERASE: usize = 4;
pub const VKILL: usize = 5;
pub const VLNEXT: usize = 14;
pub const VINTR: usize = 8;
pub const VQUIT: usize = 9;
pub const VSUSP: usize = 10;
pub const VMIN: usize = 16;
pub const VTIME: usize = 17;
pub const DISABLED: u8 = 0xff;

pub const INLCR: u32 = 0x40;
pub const IGNCR: u32 = 0x80;
pub const ICRNL: u32 = 0x100;
pub const ISTRIP: u32 = 0x20;
pub const OPOST: u32 = 0x1;
pub const ONLCR: u32 = 0x2;
pub const CS8: u32 = 0x300;
pub const CREAD: u32 = 0x800;
pub const ECHOE: u32 = 0x2;
pub const ECHOK: u32 = 0x4;
pub const ECHO: u32 = 0x8;
pub const ECHONL: u32 = 0x10;
pub const ISIG: u32 = 0x80;
pub const TOSTOP: u32 = 0x0040_0000;
pub const ICANON: u32 = 0x100;
pub const IEXTEN: u32 = 0x400;
pub const CONSOLE_SPEED: u32 = 38400;
pub const BLOCK_BYTES: u64 = 512;
pub const TIME_NOW: u32 = 0x3fff_ffff;
pub const TIME_OMIT: u32 = 0x3fff_fffe;
pub const NANOS_PER_SECOND: u32 = 1_000_000_000;

crate::structure! {
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub struct Stat {
        pub device: u64,
        pub inode: u64,
        pub kind: u8,
        pub mode: u16,
        pub links: u32,
        pub size: u64,
        pub blocks: u64,
    }
}

crate::structure! {
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub struct Status {
        pub device: u64,
        pub inode: u64,
        pub kind: u8,
        pub mode: u16,
        pub links: u32,
        pub size: u64,
        pub blocks: u64,
        pub uid: u32,
        pub gid: u32,
        pub accessed: Time,
        pub modified: Time,
        pub changed: Time,
        pub version: u64,
    }
}

crate::structure! {
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
    pub struct Time {
        pub seconds: i64,
        pub nanos: u32,
    }
}

impl Status {
    pub const fn of_object(stat: Stat, uid: u32, gid: u32, born: Time) -> Self {
        Self {
            device: stat.device,
            inode: stat.inode,
            kind: stat.kind,
            mode: stat.mode,
            links: stat.links,
            size: stat.size,
            blocks: stat.blocks,
            uid,
            gid,
            accessed: born,
            modified: born,
            changed: born,
            version: 0,
        }
    }
}

impl Time {
    pub const NOW: Self = Self {
        seconds: 0,
        nanos: TIME_NOW,
    };
    pub const OMIT: Self = Self {
        seconds: 0,
        nanos: TIME_OMIT,
    };
}

crate::structure! {
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub struct DirEntry {
        pub inode: u64,
        pub kind: u8,
        pub name: Bytes<NAME_BYTES>,
        pub next: u64,
    }
}

crate::structure! {
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub struct FsStat {
        pub block_size: u32,
        pub blocks: u64,
        pub free: u64,
        pub files: u64,
        pub free_files: u64,
        pub read_only: bool,
    }
}

crate::structure! {
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub struct MountOptions {
        pub no_set_id: bool,
        pub no_execute: bool,
    }
}

crate::structure! {
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub struct FileLock {
        pub exclusive: bool,
        pub start: u64,
        pub length: u64,
        pub process: u32,
    }
}

crate::structure! {
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub struct Alarm {
        pub deadline: u64,
        pub period: u64,
    }
}

crate::structure! {
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub struct Mounted {
        pub kind: Bytes<KIND_BYTES>,
        pub point: Bytes<NAME_BYTES>,
        pub options: MountOptions,
        pub usage: FsStat,
    }
}

impl MountOptions {
    pub const NO_SET_ID: Self = Self {
        no_set_id: true,
        no_execute: false,
    };
    pub const NO_PROGRAMS: Self = Self {
        no_set_id: true,
        no_execute: true,
    };
}

crate::structure! {
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub struct Termios {
        pub iflag: u32,
        pub oflag: u32,
        pub cflag: u32,
        pub lflag: u32,
        pub cc: [u8; NCCS],
        pub ispeed: u32,
        pub ospeed: u32,
    }
}

impl Termios {
    pub const fn sane() -> Self {
        let mut cc = [DISABLED; NCCS];
        cc[VEOF] = 0x04;
        cc[VERASE] = 0x7f;
        cc[VERASE2] = 0x08;
        cc[VKILL] = 0x15;
        cc[VWERASE] = 0x17;
        cc[VLNEXT] = 0x16;
        cc[VINTR] = 0x03;
        cc[VQUIT] = 0x1c;
        cc[VSUSP] = 0x1a;
        cc[VMIN] = 1;
        cc[VTIME] = 0;
        Self {
            iflag: ICRNL,
            oflag: OPOST | ONLCR,
            cflag: CS8 | CREAD,
            lflag: ECHO | ECHOE | ECHOK | ICANON | ISIG | IEXTEN,
            cc,
            ispeed: CONSOLE_SPEED,
            ospeed: CONSOLE_SPEED,
        }
    }

    pub const fn canonical(&self) -> bool {
        self.lflag & ICANON != 0
    }

    pub const fn is_timed(&self) -> bool {
        !self.canonical() && self.cc[VTIME] != 0
    }

    pub const fn echoes(&self) -> bool {
        self.lflag & ECHO != 0
    }

    pub const fn translates_newlines(&self) -> bool {
        self.oflag & (OPOST | ONLCR) == OPOST | ONLCR
    }
}

pub const NODE_DELETED: u16 = 0x01;
pub const NODE_WRITTEN: u16 = 0x02;
pub const NODE_EXTENDED: u16 = 0x04;
pub const NODE_CHANGED: u16 = 0x08;
pub const NODE_LINKED: u16 = 0x10;
pub const NODE_RENAMED: u16 = 0x20;
pub const NODE_EVENTS: u16 = 0x3f;

crate::protocol! {
    name "hxvfs";
    version (2, 22);
    errors {
        NotFound = 1,
        Exists = 2,
        NotDirectory = 3,
        IsDirectory = 4,
        NotEmpty = 5,
        ReadOnly = 6,
        BadHandle = 7,
        NoAccess = 8,
        NoSpace = 9,
        NameTooLong = 10,
        Invalid = 11,
        CrossDevice = 12,
        Busy = 13,
        TooManyHandles = 14,
        Io = 15,
        NoMemory = 16,
        BrokenPipe = 17,
        NotSeekable = 18,
        NotTerminal = 19,
        NotPermitted = 20,
        PermissionDenied = 21,
        WouldBlock = 22,
        NotMappable = 23,
        BeyondEnd = 24,
        NotSocket = 25,
        NotConnected = 26,
        AlreadyConnected = 27,
        ConnectionRefused = 28,
        AddressInUse = 29,
        Loop = 30,
        ConnectionReset = 31,
        TimedOut = 32,
        NetworkUnreachable = 33,
        HostUnreachable = 34,
        AddressNotAvailable = 35,
        Unsupported = 36,
        InProgress = 37,
        NetworkDown = 38,
        MessageTooLong = 39,
        Deadlock = 40,
        NoLocks = 41,
        WrongSocketType = 42,
    }
    messages {
        16 attach(token: Cap) -> Cap;
        17 open(path: Bytes<PATH_BYTES>, flags: u32, mode: u16) -> Cap;
        18 duplicate() -> Cap;
        19 close() -> ();
        20 read(count: u32) -> Bytes<IO_BYTES>;
        21 read_at(offset: u64, count: u32) -> Bytes<IO_BYTES>;
        22 write(data: Bytes<IO_BYTES>) -> u32;
        23 write_at(offset: u64, data: Bytes<IO_BYTES>) -> u32;
        24 seek(offset: i64, whence: u8) -> u64;
        25 stat() -> Stat;
        26 stat_at(path: Bytes<PATH_BYTES>) -> Stat;
        27 truncate(length: u64) -> ();
        28 read_dir(cookie: u64) -> Option<DirEntry>;
        29 make_dir(path: Bytes<PATH_BYTES>, mode: u16) -> ();
        30 remove(path: Bytes<PATH_BYTES>, directory: bool) -> ();
        31 rename(from: Bytes<PATH_BYTES>, to_dir: Cap, to: Bytes<PATH_BYTES>) -> ();
        32 fs_stat() -> FsStat;
        33 pipe() -> (Cap, Cap);
        34 claim(handle: Cap) -> ();
        35 reap() -> u32;
        36 terminal_get() -> Termios;
        37 terminal_set(attributes: Termios, flush: bool) -> ();
        38 terminal_size() -> (u16, u16);
        39 terminal_attach(signaler: Cap) -> ();
        40 terminal_set_group(group: u64) -> ();
        41 terminal_group() -> u64;
        42 attach_as(token: Cap, credentials: Credentials) -> Cap;
        43 set_credentials(handle: Cap, credentials: Credentials) -> ();
        44 status() -> Status;
        45 status_at(path: Bytes<PATH_BYTES>) -> Status;
        46 change_mode(path: Bytes<PATH_BYTES>, mode: u16) -> ();
        47 change_owner(path: Bytes<PATH_BYTES>, uid: u32, gid: u32) -> ();
        48 access(path: Bytes<PATH_BYTES>, wanted: u8, real: bool) -> ();
        49 open_image(handle: Cap) -> Cap;
        50 poll(events: u16, signal: Option<Cap>) -> u16;
        51 read_now(count: u32) -> Bytes<IO_BYTES>;
        52 write_now(data: Bytes<IO_BYTES>) -> u32;
        53 window_page(index: u8) -> Cap;
        54 read_window_at(offset: u64, count: u32) -> u32;
        55 read_window(count: u32) -> u32;
        56 set_times(accessed: Time, modified: Time) -> ();
        57 set_times_at(path: Bytes<PATH_BYTES>, accessed: Time, modified: Time) -> ();
        58 link(from: Bytes<PATH_BYTES>, to_dir: Cap, to: Bytes<PATH_BYTES>) -> ();
        59 sync() -> ();
        60 map_page(index: u64, writable: bool) -> Cap;
        61 terminal_resize(rows: u16, columns: u16) -> ();
        62 terminal_number() -> u32;
        63 socket_pair() -> (Cap, Cap);
        64 socket() -> Cap;
        65 bind_socket(socket: Cap, path: Bytes<PATH_BYTES>, mode: u16) -> ();
        66 listen(backlog: u32) -> ();
        67 accept(wait: bool) -> Cap;
        68 connect_socket(socket: Cap, path: Bytes<PATH_BYTES>) -> ();
        69 send_right(right: Cap) -> ();
        70 take_right() -> Option<Cap>;
        71 shutdown(how: u8) -> ();
        72 symlink(target: Bytes<PATH_BYTES>, path: Bytes<PATH_BYTES>) -> ();
        73 read_link(path: Bytes<PATH_BYTES>) -> Bytes<PATH_BYTES>;
        74 status_link(path: Bytes<PATH_BYTES>) -> Status;
        75 change_owner_link(path: Bytes<PATH_BYTES>, uid: u32, gid: u32) -> ();
        76 set_times_link(path: Bytes<PATH_BYTES>, accessed: Time, modified: Time) -> ();
        77 link_resolved(from: Bytes<PATH_BYTES>, to_dir: Cap, to: Bytes<PATH_BYTES>) -> ();
        78 image_status(handle: Cap) -> Status;
        79 sync_all() -> ();
        80 mount_options() -> MountOptions;
        81 lock(wanted: FileLock, whole: bool, wait: bool) -> ();
        82 unlock(start: u64, length: u64, whole: bool) -> ();
        83 lock_obstacle(wanted: FileLock) -> Option<FileLock>;
        84 access_link(path: Bytes<PATH_BYTES>, wanted: u8, real: bool) -> ();
        85 peer_credentials() -> Credentials;
        86 sleep(offset: u64, ticket: u64, signal: Cap) -> ();
        87 leave(ticket: u64) -> bool;
        88 wake(offset: u64, limit: u32) -> u32;
        89 make_fifo(path: Bytes<PATH_BYTES>, mode: u16) -> ();
        90 peek(offset: u32, count: u32) -> Bytes<IO_BYTES>;
        91 stage_message(part: Bytes<IO_BYTES>, first: bool) -> ();
        92 send_message(last: Bytes<IO_BYTES>, staged: bool, wait: bool) -> u32;
        93 send_message_to(socket: Cap, path: LocalName, last: Bytes<IO_BYTES>, staged: bool, wait: bool) -> u32;
        94 receive_message(count: u32, keep: bool) -> (Bytes<IO_BYTES>, u32, LocalName);
        95 message_rest() -> Bytes<IO_BYTES>;
        96 socket_of_kind(kind: u8) -> Cap;
        97 socket_pair_of_kind(kind: u8) -> (Cap, Cap);
        98 socket_name(peer: bool) -> LocalName;
        99 socket_kind() -> (u8, bool);
        130 set_append(enabled: bool) -> ();
        131 make_counter(initial: u64, semaphore: bool) -> Cap;
        132 make_timer(realtime: bool) -> Cap;
        133 set_alarm(alarm: Alarm) -> Alarm;
        134 alarm() -> (Alarm, bool);
        135 mounted(index: u32) -> Option<Mounted>;
        136 await_lock(wanted: FileLock, whole: bool, ticket: u64, signal: Cap) -> bool;
        137 leave_lock(ticket: u64) -> bool;
        138 change_root() -> ();
        139 unveil(path: Bytes<PATH_BYTES>, permits: u8) -> ();
        140 seal_view() -> ();
        141 inherit_view(child: Cap, parent: Cap, forked: bool) -> ();
        142 waiting() -> (u32, u32);
        143 node_events(since: u64, wanted: u16, signal: Option<Cap>) -> (u64, u16);
        144 restrict(handle: Cap, promises: u32) -> ();
        145 seals() -> u8;
        146 add_seals(seals: u8) -> ();
        147 permit_seals() -> ();
        148 hold_size() -> ();
        149 rename_new(from: Bytes<PATH_BYTES>, to_dir: Cap, to: Bytes<PATH_BYTES>) -> ();
        150 write_window(count: u32) -> u32;
        151 write_window_at(offset: u64, count: u32) -> u32;
        152 process_window_page(index: u8) -> Cap;
        153 read_shared(file: Cap, count: u32) -> u32;
        154 read_shared_at(file: Cap, offset: u64, count: u32) -> u32;
    }
}

#[cfg(target_os = "hamixos")]
mod client {
    use hxrt::ipc::{Endpoint, Notification};
    use hxrt::space;
    use hxrt::sys::abi::{CPtr, Rights};
    use hxrt::sys::invoke::cnode_copy;

    use super::{Client, DIRECTORY, Error, IO_BYTES, LONGEST_PATH, PATH_BYTES, SEARCH};
    use crate::cred::Credentials;
    use crate::{Bytes, Cap, ProtoError};

    const CPTR_DEPTH: usize = usize::BITS as usize;

    fn inert_copy(cap: CPtr) -> Result<CPtr, Error> {
        let slot = space::alloc_slot().map_err(|_| Error::NoMemory)?;
        let cnode = space::cnode();
        match cnode_copy(cnode, slot, CPTR_DEPTH, cnode, cap, CPTR_DEPTH, Rights::NONE) {
            Ok(()) => Ok(slot),
            Err(_) => {
                space::free_slot(slot);
                Err(Error::NoMemory)
            }
        }
    }

    pub fn attach(service: Endpoint) -> Result<Client, Error> {
        let vfs = Client::connect(service)?;
        let token = Notification::new().map_err(|_| Error::NoMemory)?;
        let sent = inert_copy(token.0);
        let _ = token.destroy();
        let sent = sent?;
        let root = vfs.attach(Cap::Slot(sent));
        let _ = space::destroy(sent);
        root.and_then(handle)
    }

    pub fn attach_as(vfs: &Client, token: Notification, credentials: Credentials) -> Result<Client, Error> {
        let sent = inert_copy(token.0)?;
        let root = vfs.attach_as(Cap::Slot(sent), credentials);
        let _ = space::destroy(sent);
        root.and_then(handle)
    }

    pub fn handle(cap: Cap) -> Result<Client, Error> {
        match cap {
            Cap::Slot(slot) => Ok(Client::adopt(Endpoint(slot))),
            Cap::Badge(_) => Err(ProtoError::Malformed.into()),
        }
    }

    pub fn stream(name: &str) -> Option<Client> {
        hxrt::lookup(name).map(|cap| Client::adopt(Endpoint(cap)))
    }

    pub struct Route {
        passage: Option<Client>,
        pub path: Bytes<PATH_BYTES>,
    }

    impl Route {
        pub fn find(base: &Client, path: &[u8]) -> Result<Self, Error> {
            if path.len() >= LONGEST_PATH {
                return Err(Error::NameTooLong);
            }
            let mut route = Self {
                passage: None,
                path: Bytes::new(),
            };
            let mut rest = path;
            while rest.len() > PATH_BYTES {
                let cut = rest[..=PATH_BYTES]
                    .iter()
                    .rposition(|&b| b == b'/')
                    .filter(|&cut| cut > 0)
                    .ok_or(Error::NameTooLong)?;
                let head = Bytes::from_slice(&rest[..cut]).ok_or(Error::NameTooLong)?;
                let next = handle(route.directory(base).open(head, SEARCH | DIRECTORY, 0)?)?;
                if let Some(passed) = route.passage.replace(next) {
                    let _ = passed.release();
                }
                rest = &rest[cut..];
                while let Some(stripped) = rest.strip_prefix(b"/") {
                    rest = stripped;
                }
            }
            let last = if rest.is_empty() && !path.is_empty() {
                b"."
            } else {
                rest
            };
            route.path = Bytes::from_slice(last).ok_or(Error::NameTooLong)?;
            Ok(route)
        }

        pub fn directory<'a>(&'a self, base: &'a Client) -> &'a Client {
            self.passage.as_ref().unwrap_or(base)
        }

        pub fn passage(&self) -> Option<CPtr> {
            self.passage.as_ref().map(|p| p.endpoint().0)
        }
    }

    impl Drop for Route {
        fn drop(&mut self) {
            if let Some(passage) = self.passage.take() {
                let _ = passage.release();
            }
        }
    }

    pub fn path(text: &str) -> Result<Bytes<PATH_BYTES>, Error> {
        Bytes::from_slice(text.as_bytes()).ok_or(Error::NameTooLong)
    }

    impl Client {
        pub fn open_path(&self, path: &str, flags: u32, mode: u16) -> Result<Client, Error> {
            handle(self.open(self::path(path)?, flags, mode)?)
        }

        pub fn is_private_directory(&self, path: &str, owner: u32) -> bool {
            const OTHERS: u16 = 0o077;
            Bytes::from_slice(path.as_bytes())
                .and_then(|p| self.status_link(p).ok())
                .is_some_and(|s| s.kind == super::KIND_DIRECTORY && s.uid == owner && s.mode & OTHERS == 0)
        }

        pub fn dup(&self) -> Result<Client, Error> {
            handle(self.duplicate()?)
        }

        pub fn open_socket_pair(&self) -> Result<(Client, Client), Error> {
            let (a, b) = self.socket_pair()?;
            match (handle(a), handle(b)) {
                (Ok(a), Ok(b)) => Ok((a, b)),
                _ => Err(ProtoError::Malformed.into()),
            }
        }

        pub fn open_socket(&self) -> Result<Client, Error> {
            handle(self.socket()?)
        }

        pub fn accept_connection(&self, wait: bool) -> Result<Client, Error> {
            handle(self.accept(wait)?)
        }

        pub fn open_pipe(&self) -> Result<(Client, Client), Error> {
            let (read, write) = self.pipe()?;
            match (handle(read), handle(write)) {
                (Ok(r), Ok(w)) => Ok((r, w)),
                _ => Err(ProtoError::Malformed.into()),
            }
        }

        pub fn write_all(&self, data: &[u8]) -> Result<(), Error> {
            let mut rest = data;
            while !rest.is_empty() {
                let chunk = Bytes::from_slice(&rest[..rest.len().min(IO_BYTES)]).ok_or(Error::Invalid)?;
                let written = self.write(chunk)? as usize;
                if written == 0 || written > rest.len() {
                    return Err(Error::Io);
                }
                rest = &rest[written..];
            }
            Ok(())
        }

        pub fn release(self) -> Result<(), Error> {
            let closed = self.close();
            let _ = space::destroy(self.endpoint().0);
            closed
        }
    }
}

#[cfg(target_os = "hamixos")]
pub use client::{Route, attach, attach_as, handle, path, stream};
