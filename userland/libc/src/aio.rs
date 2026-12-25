use alloc::boxed::Box;
use alloc::collections::VecDeque;
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::ffi::{c_int, c_void};
use core::mem::MaybeUninit;
use core::ptr;
use core::sync::atomic::{AtomicI32, AtomicIsize, AtomicU32, Ordering};

use crate::errno::{self, EAGAIN, EBADF, ECANCELED, EINPROGRESS, EINVAL, EIO, Errno};
use crate::fcntl::O_SYNC;
use crate::futex;
use crate::pthread::{PthreadAttr, PthreadT, pthread_create, pthread_detach};
use crate::signal::{SIG_SETMASK, SigSet, pthread_sigmask, sigfillset, sigqueue};
use crate::spin::Spin;
use crate::stat::fsync;
use crate::time::Timespec;
use crate::timer::{SIGEV_NONE, SIGEV_SIGNAL, SIGEV_THREAD, SigEvent};
use crate::unistd::{getpid, pread, pwrite};

const AIO_CANCELED: c_int = 1;
const AIO_NOTCANCELED: c_int = 2;
const AIO_ALLDONE: c_int = 3;
const LIO_NOP: c_int = 0;
const LIO_WRITE: c_int = 1;
const LIO_READ: c_int = 2;
const LIO_NOWAIT: c_int = 0;
const LIO_WAIT: c_int = 1;
const AIO_LISTIO_MAX: usize = 1024;
const MAX_QUEUED: usize = 4096;
const MAX_WORKERS: usize = 4;
const IDLE_NS: u64 = 1_000_000_000;

#[repr(C)]
pub struct Aiocb {
    aio_fildes: c_int,
    aio_lio_opcode: c_int,
    aio_offset: i64,
    aio_buf: *mut c_void,
    aio_nbytes: usize,
    aio_reqprio: c_int,
    state: AtomicI32,
    result: AtomicIsize,
    aio_sigevent: SigEvent,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Work {
    Read,
    Write,
    Sync,
}

#[derive(Clone, Copy)]
struct Notice {
    how: c_int,
    number: c_int,
    value: usize,
    function: Option<extern "C" fn(usize)>,
    attributes: *const PthreadAttr,
}

struct Batch {
    left: AtomicU32,
    notice: Notice,
}

struct Request {
    control: *mut Aiocb,
    fd: c_int,
    work: Work,
    batch: Option<Arc<Batch>>,
}

unsafe impl Send for Request {}
unsafe impl Send for Notice {}
unsafe impl Sync for Notice {}

struct Engine {
    queue: VecDeque<Request>,
    busy: Vec<c_int>,
    workers: usize,
    idle: usize,
}

static ENGINE: Spin<Engine> = Spin::new(Engine {
    queue: VecDeque::new(),
    busy: Vec::new(),
    workers: 0,
    idle: 0,
});
static ARRIVALS: AtomicU32 = AtomicU32::new(0);
static COMPLETIONS: AtomicU32 = AtomicU32::new(0);

struct Call {
    function: extern "C" fn(usize),
    value: usize,
}

extern "C" fn run_call(call: *mut c_void) -> *mut c_void {
    let Call { function, value } = *unsafe { Box::from_raw(call.cast::<Call>()) };
    function(value);
    ptr::null_mut()
}

fn start_detached(
    attributes: *const PthreadAttr,
    run: extern "C" fn(*mut c_void) -> *mut c_void,
    argument: *mut c_void,
) -> bool {
    let mut thread: PthreadT = 0;
    let started = unsafe { pthread_create(&mut thread, attributes, run, argument) } == 0;
    if started {
        unsafe { pthread_detach(thread) };
    }
    started
}

impl Notice {
    const NONE: Self = Self {
        how: SIGEV_NONE,
        number: 0,
        value: 0,
        function: None,
        attributes: ptr::null(),
    };

    fn of(event: &SigEvent) -> Result<Self, Errno> {
        let notice = Self {
            how: event.sigev_notify,
            number: event.sigev_signo,
            value: event.sigev_value,
            function: event.function,
            attributes: event.attributes,
        };
        let valid = match notice.how {
            SIGEV_NONE => true,
            SIGEV_SIGNAL => u8::try_from(notice.number).is_ok_and(hxproto::proc::signal::is_valid),
            SIGEV_THREAD => notice.function.is_some(),
            _ => false,
        };
        valid.then_some(notice).ok_or(Errno(EINVAL))
    }

    fn send(self) {
        match (self.how, self.function) {
            (SIGEV_SIGNAL, _) => {
                sigqueue(getpid(), self.number, self.value);
            }
            (SIGEV_THREAD, Some(function)) => {
                let call = Box::into_raw(Box::new(Call {
                    function,
                    value: self.value,
                }));
                if !start_detached(self.attributes, run_call, call.cast()) {
                    drop(unsafe { Box::from_raw(call) });
                    function(self.value);
                }
            }
            _ => {}
        }
    }
}

fn perform(request: &Request) -> Result<isize, Errno> {
    let control = unsafe { &*request.control };
    let (buffer, bytes, offset) = (control.aio_buf, control.aio_nbytes, control.aio_offset);
    let done = match request.work {
        Work::Read => unsafe { pread(request.fd, buffer, bytes, offset) },
        Work::Write => unsafe { pwrite(request.fd, buffer, bytes, offset) },
        Work::Sync => fsync(request.fd) as isize,
    };
    match done {
        n if n < 0 => Err(Errno(errno::get())),
        n => Ok(n),
    }
}

fn complete(request: Request, outcome: Result<isize, Errno>) {
    let control = unsafe { &*request.control };
    let notice = Notice::of(&control.aio_sigevent).unwrap_or(Notice::NONE);
    let (result, state) = match outcome {
        Ok(n) => (n, 0),
        Err(Errno(e)) => (-1, e),
    };
    control.result.store(result, Ordering::Relaxed);
    control.state.store(state, Ordering::Release);
    COMPLETIONS.fetch_add(1, Ordering::AcqRel);
    futex::wake_all(&COMPLETIONS);
    notice.send();
    if let Some(batch) = request.batch
        && batch.left.fetch_sub(1, Ordering::AcqRel) == 1
    {
        futex::wake_all(&batch.left);
        batch.notice.send();
    }
}

impl Engine {
    fn next(&mut self) -> Option<Request> {
        let at = self.queue.iter().position(|r| !self.busy.contains(&r.fd))?;
        let request = self.queue.remove(at)?;
        self.busy.push(request.fd);
        Some(request)
    }

    fn finished(&mut self, fd: c_int) {
        if let Some(at) = self.busy.iter().position(|&b| b == fd) {
            self.busy.swap_remove(at);
        }
    }
}

fn announce() {
    ARRIVALS.fetch_add(1, Ordering::AcqRel);
    futex::wake_all(&ARRIVALS);
}

fn next_or_retire() -> Option<Request> {
    let mut deadline = None;
    loop {
        let seen = ARRIVALS.load(Ordering::Acquire);
        let expired = deadline.is_some_and(|d| hxrt::time::ticks() >= d);
        let found = ENGINE.with(|e| {
            let found = e.next();
            match found.is_some() {
                true => {}
                false if expired => e.workers -= 1,
                false => e.idle += 1,
            }
            found
        });
        if found.is_some() || expired {
            return found;
        }
        let until = *deadline.get_or_insert_with(|| crate::park::deadline_after_ns(IDLE_NS));
        let _ = futex::wait_until(&ARRIVALS, seen, Some(until));
        ENGINE.with(|e| e.idle -= 1);
    }
}

extern "C" fn serve(_: *mut c_void) -> *mut c_void {
    while let Some(request) = next_or_retire() {
        let fd = request.fd;
        let outcome = perform(&request);
        ENGINE.with(|e| e.finished(fd));
        complete(request, outcome);
        announce();
    }
    ptr::null_mut()
}

fn start_worker() -> bool {
    let mut all = MaybeUninit::<SigSet>::uninit();
    let mut old = MaybeUninit::<SigSet>::uninit();
    unsafe {
        sigfillset(all.as_mut_ptr());
        pthread_sigmask(SIG_SETMASK, all.as_ptr(), old.as_mut_ptr());
        let started = start_detached(ptr::null(), serve, ptr::null_mut());
        pthread_sigmask(SIG_SETMASK, old.as_ptr(), ptr::null_mut());
        started
    }
}

fn ensure_worker() -> Result<(), Errno> {
    let needed = ENGINE.with(|e| {
        let needed = e.idle == 0 && e.workers < MAX_WORKERS;
        e.workers += usize::from(needed);
        needed
    });
    if !needed || start_worker() {
        return Ok(());
    }
    let others = ENGINE.with(|e| {
        e.workers -= 1;
        e.workers
    });
    if others > 0 { Ok(()) } else { Err(Errno(EAGAIN)) }
}

fn withdraw(control: *mut Aiocb) -> Option<Request> {
    ENGINE.with(|e| {
        let at = e.queue.iter().position(|r| ptr::eq(r.control, control))?;
        e.queue.remove(at)
    })
}

fn submit(control: *mut Aiocb, work: Work, batch: Option<Arc<Batch>>) -> Result<(), Errno> {
    let request = unsafe { control.as_ref() }.ok_or(Errno(EINVAL))?;
    let fd = request.aio_fildes;
    crate::state::lock()?.fd(fd)?;
    Notice::of(&request.aio_sigevent)?;
    let transfers = work != Work::Sync;
    if request.aio_reqprio < 0 || transfers && (request.aio_offset < 0 || isize::try_from(request.aio_nbytes).is_err())
    {
        return Err(Errno(EINVAL));
    }
    request.result.store(-1, Ordering::Relaxed);
    request.state.store(EINPROGRESS, Ordering::Release);
    let queued = ENGINE.with(|e| {
        let room =
            e.queue.len() < MAX_QUEUED && e.queue.try_reserve(1).is_ok() && e.busy.try_reserve(MAX_WORKERS).is_ok();
        if room {
            e.queue.push_back(Request {
                control,
                fd,
                work,
                batch,
            });
        }
        room
    });
    let started = match queued {
        true => ensure_worker(),
        false => Err(Errno(EAGAIN)),
    };
    if let Err(e) = started
        && (!queued || withdraw(control).is_some())
    {
        request.state.store(e.0, Ordering::Release);
        return Err(e);
    }
    announce();
    Ok(())
}

fn submitted(control: *mut Aiocb, work: Work) -> c_int {
    errno::status(submit(control, work, None).map(|()| 0))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn aio_read(control: *mut Aiocb) -> c_int {
    submitted(control, Work::Read)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn aio_write(control: *mut Aiocb) -> c_int {
    submitted(control, Work::Write)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn aio_fsync(operation: c_int, control: *mut Aiocb) -> c_int {
    match operation {
        O_SYNC => submitted(control, Work::Sync),
        _ => errno::status(Err(Errno(EINVAL))),
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn aio_error(control: *const Aiocb) -> c_int {
    match unsafe { control.as_ref() } {
        Some(c) => c.state.load(Ordering::Acquire),
        None => errno::status(Err(Errno(EINVAL))),
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn aio_return(control: *mut Aiocb) -> isize {
    let Some(c) = (unsafe { control.as_ref() }) else {
        return errno::size(Err(Errno(EINVAL)));
    };
    match c.state.load(Ordering::Acquire) {
        EINPROGRESS => errno::size(Err(Errno(EINVAL))),
        0 => c.result.load(Ordering::Relaxed),
        e => errno::size(Err(Errno(e))),
    }
}

fn controls<'a>(list: *const *mut Aiocb, count: c_int) -> Result<&'a [*mut Aiocb], Errno> {
    let count = usize::try_from(count)
        .ok()
        .filter(|&n| n <= AIO_LISTIO_MAX)
        .ok_or(Errno(EINVAL))?;
    match (count, list.is_null()) {
        (0, _) => Ok(&[]),
        (_, true) => Err(Errno(EINVAL)),
        _ => Ok(unsafe { core::slice::from_raw_parts(list, count) }),
    }
}

fn pending(control: *mut Aiocb) -> Option<bool> {
    unsafe { control.as_ref() }.map(|c| c.state.load(Ordering::Acquire) == EINPROGRESS)
}

fn suspend(list: &[*mut Aiocb], deadline: Option<u64>) -> Result<c_int, Errno> {
    loop {
        let seen = COMPLETIONS.load(Ordering::Acquire);
        let mut waiting = list.iter().filter_map(|&c| pending(c)).peekable();
        if waiting.peek().is_none() || waiting.any(|p| !p) {
            return Ok(0);
        }
        if deadline.is_some_and(|d| hxrt::time::ticks() >= d) {
            return Err(Errno(EAGAIN));
        }
        match futex::wait_cancellable(&COMPLETIONS, seen, deadline) {
            Err(Errno(e @ (errno::EINTR | errno::ECANCELED))) => {
                crate::pthread::testcancel();
                return Err(Errno(if e == errno::ECANCELED { errno::EINTR } else { e }));
            }
            _ => continue,
        }
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn aio_suspend(list: *const *mut Aiocb, count: c_int, timeout: *const Timespec) -> c_int {
    crate::pthread::testcancel();
    let deadline = crate::poll::deadline_of(unsafe { timeout.as_ref() });
    errno::status(deadline.and_then(|d| suspend(controls(list, count)?, d)))
}

fn cancel(fd: c_int, control: *mut Aiocb) -> Result<c_int, Errno> {
    crate::state::lock()?.fd(fd)?;
    if let Some(c) = unsafe { control.as_ref() }
        && c.aio_fildes != fd
    {
        return Err(Errno(EBADF));
    }
    let chosen = |r: &Request| r.fd == fd && (control.is_null() || ptr::eq(r.control, control));
    let (removed, running) = ENGINE.with(|e| {
        let mut removed = Vec::new();
        while let Some(at) = e.queue.iter().position(chosen) {
            removed.extend(e.queue.remove(at));
        }
        (removed, e.busy.contains(&fd))
    });
    let any = !removed.is_empty();
    for request in removed {
        complete(request, Err(Errno(ECANCELED)));
    }
    let running = match pending(control) {
        Some(waits) => waits,
        None => running,
    };
    Ok(match (running, any) {
        (true, _) => AIO_NOTCANCELED,
        (false, true) => AIO_CANCELED,
        (false, false) => AIO_ALLDONE,
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn aio_cancel(fd: c_int, control: *mut Aiocb) -> c_int {
    errno::status(cancel(fd, control))
}

fn finish_batch(batch: &Batch) -> Result<(), Errno> {
    loop {
        let left = batch.left.load(Ordering::Acquire);
        if left == 0 {
            return Ok(());
        }
        if let Err(Errno(errno::EINTR)) = futex::wait_until(&batch.left, left, None) {
            return Err(Errno(errno::EINTR));
        }
    }
}

fn list_io(mode: c_int, list: &[*mut Aiocb], notice: Notice) -> Result<c_int, Errno> {
    let batch = Arc::new(Batch {
        left: AtomicU32::new(1),
        notice: if mode == LIO_WAIT { Notice::NONE } else { notice },
    });
    let mut refused = None;
    for &control in list {
        let Some(c) = (unsafe { control.as_ref() }) else {
            continue;
        };
        let work = match c.aio_lio_opcode {
            LIO_NOP => continue,
            LIO_READ => Ok(Work::Read),
            LIO_WRITE => Ok(Work::Write),
            _ => Err(Errno(EINVAL)),
        };
        batch.left.fetch_add(1, Ordering::AcqRel);
        if let Err(e) = work.and_then(|work| submit(control, work, Some(batch.clone()))) {
            c.state.store(e.0, Ordering::Release);
            batch.left.fetch_sub(1, Ordering::AcqRel);
            refused = Some(e);
        }
    }
    if batch.left.fetch_sub(1, Ordering::AcqRel) == 1 {
        batch.notice.send();
    }
    if mode == LIO_WAIT {
        finish_batch(&batch)?;
    }
    let failed = |c: &*mut Aiocb| {
        unsafe { c.as_ref() }.is_some_and(|c| c.aio_lio_opcode != LIO_NOP && c.state.load(Ordering::Acquire) != 0)
    };
    match refused {
        Some(Errno(EAGAIN)) => Err(Errno(EAGAIN)),
        Some(_) => Err(Errno(EIO)),
        None if mode == LIO_WAIT && list.iter().any(failed) => Err(Errno(EIO)),
        None => Ok(0),
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn lio_listio(
    mode: c_int,
    list: *const *mut Aiocb,
    count: c_int,
    event: *const SigEvent,
) -> c_int {
    if !matches!(mode, LIO_WAIT | LIO_NOWAIT) {
        return errno::status(Err(Errno(EINVAL)));
    }
    let notice = unsafe { event.as_ref() }.map_or(Ok(Notice::NONE), Notice::of);
    errno::status(notice.and_then(|notice| list_io(mode, controls(list, count)?, notice)))
}

pub(crate) fn is_quiet() -> bool {
    ENGINE.is_free()
}

pub(crate) fn forget_all() {
    ENGINE.with(|e| {
        e.queue.clear();
        e.busy.clear();
        e.workers = 0;
        e.idle = 0;
    });
}
