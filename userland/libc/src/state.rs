use alloc::boxed::Box;
use alloc::string::String;
use alloc::vec::Vec;
use core::ffi::c_int;
use core::ptr;
use core::sync::atomic::{AtomicPtr, AtomicU64, Ordering};

use hxproto::proc::{self, STDIO};
use hxproto::{Cap, vfs};
use hxrt::ipc::{Endpoint, Notification};
use hxrt::space;
use hxrt::sync::{Mutex, MutexGuard};
use hxrt::sys::abi::CPtr;

use crate::errno::{EBADF, EMFILE, ENOMEM, ENOSYS, Errno};
use crate::fcntl::{MESSAGES, O_RDONLY, O_WRONLY};

pub const OPEN_MAX: usize = hxproto::proc::MAX_FILES;
const VFS: &str = "/svc/vfs";
const PROC: &str = "/svc/proc";
const EVENT_BADGE: usize = 1;

#[derive(Clone, Copy, Debug)]
pub struct Fd {
    pub file: CPtr,
    pub cloexec: bool,
    pub status: c_int,
    pub queue: Option<u32>,
    pub patience: Patience,
    description: u64,
}

static DESCRIPTIONS: AtomicU64 = AtomicU64::new(0);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Patience {
    pub receive_us: u64,
    pub send_us: u64,
}

impl Fd {
    pub fn new(file: CPtr, status: c_int, cloexec: bool) -> Self {
        Self {
            file,
            cloexec,
            status,
            queue: None,
            patience: Patience::default(),
            description: DESCRIPTIONS.fetch_add(1, Ordering::Relaxed),
        }
    }

    pub fn duplicate(&self, file: CPtr, cloexec: bool) -> Self {
        Self { file, cloexec, ..*self }
    }

    pub fn needs_socket_transfer(&self) -> bool {
        self.status & MESSAGES != 0 || self.patience != Patience::default()
    }
}

pub struct Files {
    pub root: CPtr,
    pub cwd: CPtr,
    pub cwd_path: Option<String>,
}

pub struct Child {
    pub pid: u64,
    pub lent: Vec<CPtr>,
}

pub struct Processes {
    pub service: CPtr,
    pub events: CPtr,
    pub children: Vec<Child>,
    pub waiters: crate::wait::Waiters,
}

pub struct State {
    fds: Vec<Option<Fd>>,
    files: Option<Files>,
    processes: Option<Processes>,
    pub exit_handlers: Vec<crate::stdlib::ExitHandler>,
    pub quick_exit_handlers: Vec<extern "C" fn()>,
    pub streams: Vec<usize>,
    pub open_limit: usize,
}

static STATE: AtomicPtr<Mutex<State>> = AtomicPtr::new(ptr::null_mut());

pub fn file(cap: CPtr) -> vfs::Client {
    vfs::Client::adopt(Endpoint(cap))
}

pub fn release(cap: CPtr) {
    crate::window::forget(cap);
    crate::job::forget_terminal(cap);
    let _ = file(cap).close();
    let _ = space::destroy(cap);
}

fn inherited() -> Vec<Option<Fd>> {
    let mut fds: Vec<Option<Fd>> = STDIO
        .iter()
        .enumerate()
        .map(|(n, name)| hxrt::lookup(name).map(|file| Fd::new(file, if n == 0 { O_RDONLY } else { O_WRONLY }, false)))
        .collect();
    if let Some(service) = hxrt::lookup(proc::FILES) {
        take_files(&proc::Client::adopt(Endpoint(service)), &mut fds);
    }
    fds
}

fn take_files(client: &proc::Client, fds: &mut Vec<Option<Fd>>) {
    while let Ok((Cap::Slot(file), given)) = client.take_file() {
        let Some(n) = usize::try_from(given.fd).ok().filter(|&n| n < OPEN_MAX) else {
            release(file);
            continue;
        };
        if fds.len() <= n {
            fds.resize_with(n + 1, || None);
        }
        let status = c_int::try_from(given.status).unwrap_or(O_RDONLY);
        if let Some(old) = fds[n].replace(Fd::new(file, status, false)) {
            release(old.file);
        }
    }
}

pub fn lazy<T>(slot: &'static AtomicPtr<Mutex<T>>, make: impl FnOnce() -> T) -> Result<&'static Mutex<T>, Errno> {
    let current = slot.load(Ordering::Acquire);
    if !current.is_null() {
        return Ok(unsafe { &*current });
    }
    let fresh = Box::into_raw(Box::new(Mutex::new(make()).map_err(|_| Errno(ENOMEM))?));
    match slot.compare_exchange(ptr::null_mut(), fresh, Ordering::AcqRel, Ordering::Acquire) {
        Ok(_) => Ok(unsafe { &*fresh }),
        Err(winner) => {
            drop(unsafe { Box::from_raw(fresh) });
            Ok(unsafe { &*winner })
        }
    }
}

pub fn created<T>(slot: &'static AtomicPtr<Mutex<T>>) -> Option<&'static Mutex<T>> {
    let current = slot.load(Ordering::Acquire);
    (!current.is_null()).then(|| unsafe { &*current })
}

fn fresh_state() -> State {
    State {
        fds: inherited(),
        files: None,
        processes: None,
        exit_handlers: Vec::new(),
        quick_exit_handlers: Vec::new(),
        streams: Vec::new(),
        open_limit: crate::resource::inherited_open_limit(),
    }
}

pub fn lock() -> Result<MutexGuard<'static, State>, Errno> {
    lazy(&STATE, fresh_state).map(Mutex::lock)
}

impl State {
    pub fn fd(&self, n: c_int) -> Result<Fd, Errno> {
        usize::try_from(n)
            .ok()
            .and_then(|i| self.fds.get(i).copied().flatten())
            .ok_or(Errno(EBADF))
    }

    pub fn fd_mut(&mut self, n: c_int) -> Result<&mut Fd, Errno> {
        usize::try_from(n)
            .ok()
            .and_then(|i| self.fds.get_mut(i))
            .and_then(Option::as_mut)
            .ok_or(Errno(EBADF))
    }

    pub fn change_description(&mut self, n: c_int, change: impl Fn(&mut Fd)) -> Result<(), Errno> {
        let description = self.fd(n)?.description;
        let sharing = self.fds.iter_mut().flatten().filter(|fd| fd.description == description);
        sharing.for_each(change);
        Ok(())
    }

    pub fn insert(&mut self, lowest: c_int, fd: Fd) -> Result<c_int, Errno> {
        let start = usize::try_from(lowest).map_err(|_| Errno(EBADF))?;
        let free = (start..self.open_limit).find(|&i| self.fds.get(i).is_none_or(Option::is_none));
        let n = free.ok_or(Errno(EMFILE))?;
        self.put(n, fd);
        Ok(n as c_int)
    }

    pub fn put(&mut self, n: usize, fd: Fd) -> Option<Fd> {
        if self.fds.len() <= n {
            self.fds.resize(n + 1, None);
        }
        self.fds[n].replace(fd)
    }

    pub fn take(&mut self, n: c_int) -> Result<Fd, Errno> {
        usize::try_from(n)
            .ok()
            .and_then(|i| self.fds.get_mut(i))
            .and_then(Option::take)
            .ok_or(Errno(EBADF))
    }

    pub fn descriptors(&self) -> Vec<Option<Fd>> {
        self.fds.clone()
    }

    pub fn files(&mut self) -> Result<&mut Files, Errno> {
        if self.files.is_none() {
            let root = match hxrt::lookup(vfs::ROOT_HANDLE) {
                Some(given) => file(given),
                None => {
                    let service = hxrt::lookup(VFS).ok_or(Errno(ENOSYS))?;
                    vfs::attach(Endpoint(service)).map_err(Errno::from)?
                }
            };
            let inherited = hxrt::lookup(vfs::DIRECTORY_HANDLE)
                .filter(|&dir| root.claim(Cap::Slot(dir)).is_ok())
                .map(|dir| (dir, None));
            let (cwd, cwd_path) = match inherited {
                Some(found) => found,
                None => match root.dup() {
                    Ok(c) => (c.endpoint().0, Some(String::from("/"))),
                    Err(e) => {
                        let _ = root.release();
                        return Err(e.into());
                    }
                },
            };
            self.files = Some(Files {
                root: root.endpoint().0,
                cwd,
                cwd_path,
            });
        }
        self.files.as_mut().ok_or(Errno(ENOSYS))
    }

    pub fn processes(&mut self) -> Result<&mut Processes, Errno> {
        if self.processes.is_none() {
            let client = hxrt::lookup(PROC)
                .into_iter()
                .chain(hxrt::start_info().map(|si| si.parent))
                .find_map(|ep| proc::Client::connect(Endpoint(ep)).ok())
                .ok_or(Errno(ENOSYS))?;
            let events = Notification::new().map_err(|_| Errno(ENOMEM))?;
            let registered = events
                .mint(EVENT_BADGE)
                .map_err(|_| Errno(ENOMEM))
                .and_then(|minted| client.notify(Cap::Slot(minted.0)).map_err(Errno::from));
            if let Err(e) = registered {
                let _ = events.destroy();
                return Err(e);
            }
            self.processes = Some(Processes {
                service: client.endpoint().0,
                events: events.0,
                children: Vec::new(),
                waiters: crate::wait::Waiters::default(),
            });
        }
        self.processes.as_mut().ok_or(Errno(ENOSYS))
    }

    pub fn claim_inherited(&mut self) {
        let Ok(root) = self.files().map(|f| f.root) else {
            return;
        };
        let inherited: Vec<Fd> = self.fds.iter().flatten().copied().collect();
        for fd in inherited {
            let _ = file(root).claim(Cap::Slot(fd.file));
        }
    }
}

pub fn proc_client(service: CPtr) -> proc::Client {
    proc::Client::adopt(Endpoint(service))
}

pub(crate) struct Inventory {
    pub service: CPtr,
    pub handles: Vec<CPtr>,
}

impl State {
    pub(crate) fn inventory(&mut self) -> Result<Inventory, Errno> {
        let service = self.processes()?.service;
        let cwd = self.files()?.cwd;
        let mut handles: Vec<CPtr> = self
            .fds
            .iter()
            .flatten()
            .map(|fd| fd.file)
            .chain([cwd])
            .chain(hxrt::pages::anchors())
            .collect();
        handles.sort_unstable();
        handles.dedup();
        Ok(Inventory { service, handles })
    }

    pub(crate) fn become_child(&mut self) -> Vec<CPtr> {
        if let Some(processes) = self.processes.take() {
            for cap in processes.children.into_iter().flat_map(|c| c.lent) {
                let _ = space::destroy(cap);
            }
            let _ = space::destroy(processes.events);
        }
        self.fds
            .iter_mut()
            .filter_map(|slot| slot.take_if(|fd| fd.queue.is_some()))
            .map(|fd| fd.file)
            .collect()
    }
}

pub(crate) fn is_quiet() -> bool {
    created(&STATE).is_none_or(Mutex::is_free)
}
