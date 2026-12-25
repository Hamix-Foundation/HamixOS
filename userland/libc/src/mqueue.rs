use core::ffi::{c_char, c_int, c_long, c_uint, c_void};
use core::sync::atomic::{AtomicU32, AtomicU64, AtomicUsize, Ordering};

use crate::errno::{self, EAGAIN, EBADF, EBUSY, EEXIST, EINVAL, EMSGSIZE, ENOENT, ENOTSUP, EOWNERDEAD, Errno};
use crate::fcntl::{AT_FDCWD, O_ACCMODE, O_CREAT, O_EXCL, O_NONBLOCK, O_RDONLY, O_RDWR, O_WRONLY};
use crate::mman::{MAP_FAILED, MAP_SHARED, PROT_READ, PROT_WRITE, mmap, munmap, shared_path};
use crate::sync::{
    PTHREAD_MUTEX_NORMAL, PTHREAD_PROCESS_SHARED, PthreadCond, PthreadCondAttr, PthreadMutex, PthreadMutexAttr,
    pthread_cond_init, pthread_cond_signal, pthread_cond_timedwait, pthread_mutex_consistent, pthread_mutex_init,
    pthread_mutex_lock, pthread_mutex_unlock,
};
use crate::time::{CLOCK_REALTIME, Timespec};
use crate::timer::SigEvent;

const PREFIX: &[u8] = b"mq.";
const DEFAULT_MESSAGES: c_long = 10;
const DEFAULT_BYTES: c_long = 8192;
const MOST_MESSAGES: c_long = 1024;
const MOST_BYTES: c_long = 1 << 20;
pub(crate) const MQ_PRIO_MAX: c_uint = 32768;
const ALIGNMENT: usize = 8;
const ATTEMPTS: usize = 16;
const NOBODY: u32 = 0;
const SIGEV_NONE: c_int = 0;
const SIGEV_SIGNAL: c_int = 1;

#[repr(C)]
#[derive(Clone, Copy)]
pub struct MqAttr {
    mq_flags: c_long,
    mq_maxmsg: c_long,
    mq_msgsize: c_long,
    mq_curmsgs: c_long,
}

#[repr(C)]
struct Header {
    lock: PthreadMutex,
    arrived: PthreadCond,
    freed: PthreadCond,
    messages: usize,
    message_bytes: usize,
    held: AtomicUsize,
    sent: AtomicU64,
    readers: AtomicU32,
    listener: AtomicU32,
    signal: AtomicU32,
    value: AtomicUsize,
}

#[repr(C)]
struct Slot {
    order: AtomicU64,
    priority: AtomicU32,
    length: AtomicU32,
}

pub struct Queue {
    header: *mut Header,
    bytes: usize,
    messages: usize,
    message_bytes: usize,
    access: c_int,
    nonblocking: AtomicU32,
}

fn slot_bytes(message_bytes: usize) -> usize {
    size_of::<Slot>() + message_bytes.next_multiple_of(ALIGNMENT)
}

fn queue_bytes(messages: usize, message_bytes: usize) -> usize {
    size_of::<Header>() + messages * slot_bytes(message_bytes)
}

fn check(code: c_int) -> Result<(), Errno> {
    match code {
        0 => Ok(()),
        e => Err(Errno(e)),
    }
}

fn map(fd: c_int, bytes: usize) -> Result<*mut Header, Errno> {
    let mapped = mmap(core::ptr::null_mut(), bytes, PROT_READ | PROT_WRITE, MAP_SHARED, fd, 0);
    match mapped == MAP_FAILED {
        true => Err(Errno(errno::get())),
        false => Ok(mapped.cast()),
    }
}

struct Descriptor(c_int);

impl Drop for Descriptor {
    fn drop(&mut self) {
        let saved = errno::get();
        crate::unistd::close(self.0);
        errno::set(Errno(saved));
    }
}

fn open(path: &[u8], flags: c_int, mode: c_uint) -> Result<Descriptor, Errno> {
    crate::fcntl::open_at(AT_FDCWD, path.as_ptr().cast(), flags, mode).map(Descriptor)
}

fn shape(attr: *const MqAttr) -> Result<(usize, usize), Errno> {
    let (messages, bytes) = match unsafe { attr.as_ref() } {
        Some(a) => (a.mq_maxmsg, a.mq_msgsize),
        None => (DEFAULT_MESSAGES, DEFAULT_BYTES),
    };
    match (1..=MOST_MESSAGES).contains(&messages) && (1..=MOST_BYTES).contains(&bytes) {
        true => Ok((messages as usize, bytes as usize)),
        false => Err(Errno(EINVAL)),
    }
}

fn prepare(fd: &Descriptor, messages: usize, message_bytes: usize) -> Result<(), Errno> {
    let bytes = queue_bytes(messages, message_bytes);
    if crate::unistd::ftruncate(fd.0, bytes as i64) != 0 {
        return Err(Errno(errno::get()));
    }
    let header = map(fd.0, bytes)?;
    let mutex = PthreadMutexAttr::robust(PTHREAD_MUTEX_NORMAL, PTHREAD_PROCESS_SHARED);
    let cond = PthreadCondAttr::new(CLOCK_REALTIME, PTHREAD_PROCESS_SHARED);
    let made = unsafe {
        (*header).messages = messages;
        (*header).message_bytes = message_bytes;
        check(pthread_mutex_init(&raw mut (*header).lock, &raw const mutex))
            .and_then(|()| check(pthread_cond_init(&raw mut (*header).arrived, &raw const cond)))
            .and_then(|()| check(pthread_cond_init(&raw mut (*header).freed, &raw const cond)))
    };
    munmap(header.cast(), bytes);
    made
}

fn publish(path: &[u8], mode: c_uint, attr: *const MqAttr) -> Result<(), Errno> {
    let (messages, message_bytes) = shape(attr)?;
    let draft = alloc::format!("/dev/shm/.mq-{:016x}\0", hxrt::random::u64());
    let draft = draft.as_bytes();
    let fd = open(draft, O_RDWR | O_CREAT | O_EXCL, mode)?;
    let outcome = prepare(&fd, messages, message_bytes).and_then(|()| {
        match unsafe { crate::unistd::link(draft.as_ptr().cast(), path.as_ptr().cast()) } {
            0 => Ok(()),
            _ => Err(Errno(errno::get())),
        }
    });
    crate::unistd::remove_at(AT_FDCWD, draft.as_ptr().cast(), 0)?;
    outcome
}

fn obtain(path: &[u8], flags: c_int, mode: c_uint, attr: *const MqAttr) -> Result<Descriptor, Errno> {
    for _ in 0..ATTEMPTS {
        if flags & O_CREAT != 0 {
            match publish(path, mode, attr) {
                Err(Errno(EEXIST)) if flags & O_EXCL == 0 => {}
                Err(e) => return Err(e),
                Ok(()) => {}
            }
        }
        match open(path, O_RDWR, 0) {
            Err(Errno(ENOENT)) if flags & O_CREAT != 0 => {}
            done => return done,
        }
    }
    Err(Errno(EEXIST))
}

fn attach(fd: &Descriptor, flags: c_int) -> Result<Queue, Errno> {
    let size = usize::try_from(crate::stat::of_fd(fd.0)?.size).map_err(|_| Errno(EINVAL))?;
    if size < size_of::<Header>() {
        return Err(Errno(EINVAL));
    }
    let header = map(fd.0, size)?;
    let (messages, message_bytes) = unsafe { ((*header).messages, (*header).message_bytes) };
    let sane = messages <= MOST_MESSAGES as usize && message_bytes <= MOST_BYTES as usize;
    if !sane || queue_bytes(messages, message_bytes) > size {
        munmap(header.cast(), size);
        return Err(Errno(EINVAL));
    }
    Ok(Queue {
        header,
        bytes: size,
        messages,
        message_bytes,
        access: flags & O_ACCMODE,
        nonblocking: AtomicU32::new(u32::from(flags & O_NONBLOCK != 0)),
    })
}

struct Locked<'a>(&'a Header);

impl Drop for Locked<'_> {
    fn drop(&mut self) {
        unsafe { pthread_mutex_unlock((&raw const self.0.lock).cast_mut()) };
    }
}

impl Queue {
    fn header(&self) -> &Header {
        unsafe { &*self.header }
    }

    fn lock(&self) -> Result<Locked<'_>, Errno> {
        let header = self.header();
        let lock = (&raw const header.lock).cast_mut();
        match unsafe { pthread_mutex_lock(lock) } {
            0 => {}
            EOWNERDEAD => {
                unsafe { pthread_mutex_consistent(lock) };
                let used = (0..self.messages).filter(|&i| self.slot(i).is_used()).count();
                header.held.store(used, Ordering::Relaxed);
            }
            e => return Err(Errno(e)),
        }
        Ok(Locked(header))
    }

    fn at(&self, index: usize) -> *mut u8 {
        let offset = size_of::<Header>() + index * slot_bytes(self.message_bytes);
        unsafe { self.header.cast::<u8>().add(offset) }
    }

    fn slot(&self, index: usize) -> &Slot {
        unsafe { &*self.at(index).cast::<Slot>() }
    }

    fn data(&self, index: usize) -> *mut u8 {
        unsafe { self.at(index).add(size_of::<Slot>()) }
    }

    fn may(&self, refused: c_int) -> Result<(), Errno> {
        match self.access == refused {
            true => Err(Errno(EBADF)),
            false => Ok(()),
        }
    }

    fn pause(&self, cond: &PthreadCond, until: *const Timespec) -> Result<(), Errno> {
        if self.nonblocking.load(Ordering::Relaxed) != 0 {
            return Err(Errno(EAGAIN));
        }
        let lock = (&raw const self.header().lock).cast_mut();
        match unsafe { pthread_cond_timedwait((&raw const *cond).cast_mut(), lock, until) } {
            0 => Ok(()),
            EOWNERDEAD => check(unsafe { pthread_mutex_consistent(lock) }),
            e => Err(Errno(e)),
        }
    }

    fn send(&self, message: &[u8], priority: c_uint, until: *const Timespec) -> Result<c_int, Errno> {
        self.may(O_RDONLY)?;
        let header = self.header();
        if priority >= MQ_PRIO_MAX {
            return Err(Errno(EINVAL));
        }
        if message.len() > self.message_bytes {
            return Err(Errno(EMSGSIZE));
        }
        let locked = self.lock()?;
        let index = loop {
            match (0..self.messages).find(|&i| !self.slot(i).is_used()) {
                Some(index) => break index,
                None => self.pause(&header.freed, until)?,
            }
        };
        unsafe { core::ptr::copy_nonoverlapping(message.as_ptr(), self.data(index), message.len()) };
        let slot = self.slot(index);
        slot.length.store(message.len() as u32, Ordering::Relaxed);
        slot.priority.store(priority, Ordering::Relaxed);
        let order = header.sent.fetch_add(1, Ordering::Relaxed) + 1;
        slot.order.store(order, Ordering::Release);
        let was_empty = header.held.fetch_add(1, Ordering::Relaxed) == 0;
        unsafe { pthread_cond_signal((&raw const header.arrived).cast_mut()) };
        let unattended = was_empty && header.readers.load(Ordering::Relaxed) == 0;
        let listener = match unattended {
            true => header.listener.swap(NOBODY, Ordering::Relaxed),
            false => NOBODY,
        };
        let signal = header.signal.load(Ordering::Relaxed) as c_int;
        let value = header.value.load(Ordering::Relaxed);
        drop(locked);
        if listener != NOBODY && signal != 0 {
            let saved = errno::get();
            crate::signal::sigqueue(listener as c_int, signal, value);
            errno::set(Errno(saved));
        }
        Ok(0)
    }

    fn first(&self) -> Option<usize> {
        let rank = |&i: &usize| {
            let slot = self.slot(i);
            let order = slot.order.load(Ordering::Relaxed);
            (slot.priority.load(Ordering::Relaxed), u64::MAX - order)
        };
        (0..self.messages).filter(|&i| self.slot(i).is_used()).max_by_key(rank)
    }

    fn receive(&self, out: &mut [u8], priority: *mut c_uint, until: *const Timespec) -> Result<isize, Errno> {
        self.may(O_WRONLY)?;
        let header = self.header();
        if out.len() < self.message_bytes {
            return Err(Errno(EMSGSIZE));
        }
        let _locked = self.lock()?;
        let index = loop {
            if let Some(index) = self.first() {
                break index;
            }
            header.readers.fetch_add(1, Ordering::Relaxed);
            let paused = self.pause(&header.arrived, until);
            header.readers.fetch_sub(1, Ordering::Relaxed);
            paused?;
        };
        let slot = self.slot(index);
        let length = (slot.length.load(Ordering::Relaxed) as usize).min(self.message_bytes);
        unsafe { core::ptr::copy_nonoverlapping(self.data(index), out.as_mut_ptr(), length) };
        if let Some(priority) = unsafe { priority.as_mut() } {
            *priority = slot.priority.load(Ordering::Relaxed);
        }
        slot.order.store(0, Ordering::Release);
        header.held.fetch_sub(1, Ordering::Relaxed);
        unsafe { pthread_cond_signal((&raw const header.freed).cast_mut()) };
        Ok(length as isize)
    }

    fn listen(&self, event: *const SigEvent) -> Result<c_int, Errno> {
        let own = crate::unistd::getpid() as u32;
        let header = self.header();
        let _locked = self.lock()?;
        let Some(event) = (unsafe { event.as_ref() }) else {
            let _ = header
                .listener
                .compare_exchange(own, NOBODY, Ordering::Relaxed, Ordering::Relaxed);
            return Ok(0);
        };
        let number = match event.sigev_notify {
            SIGEV_NONE => 0,
            SIGEV_SIGNAL => u32::from(crate::signal::number_or_probe(event.sigev_signo)?),
            _ => return Err(Errno(ENOTSUP)),
        };
        let current = header.listener.load(Ordering::Relaxed);
        if current != NOBODY && crate::job::is_alive(current) {
            return Err(Errno(EBUSY));
        }
        header.signal.store(number, Ordering::Relaxed);
        header.value.store(event.sigev_value, Ordering::Relaxed);
        header.listener.store(own, Ordering::Relaxed);
        Ok(0)
    }

    fn attributes(&self) -> MqAttr {
        let header = self.header();
        let nonblocking = self.nonblocking.load(Ordering::Relaxed) != 0;
        MqAttr {
            mq_flags: if nonblocking { c_long::from(O_NONBLOCK) } else { 0 },
            mq_maxmsg: self.messages as c_long,
            mq_msgsize: self.message_bytes as c_long,
            mq_curmsgs: header.held.load(Ordering::Relaxed) as c_long,
        }
    }
}

impl Slot {
    fn is_used(&self) -> bool {
        self.order.load(Ordering::Acquire) != 0
    }
}

const FAILED: *mut Queue = usize::MAX as *mut Queue;

fn queue<'a>(descriptor: *mut Queue) -> Result<&'a Queue, Errno> {
    match descriptor.is_null() || descriptor == FAILED {
        true => Err(Errno(EBADF)),
        false => Ok(unsafe { &*descriptor }),
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn mq_open(name: *const c_char, flags: c_int, mut args: ...) -> *mut Queue {
    let (mode, attr) = match flags & O_CREAT {
        0 => (0, core::ptr::null()),
        _ => unsafe { (args.next_arg::<c_uint>(), args.next_arg::<*const MqAttr>()) },
    };
    let opened = shared_path(name, PREFIX)
        .and_then(|path| obtain(&path, flags, mode, attr))
        .and_then(|fd| attach(&fd, flags));
    match opened {
        Ok(queue) => alloc::boxed::Box::into_raw(alloc::boxed::Box::new(queue)),
        Err(e) => {
            errno::set(e);
            FAILED
        }
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn mq_close(descriptor: *mut Queue) -> c_int {
    errno::status(queue(descriptor).map(|q| {
        let _ = q.listen(core::ptr::null());
        munmap(q.header.cast::<c_void>(), q.bytes);
        drop(unsafe { alloc::boxed::Box::from_raw(descriptor) });
        0
    }))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn mq_unlink(name: *const c_char) -> c_int {
    let removed =
        shared_path(name, PREFIX).and_then(|path| crate::unistd::remove_at(AT_FDCWD, path.as_ptr().cast(), 0));
    errno::status(removed)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn mq_send(
    descriptor: *mut Queue,
    message: *const c_char,
    length: usize,
    priority: c_uint,
) -> c_int {
    unsafe { mq_timedsend(descriptor, message, length, priority, core::ptr::null()) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn mq_timedsend(
    descriptor: *mut Queue,
    message: *const c_char,
    length: usize,
    priority: c_uint,
    until: *const Timespec,
) -> c_int {
    let message = match length {
        0 => &[][..],
        _ => unsafe { core::slice::from_raw_parts(message.cast::<u8>(), length) },
    };
    errno::status(queue(descriptor).and_then(|q| q.send(message, priority, until)))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn mq_receive(
    descriptor: *mut Queue,
    out: *mut c_char,
    length: usize,
    priority: *mut c_uint,
) -> isize {
    unsafe { mq_timedreceive(descriptor, out, length, priority, core::ptr::null()) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn mq_timedreceive(
    descriptor: *mut Queue,
    out: *mut c_char,
    length: usize,
    priority: *mut c_uint,
    until: *const Timespec,
) -> isize {
    let received = queue(descriptor).and_then(|q| match out.is_null() {
        true => Err(Errno(EINVAL)),
        false => {
            let out = unsafe { core::slice::from_raw_parts_mut(out.cast::<u8>(), length) };
            q.receive(out, priority, until)
        }
    });
    errno::size(received)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn mq_getattr(descriptor: *mut Queue, out: *mut MqAttr) -> c_int {
    errno::status(queue(descriptor).and_then(|q| match out.is_null() {
        true => Err(Errno(EINVAL)),
        false => {
            unsafe { out.write(q.attributes()) };
            Ok(0)
        }
    }))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn mq_setattr(descriptor: *mut Queue, new: *const MqAttr, old: *mut MqAttr) -> c_int {
    errno::status(queue(descriptor).and_then(|q| {
        let new = unsafe { new.as_ref() }.ok_or(Errno(EINVAL))?;
        if !old.is_null() {
            unsafe { old.write(q.attributes()) };
        }
        let nonblocking = new.mq_flags & c_long::from(O_NONBLOCK) != 0;
        q.nonblocking.store(u32::from(nonblocking), Ordering::Relaxed);
        Ok(0)
    }))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn mq_notify(descriptor: *mut Queue, event: *const SigEvent) -> c_int {
    errno::status(queue(descriptor).and_then(|q| q.listen(event)))
}
