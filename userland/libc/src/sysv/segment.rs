use alloc::string::String;
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::ffi::c_int;
use core::sync::atomic::{AtomicU32, Ordering};

use super::{IPC_CREAT, IPC_EXCL, IPC_PRIVATE, IpcPerm, KeyT, seconds};
use crate::errno::{self, EACCES, EBUSY, EEXIST, EIDRM, EINTR, EINVAL, ENOENT, EOWNERDEAD, Errno};
use crate::fcntl::{AT_FDCWD, O_CREAT, O_EXCL, O_RDONLY, O_RDWR};
use crate::futex::Reach;
use crate::mman::{MAP_FAILED, MAP_SHARED, PROT_READ, PROT_WRITE, mmap, munmap};
use crate::spin::Spin;
use crate::sync::{
    PTHREAD_MUTEX_NORMAL, PTHREAD_PROCESS_SHARED, PthreadMutex, PthreadMutexAttr, pthread_mutex_consistent,
    pthread_mutex_init, pthread_mutex_lock, pthread_mutex_trylock, pthread_mutex_unlock,
};

const ATTEMPTS: usize = 16;
const PERMISSION_BITS: c_int = 0o777;
const HURRIED_ATTEMPTS: usize = 50;
const HURRIED_PAUSE_NS: u64 = 1_000_000;
const RECHECK_NS: u64 = 500_000_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Memory,
    Semaphores,
    Messages,
}

impl Kind {
    const fn letter(self) -> char {
        match self {
            Self::Memory => 'm',
            Self::Semaphores => 's',
            Self::Messages => 'q',
        }
    }
}

#[repr(C)]
pub struct Common {
    lock: PthreadMutex,
    sequence: AtomicU32,
    removed: AtomicU32,
    key: KeyT,
    id: c_int,
    owner: u32,
    group: u32,
    creator: u32,
    creator_group: u32,
    mode: u32,
    pub shape: usize,
    pub changed: i64,
}

pub struct Descriptor(pub c_int);

impl Drop for Descriptor {
    fn drop(&mut self) {
        let saved = errno::get();
        crate::unistd::close(self.0);
        errno::set(Errno(saved));
    }
}

pub struct Segment {
    base: *mut u8,
    pub bytes: usize,
    pub kind: Kind,
    pub id: c_int,
    pub writable: bool,
}

unsafe impl Send for Segment {}
unsafe impl Sync for Segment {}

impl Drop for Segment {
    fn drop(&mut self) {
        munmap(self.base.cast(), self.bytes);
    }
}

pub struct Locked<'a>(&'a Common);

impl Drop for Locked<'_> {
    fn drop(&mut self) {
        unsafe { pthread_mutex_unlock((&raw const self.0.lock).cast_mut()) };
    }
}

static KNOWN: Spin<Vec<Arc<Segment>>> = Spin::new(Vec::new());

pub fn is_quiet() -> bool {
    KNOWN.is_free()
}

fn id_path(kind: Kind, id: c_int) -> String {
    alloc::format!("/dev/shm/sysv.{}.{id:08x}\0", kind.letter())
}

fn key_path(kind: Kind, key: KeyT) -> String {
    alloc::format!("/dev/shm/sysv.{}.key.{key:x}\0", kind.letter())
}

fn open(path: &str, flags: c_int, mode: u32) -> Result<Descriptor, Errno> {
    crate::fcntl::open_at(AT_FDCWD, path.as_ptr().cast(), flags, mode).map(Descriptor)
}

fn open_widest(path: &str) -> Result<(Descriptor, bool), Errno> {
    match open(path, O_RDWR, 0) {
        Ok(fd) => Ok((fd, true)),
        Err(Errno(EACCES)) => open(path, O_RDONLY, 0).map(|fd| (fd, false)),
        Err(e) => Err(e),
    }
}

fn unlink(path: &str) -> Result<c_int, Errno> {
    crate::unistd::remove_at(AT_FDCWD, path.as_ptr().cast(), 0)
}

fn succeeded(code: c_int) -> Result<(), Errno> {
    match code {
        0 => Ok(()),
        _ => Err(Errno(errno::get())),
    }
}

fn map(fd: &Descriptor, bytes: usize, writable: bool) -> Result<*mut u8, Errno> {
    let protection = if writable { PROT_READ | PROT_WRITE } else { PROT_READ };
    let mapped = mmap(core::ptr::null_mut(), bytes, protection, MAP_SHARED, fd.0, 0);
    match mapped == MAP_FAILED {
        true => Err(Errno(errno::get())),
        false => Ok(mapped.cast()),
    }
}

pub struct Shape {
    pub units: usize,
    pub mapped: usize,
    pub total: usize,
}

impl Segment {
    pub fn common(&self) -> &Common {
        unsafe { &*self.base.cast::<Common>() }
    }

    fn common_mut(&self) -> *mut Common {
        self.base.cast()
    }

    pub fn at<T>(&self, offset: usize) -> *mut T {
        unsafe { self.base.add(offset).cast() }
    }

    pub fn is_removed(&self) -> bool {
        self.common().removed.load(Ordering::Acquire) != 0
    }

    pub fn lock(&self) -> Result<Locked<'_>, Errno> {
        self.lock_by(|lock| unsafe { pthread_mutex_lock(lock) })
    }

    pub fn lock_soon(&self) -> Result<Locked<'_>, Errno> {
        for _ in 0..HURRIED_ATTEMPTS {
            match self.lock_by(|lock| unsafe { pthread_mutex_trylock(lock) }) {
                Err(Errno(EBUSY)) => {
                    let _ = hxrt::time::sleep_ns(HURRIED_PAUSE_NS);
                }
                done => return done,
            }
        }
        Err(Errno(EBUSY))
    }

    fn lock_by(&self, take: impl FnOnce(*mut PthreadMutex) -> c_int) -> Result<Locked<'_>, Errno> {
        if !self.writable {
            return Err(Errno(EACCES));
        }
        let common = self.common();
        let lock = (&raw const common.lock).cast_mut();
        match take(lock) {
            0 => {}
            EOWNERDEAD => {
                unsafe { pthread_mutex_consistent(lock) };
            }
            e => return Err(Errno(e)),
        }
        let locked = Locked(common);
        match self.is_removed() {
            true => Err(Errno(EIDRM)),
            false => Ok(locked),
        }
    }

    pub fn announce(&self) {
        let sequence = &self.common().sequence;
        sequence.fetch_add(1, Ordering::SeqCst);
        Reach::Shared.wake(sequence, u32::MAX);
    }

    pub fn wait<'a>(&'a self, locked: Locked<'a>, until: Option<u64>) -> Result<Locked<'a>, Errno> {
        let sequence = &self.common().sequence;
        let seen = sequence.load(Ordering::SeqCst);
        drop(locked);
        let recheck = crate::park::deadline_after_ns(RECHECK_NS);
        let deadline = until.map_or(recheck, |at| at.min(recheck));
        match Reach::Shared.wait(sequence, seen, Some(deadline)) {
            Err(Errno(EINTR)) => Err(Errno(EINTR)),
            _ => self.lock(),
        }
    }

    pub fn permissions(&self) -> IpcPerm {
        let c = self.common();
        IpcPerm {
            cuid: c.creator,
            cgid: c.creator_group,
            uid: c.owner,
            gid: c.group,
            mode: c.mode as u16,
            seq: 0,
            key: c.key,
        }
    }

    pub fn set_permissions(&self, wanted: &IpcPerm) -> Result<(), Errno> {
        let path = id_path(self.kind, self.id);
        let mode = wanted.mode & PERMISSION_BITS as u16;
        let _locked = self.lock()?;
        let common = self.common_mut();
        let name = path.as_ptr().cast();
        unsafe {
            succeeded(crate::perm::chmod(name, mode))?;
            if (wanted.uid, wanted.gid) != ((*common).owner, (*common).group) {
                succeeded(crate::perm::chown(name, wanted.uid, wanted.gid))?;
            }
            (*common).owner = wanted.uid;
            (*common).group = wanted.gid;
            (*common).mode = mode.into();
            (*common).changed = seconds();
        }
        Ok(())
    }

    pub fn touch(&self) {
        unsafe { (*self.common_mut()).changed = seconds() };
    }

    pub fn remove(&self) -> Result<(), Errno> {
        let common = self.common();
        unlink(&id_path(self.kind, self.id))?;
        if common.key != IPC_PRIVATE {
            unlink(&key_path(self.kind, common.key))?;
        }
        if self.writable {
            common.removed.store(1, Ordering::Release);
            self.announce();
        }
        forget(self.kind, self.id);
        Ok(())
    }
}

fn forget(kind: Kind, id: c_int) {
    let dropped = KNOWN.with(|known| {
        let at = known.iter().position(|s| s.kind == kind && s.id == id)?;
        Some(known.swap_remove(at))
    });
    drop(dropped);
}

fn attach(path: &str, kind: Kind, mapped: Option<usize>) -> Result<Arc<Segment>, Errno> {
    let (fd, writable) = open_widest(path)?;
    let size = usize::try_from(crate::stat::of_fd(fd.0)?.size).map_err(|_| Errno(EINVAL))?;
    let bytes = mapped.unwrap_or(size);
    if size < bytes || bytes < size_of::<Common>() {
        return Err(Errno(EINVAL));
    }
    let base = map(&fd, bytes, writable)?;
    let mut segment = Segment {
        base,
        bytes,
        kind,
        id: 0,
        writable,
    };
    segment.id = segment.common().id;
    Ok(Arc::new(segment))
}

fn remember(segment: Arc<Segment>) -> Arc<Segment> {
    KNOWN.with(|known| {
        let twin = known.iter().find(|s| s.kind == segment.kind && s.id == segment.id);
        match twin {
            Some(twin) => twin.clone(),
            None => {
                known.push(segment.clone());
                segment
            }
        }
    })
}

pub fn find(kind: Kind, id: c_int, mapped: Option<usize>) -> Result<Arc<Segment>, Errno> {
    let known = KNOWN.with(|known| known.iter().find(|s| s.kind == kind && s.id == id).cloned());
    if let Some(segment) = known {
        if !segment.is_removed() {
            return Ok(segment);
        }
        forget(kind, id);
        return Err(Errno(EINVAL));
    }
    match attach(&id_path(kind, id), kind, mapped) {
        Ok(segment) => Ok(remember(segment)),
        Err(Errno(ENOENT)) => Err(Errno(EINVAL)),
        Err(e) => Err(e),
    }
}

pub fn data(kind: Kind, id: c_int, writable: bool) -> Result<Descriptor, Errno> {
    open(&id_path(kind, id), if writable { O_RDWR } else { O_RDONLY }, 0)
}

fn prepare(fd: &Descriptor, id: c_int, key: KeyT, mode: c_int, shape: &Shape) -> Result<(), Errno> {
    succeeded(crate::unistd::ftruncate(
        fd.0,
        i64::try_from(shape.total).map_err(|_| Errno(EINVAL))?,
    ))?;
    let base = map(fd, shape.mapped, true)?;
    let common = base.cast::<Common>();
    let attributes = PthreadMutexAttr::robust(PTHREAD_MUTEX_NORMAL, PTHREAD_PROCESS_SHARED);
    let (user, group) = (crate::cred::geteuid(), crate::cred::getegid());
    let made = unsafe {
        (*common).key = key;
        (*common).id = id;
        (*common).owner = user;
        (*common).group = group;
        (*common).creator = user;
        (*common).creator_group = group;
        (*common).mode = mode as u32;
        (*common).shape = shape.units;
        (*common).changed = seconds();
        pthread_mutex_init(&raw mut (*common).lock, &raw const attributes)
    };
    munmap(base.cast(), shape.mapped);
    match made {
        0 => succeeded(crate::perm::fchmod(fd.0, mode as _)),
        e => Err(Errno(e)),
    }
}

fn create(kind: Kind, key: KeyT, mode: c_int, shape: &Shape) -> Result<c_int, Errno> {
    let id = (hxrt::random::u64() >> 33) as c_int | 1;
    let path = id_path(kind, id);
    let fd = open(&path, O_RDWR | O_CREAT | O_EXCL, 0o600)?;
    let named = prepare(&fd, id, key, mode, shape).and_then(|()| match key {
        IPC_PRIVATE => Ok(()),
        _ => {
            let link = key_path(kind, key);
            succeeded(unsafe { crate::unistd::link(path.as_ptr().cast(), link.as_ptr().cast()) })
        }
    });
    if let Err(e) = named {
        unlink(&path)?;
        return Err(e);
    }
    Ok(id)
}

pub fn obtain(
    kind: Kind,
    key: KeyT,
    flags: c_int,
    shape: &Shape,
    fits: impl Fn(&Segment) -> bool,
) -> Result<c_int, Errno> {
    let mode = flags & PERMISSION_BITS;
    if key == IPC_PRIVATE {
        return create(kind, key, mode, shape);
    }
    let mapped = (kind == Kind::Memory).then_some(shape.mapped);
    for _ in 0..ATTEMPTS {
        match attach(&key_path(kind, key), kind, mapped) {
            Ok(_) if flags & IPC_CREAT != 0 && flags & IPC_EXCL != 0 => return Err(Errno(EEXIST)),
            Ok(segment) if fits(&segment) => return Ok(remember(segment).id),
            Ok(_) => return Err(Errno(EINVAL)),
            Err(Errno(ENOENT)) if flags & IPC_CREAT != 0 => {}
            Err(e) => return Err(e),
        }
        match create(kind, key, mode, shape) {
            Err(Errno(EEXIST)) if flags & IPC_EXCL == 0 => {}
            done => return done,
        }
    }
    Err(Errno(EEXIST))
}
