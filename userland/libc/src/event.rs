use alloc::collections::BTreeMap;
use alloc::vec::Vec;
use core::ffi::{c_int, c_short, c_uint, c_ushort, c_void};
use core::ops::Bound;
use core::ptr;
use core::sync::atomic::{AtomicPtr, AtomicU32, Ordering};

use hxproto::Cap;
use hxproto::vfs::{NODE_EVENTS, READY_ERROR, READY_HANGUP, READY_READ, READY_WRITE};
use hxrt::ipc::Notification;
use hxrt::sync::Mutex;
use hxrt::sys::abi::CPtr;

use crate::errno::{self, EAGAIN, EBADF, EEXIST, EFAULT, EINTR, EINVAL, ENOENT, ENOMEM, ESRCH, Errno};
use crate::fcntl::{AT_FDCWD, O_CLOEXEC, O_NONBLOCK, O_RDWR};
use crate::interrupt::{self, Attention};
use crate::park::{self, Wake};
use crate::signal::NSIG;
use crate::state;
use crate::time::Timespec;

pub const EVFILT_READ: c_short = -1;
pub const EVFILT_WRITE: c_short = -2;
pub const EVFILT_VNODE: c_short = -4;
pub const EVFILT_PROC: c_short = -5;
pub const EVFILT_SIGNAL: c_short = -6;
pub const EVFILT_TIMER: c_short = -7;
pub const EVFILT_USER: c_short = -11;
const INTEREST: c_short = c_short::MIN;

pub const EV_ADD: c_ushort = 0x0001;
pub const EV_DELETE: c_ushort = 0x0002;
pub const EV_ENABLE: c_ushort = 0x0004;
pub const EV_DISABLE: c_ushort = 0x0008;
pub const EV_ONESHOT: c_ushort = 0x0010;
pub const EV_CLEAR: c_ushort = 0x0020;
pub const EV_RECEIPT: c_ushort = 0x0040;
pub const EV_DISPATCH: c_ushort = 0x0080;
pub const EV_ERROR: c_ushort = 0x4000;
pub const EV_EOF: c_ushort = 0x8000;

pub const NOTE_FFAND: c_uint = 0x4000_0000;
pub const NOTE_FFOR: c_uint = 0x8000_0000;
pub const NOTE_FFCOPY: c_uint = 0xc000_0000;
pub const NOTE_FFCTRLMASK: c_uint = 0xc000_0000;
pub const NOTE_FFLAGSMASK: c_uint = 0x00ff_ffff;
pub const NOTE_TRIGGER: c_uint = 0x0100_0000;

pub const NOTE_EXIT: c_uint = 0x8000_0000;
const GONE_STATUS: c_int = 0;

pub const NOTE_SECONDS: c_uint = 0x1;
pub const NOTE_MSECONDS: c_uint = 0x2;
pub const NOTE_USECONDS: c_uint = 0x4;
pub const NOTE_NSECONDS: c_uint = 0x8;
pub const NOTE_ABSTIME: c_uint = 0x10;
const TIMER_UNITS: c_uint = NOTE_SECONDS | NOTE_MSECONDS | NOTE_USECONDS | NOTE_NSECONDS;

const NANOS_PER_SECOND: u64 = 1_000_000_000;
const NESTING: usize = 5;
const MAX_QUEUES: usize = 64;
const MAX_EVENTS: usize = 1 << 16;
const KEPT_FLAGS: c_ushort = EV_ONESHOT | EV_CLEAR | EV_DISPATCH;

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Kevent {
    pub ident: usize,
    pub filter: c_short,
    pub flags: c_ushort,
    pub fflags: c_uint,
    pub data: i64,
    pub udata: *mut c_void,
    pub ext: [u64; 4],
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Direction {
    Read,
    Write,
}

impl Direction {
    const fn filter(self) -> c_short {
        match self {
            Self::Read => EVFILT_READ,
            Self::Write => EVFILT_WRITE,
        }
    }

    const fn readiness(self) -> u16 {
        match self {
            Self::Read => READY_READ,
            Self::Write => READY_WRITE,
        }
    }
}

#[derive(Clone, Copy)]
enum Source {
    Descriptor { direction: Direction, reported: bool },
    Signal { seen: u32 },
    Process { ended: bool },
    Timer { period: u64, next: u64, periodic: bool },
    User { triggered: bool },
    File { stamp: u64, pending: c_uint },
    Interest { wanted: u16, reported: u16 },
}

pub(crate) struct Interest {
    pub wanted: u16,
    pub flags: c_ushort,
    pub requested: u32,
    pub data: usize,
}

#[derive(Clone, Copy)]
struct Note {
    flags: c_ushort,
    fflags: c_uint,
    udata: usize,
    enabled: bool,
    source: Source,
}

#[derive(Default)]
struct Queue {
    notes: BTreeMap<(usize, c_short), Note>,
    sleepers: Vec<CPtr>,
    resume_after: Option<(usize, c_short)>,
}

struct Queues {
    open: BTreeMap<u32, Queue>,
    next: u32,
}

static QUEUES: AtomicPtr<Mutex<Queues>> = AtomicPtr::new(ptr::null_mut());
static CAUGHT: [AtomicU32; NSIG] = [const { AtomicU32::new(0) }; NSIG];

fn queues() -> Result<&'static Mutex<Queues>, Errno> {
    state::lazy(&QUEUES, || Queues {
        open: BTreeMap::new(),
        next: 1,
    })
}

pub(crate) fn signal_caught(number: c_int) {
    if let Some(count) = usize::try_from(number).ok().and_then(|n| CAUGHT.get(n)) {
        count.fetch_add(1, Ordering::AcqRel);
    }
}

pub(crate) fn wake_signal_watchers() {
    let Some(queues) = state::created(&QUEUES) else {
        return;
    };
    let watches = |queue: &&Queue| queue.notes.keys().any(|&(_, filter)| filter == EVFILT_SIGNAL);
    queues.lock().open.values().filter(watches).for_each(wake_sleepers);
}

pub(crate) fn forget_unused(queue: Option<u32>) {
    let Some(id) = queue else {
        return;
    };
    let still_open = state::lock().is_ok_and(|s| s.descriptors().iter().flatten().any(|fd| fd.queue == Some(id)));
    if !still_open && let Some(queues) = state::created(&QUEUES) {
        queues.lock().open.remove(&id);
    }
}

fn rearm(fd: c_int, direction: Direction) {
    let (Some(queues), Ok(ident)) = (state::created(&QUEUES), usize::try_from(fd)) else {
        return;
    };
    for queue in queues.lock().open.values_mut() {
        let mut hidden = false;
        if let Some(Note {
            source: Source::Descriptor { reported, .. },
            ..
        }) = queue.notes.get_mut(&(ident, direction.filter()))
        {
            hidden |= core::mem::take(reported);
        }
        if let Some(Note {
            source: Source::Interest { reported, .. },
            ..
        }) = queue.notes.get_mut(&(ident, INTEREST))
        {
            hidden |= *reported & direction.readiness() != 0;
            *reported &= !direction.readiness();
        }
        if hidden {
            wake_sleepers(queue);
        }
    }
}

pub(crate) fn transferred(
    fd: c_int,
    direction: Direction,
    wanted: usize,
    outcome: Result<isize, Errno>,
) -> Result<isize, Errno> {
    let drained = match outcome {
        Ok(moved) => moved > 0 && (moved as usize) < wanted,
        Err(e) => e == Errno(EAGAIN),
    };
    if drained {
        rearm(fd, direction);
    }
    if direction == Direction::Write && outcome.is_ok() {
        rearm(fd, Direction::Read);
    }
    outcome
}

pub(crate) fn forget_descriptor(fd: c_int) {
    let (Some(queues), Ok(ident)) = (state::created(&QUEUES), usize::try_from(fd)) else {
        return;
    };
    for queue in queues.lock().open.values_mut() {
        for filter in [EVFILT_READ, EVFILT_WRITE, EVFILT_VNODE, INTEREST] {
            queue.notes.remove(&(ident, filter));
        }
    }
}

pub(crate) fn queue_of(kq: c_int) -> Result<u32, Errno> {
    state::lock()?.fd(kq)?.queue.ok_or(Errno(EBADF))
}

const KQUEUE_CLOEXEC: c_uint = 1;

pub(crate) fn create(flags: c_int) -> Result<c_int, Errno> {
    let registry = queues()?;
    let id = {
        let mut queues = registry.lock();
        if queues.open.len() >= MAX_QUEUES {
            return Err(Errno(ENOMEM));
        }
        let id = queues.next;
        queues.next = queues.next.wrapping_add(1).max(1);
        queues.open.insert(id, Queue::default());
        id
    };
    let opened = crate::fcntl::open_at(AT_FDCWD, c"/dev/null".as_ptr(), O_RDWR | flags, 0);
    let fd = match opened {
        Ok(fd) => fd,
        Err(e) => {
            registry.lock().open.remove(&id);
            return Err(e);
        }
    };
    if let Ok(entry) = state::lock()?.fd_mut(fd) {
        entry.queue = Some(id);
    }
    Ok(fd)
}

#[unsafe(no_mangle)]
pub extern "C" fn kqueue() -> c_int {
    errno::status(create(O_CLOEXEC))
}

#[unsafe(no_mangle)]
pub extern "C" fn kqueue1(flags: c_int) -> c_int {
    errno::status(match flags & !(O_CLOEXEC | O_NONBLOCK) {
        0 => create(flags),
        _ => Err(Errno(EINVAL)),
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn kqueuex(flags: c_uint) -> c_int {
    errno::status(match flags {
        0 => create(0),
        KQUEUE_CLOEXEC => create(O_CLOEXEC),
        _ => Err(Errno(EINVAL)),
    })
}

fn unit_ns(unit: c_uint) -> u64 {
    match unit {
        NOTE_SECONDS => NANOS_PER_SECOND,
        NOTE_USECONDS => 1_000,
        NOTE_NSECONDS => 1,
        _ => 1_000_000,
    }
}

fn to_ticks(amount: i64, unit: c_uint) -> Result<u64, Errno> {
    let amount = u64::try_from(amount).map_err(|_| Errno(EINVAL))?;
    Ok(hxrt::time::ns_to_ticks(amount.saturating_mul(unit_ns(unit))))
}

fn absolute_deadline(amount: i64, unit: c_uint) -> Result<u64, Errno> {
    let amount = u64::try_from(amount).map_err(|_| Errno(EINVAL))?;
    let target = i64::try_from(amount.saturating_mul(unit_ns(unit))).unwrap_or(i64::MAX);
    let now = crate::time::now_ns(crate::time::CLOCK_REALTIME)?;
    let remaining = u64::try_from(target.saturating_sub(now)).unwrap_or(0);
    Ok(hxrt::time::ticks().saturating_add(hxrt::time::ns_to_ticks(remaining)))
}

fn timer(change: &Kevent) -> Result<Source, Errno> {
    let unit = change.fflags & TIMER_UNITS;
    if change.fflags & !(TIMER_UNITS | NOTE_ABSTIME) != 0
        || !matches!(unit, 0 | NOTE_SECONDS | NOTE_MSECONDS | NOTE_USECONDS | NOTE_NSECONDS)
    {
        return Err(Errno(EINVAL));
    }
    if change.fflags & NOTE_ABSTIME != 0 {
        return Ok(Source::Timer {
            period: 1,
            next: absolute_deadline(change.data, unit)?,
            periodic: false,
        });
    }
    let period = to_ticks(change.data, unit)?.max(1);
    Ok(Source::Timer {
        period,
        next: hxrt::time::ticks().saturating_add(period),
        periodic: change.flags & EV_ONESHOT == 0,
    })
}

fn process(change: &Kevent) -> Result<Source, Errno> {
    if change.fflags != NOTE_EXIT {
        return Err(Errno(EINVAL));
    }
    let pid = u64::try_from(change.ident).map_err(|_| Errno(ESRCH))?;
    match crate::job::processes()?.watch_exit(pid, 0, None) {
        Ok(_) => Ok(Source::Process { ended: false }),
        Err(hxproto::proc::Error::NoChild) => Err(Errno(ESRCH)),
        Err(e) => Err(e.into()),
    }
}

fn exit_status(ident: usize, watcher: Option<CPtr>) -> Option<c_int> {
    let service = crate::job::processes().ok()?;
    match service.watch_exit(ident as u64, watcher.unwrap_or(0) as u64, watcher.map(Cap::Slot)) {
        Ok(exit) => exit.map(|e| crate::wait::encode(e.how, e.code)),
        Err(_) => Some(GONE_STATUS),
    }
}

fn watched_file(change: &Kevent) -> Result<Source, Errno> {
    if change.fflags == 0 || change.fflags & !c_uint::from(NODE_EVENTS) != 0 {
        return Err(Errno(EINVAL));
    }
    let fd = c_int::try_from(change.ident).map_err(|_| Errno(EBADF))?;
    let file = state::lock()?.fd(fd)?.file;
    let (stamp, _) = state::file(file).node_events(0, 0, None).map_err(|e| match e {
        hxproto::vfs::Error::Unsupported => Errno(EINVAL),
        e => e.into(),
    })?;
    Ok(Source::File { stamp, pending: 0 })
}

fn source_for(change: &Kevent) -> Result<Source, Errno> {
    match change.filter {
        EVFILT_READ | EVFILT_WRITE => {
            let fd = c_int::try_from(change.ident).map_err(|_| Errno(EBADF))?;
            state::lock()?.fd(fd)?;
            Ok(Source::Descriptor {
                direction: match change.filter {
                    EVFILT_WRITE => Direction::Write,
                    _ => Direction::Read,
                },
                reported: false,
            })
        }
        EVFILT_SIGNAL => match CAUGHT.get(change.ident).filter(|_| change.ident != 0) {
            Some(count) => Ok(Source::Signal {
                seen: count.load(Ordering::Acquire),
            }),
            None => Err(Errno(EINVAL)),
        },
        EVFILT_TIMER => timer(change),
        EVFILT_PROC => process(change),
        EVFILT_VNODE => watched_file(change),
        EVFILT_USER => Ok(Source::User { triggered: false }),
        _ => Err(Errno(EINVAL)),
    }
}

fn user_flags(current: c_uint, change: c_uint) -> c_uint {
    let value = change & NOTE_FFLAGSMASK;
    match change & NOTE_FFCTRLMASK {
        NOTE_FFAND => current & value,
        NOTE_FFOR => current | value,
        NOTE_FFCOPY => value,
        _ => current,
    }
}

fn apply(queue: &mut Queue, change: &Kevent) -> Result<(), Errno> {
    let key = (change.ident, change.filter);
    if change.flags & EV_DELETE != 0 {
        return queue.notes.remove(&key).map(|_| ()).ok_or(Errno(ENOENT));
    }
    if change.flags & EV_ADD != 0 {
        let replaced = match queue.notes.get(&key) {
            Some(Note {
                source: Source::User { triggered },
                ..
            }) => Source::User { triggered: *triggered },
            Some(Note {
                source: Source::Descriptor { direction, .. },
                ..
            }) => Source::Descriptor {
                direction: *direction,
                reported: false,
            },
            Some(_) if change.filter != EVFILT_TIMER => queue.notes[&key].source,
            _ => source_for(change)?,
        };
        let fflags = match replaced {
            Source::User { .. } => user_flags(queue.notes.get(&key).map_or(0, |n| n.fflags), change.fflags),
            _ => change.fflags,
        };
        queue.notes.insert(
            key,
            Note {
                flags: change.flags & KEPT_FLAGS,
                fflags,
                udata: change.udata as usize,
                enabled: change.flags & EV_DISABLE == 0,
                source: replaced,
            },
        );
    }
    let note = queue.notes.get_mut(&key).ok_or(Errno(ENOENT))?;
    if change.flags & EV_ENABLE != 0 {
        note.enabled = true;
    }
    if change.flags & EV_DISABLE != 0 {
        note.enabled = false;
    }
    if let Source::User { triggered } = &mut note.source {
        if change.flags & EV_ADD == 0 {
            note.fflags = user_flags(note.fflags, change.fflags);
        }
        if change.fflags & NOTE_TRIGGER != 0 {
            *triggered = true;
        }
    }
    Ok(())
}

pub(crate) fn take_interest(id: u32, fd: c_int, interest: Interest, fresh: bool) -> Result<(), Errno> {
    let ident = usize::try_from(fd).map_err(|_| Errno(EBADF))?;
    open_descriptor(ident).ok_or(Errno(EBADF))?;
    let mut queues = queues()?.lock();
    let queue = queues.open.get_mut(&id).ok_or(Errno(EBADF))?;
    match (queue.notes.contains_key(&(ident, INTEREST)), fresh) {
        (true, true) => return Err(Errno(EEXIST)),
        (false, false) => return Err(Errno(ENOENT)),
        _ => {}
    }
    let note = Note {
        flags: interest.flags,
        fflags: interest.requested,
        udata: interest.data,
        enabled: true,
        source: Source::Interest {
            wanted: interest.wanted,
            reported: 0,
        },
    };
    queue.notes.insert((ident, INTEREST), note);
    wake_sleepers(queue);
    Ok(())
}

pub(crate) fn lose_interest(id: u32, fd: c_int) -> Result<(), Errno> {
    let ident = usize::try_from(fd).map_err(|_| Errno(EBADF))?;
    open_descriptor(ident).ok_or(Errno(EBADF))?;
    let mut queues = queues()?.lock();
    let queue = queues.open.get_mut(&id).ok_or(Errno(EBADF))?;
    queue.notes.remove(&(ident, INTEREST)).map(drop).ok_or(Errno(ENOENT))
}

struct Look<'a> {
    now: u64,
    watcher: Option<CPtr>,
    nested: &'a [usize],
}

struct Fired {
    data: i64,
    flags: c_ushort,
    fflags: Option<c_uint>,
}

impl Fired {
    const fn with(data: i64, flags: c_ushort) -> Self {
        Self {
            data,
            flags,
            fflags: None,
        }
    }
}

fn open_descriptor(ident: usize) -> Option<state::Fd> {
    state::lock().ok()?.fd(c_int::try_from(ident).ok()?).ok()
}

fn descriptor_ready(ident: usize, direction: Direction, look: &Look) -> Option<Fired> {
    let fd = open_descriptor(ident)?;
    if fd.queue.is_some() {
        return (direction == Direction::Read && look.nested.contains(&ident)).then_some(Fired::with(0, 0));
    }
    let file = state::file(fd.file);
    let wanted = direction.readiness();
    let ready = file.poll(wanted, look.watcher.map(Cap::Slot)).unwrap_or(READY_ERROR);
    let eof = match ready & (READY_HANGUP | READY_ERROR) {
        0 => 0,
        _ => EV_EOF,
    };
    if ready & wanted == 0 && eof == 0 {
        return None;
    }
    let (readable, writable) = file.waiting().unwrap_or_default();
    let data = match direction {
        Direction::Read => readable,
        Direction::Write => writable,
    };
    Some(Fired::with(data.into(), eof))
}

fn interest_ready(ident: usize, wanted: u16, look: &Look) -> u16 {
    let Some(fd) = open_descriptor(ident) else {
        return 0;
    };
    if fd.queue.is_some() {
        return if look.nested.contains(&ident) {
            wanted & READY_READ
        } else {
            0
        };
    }
    let ready = state::file(fd.file).poll(wanted, look.watcher.map(Cap::Slot));
    ready.unwrap_or(READY_ERROR) & (wanted | READY_HANGUP | READY_ERROR)
}

fn file_changed(ident: usize, note: &Note, look: &Look) -> Option<(u64, c_uint)> {
    let Source::File { stamp, pending } = note.source else {
        return None;
    };
    let watcher = look.watcher.filter(|_| pending == 0).map(Cap::Slot);
    let (stamp, events) = state::file(open_descriptor(ident)?.file)
        .node_events(stamp, note.fflags as u16, watcher)
        .ok()?;
    Some((stamp, pending | c_uint::from(events)))
}

fn ready(ident: usize, note: &mut Note, look: &Look) -> Option<Fired> {
    let clear = note.flags & EV_CLEAR != 0;
    let changed = file_changed(ident, note, look);
    match &mut note.source {
        Source::Descriptor { reported: true, .. } if clear => None,
        Source::Descriptor { direction, reported } => {
            let found = descriptor_ready(ident, *direction, look);
            *reported = found.is_some();
            found
        }
        Source::Interest { wanted, reported } => {
            let hidden = if clear { *reported } else { 0 };
            let found = interest_ready(ident, *wanted & !hidden, look) & !hidden;
            *reported = hidden | found;
            (found != 0).then_some(Fired::with(found.into(), 0))
        }
        Source::Signal { seen } => {
            let count = CAUGHT[ident].load(Ordering::Acquire);
            let fresh = count.wrapping_sub(*seen);
            *seen = count;
            (fresh > 0).then_some(Fired::with(i64::from(fresh), 0))
        }
        Source::Process { ended: true } => None,
        Source::Process { ended } => {
            let status = exit_status(ident, look.watcher)?;
            *ended = true;
            Some(Fired::with(status.into(), EV_EOF | EV_ONESHOT))
        }
        Source::Timer { period, next, periodic } => {
            if look.now < *next {
                return None;
            }
            let expirations = match *periodic {
                true => (look.now - *next) / *period + 1,
                false => 1,
            };
            *next = next.saturating_add(expirations.saturating_mul(*period));
            if !*periodic {
                note.enabled = false;
            }
            Some(Fired::with(i64::try_from(expirations).unwrap_or(i64::MAX), 0))
        }
        Source::User { triggered } => {
            let fired = *triggered;
            if clear {
                *triggered = false;
            }
            fired.then_some(Fired::with(0, 0))
        }
        Source::File { stamp, pending } => {
            let (latest, events) = changed?;
            (*stamp, *pending) = (latest, if clear { 0 } else { events });
            (events != 0).then_some(Fired {
                data: 0,
                flags: 0,
                fflags: Some(events),
            })
        }
    }
}

fn inner_queue(ident: usize, note: &Note) -> Option<u32> {
    match note.source {
        Source::Descriptor {
            direction: Direction::Read,
            ..
        } if note.enabled => open_descriptor(ident)?.queue,
        Source::Interest { wanted, .. } if note.enabled && wanted & READY_READ != 0 => open_descriptor(ident)?.queue,
        _ => None,
    }
}

fn members(open: &BTreeMap<u32, Queue>, id: u32) -> Vec<u32> {
    let mut found = alloc::vec![id];
    if open.len() < 2 {
        return found;
    }
    let mut at = 0;
    while let Some(queue) = found.get(at).and_then(|id| open.get(id)) {
        for (&(ident, _), note) in &queue.notes {
            if let Some(inner) = inner_queue(ident, note).filter(|inner| !found.contains(inner)) {
                found.push(inner);
            }
        }
        at += 1;
    }
    found
}

fn nested_ready(open: &BTreeMap<u32, Queue>, id: u32, watcher: Option<CPtr>, depth: usize) -> Vec<usize> {
    let Some(queue) = open.get(&id).filter(|_| depth > 0 && open.len() > 1) else {
        return Vec::new();
    };
    let is_ready = |(&(ident, _), note): (&(usize, c_short), &Note)| {
        let inner = inner_queue(ident, note)?;
        pending(open, inner, watcher, depth - 1).then_some(ident)
    };
    queue.notes.iter().filter_map(is_ready).collect()
}

fn pending(open: &BTreeMap<u32, Queue>, id: u32, watcher: Option<CPtr>, depth: usize) -> bool {
    let nested = nested_ready(open, id, watcher, depth);
    let look = Look {
        now: hxrt::time::ticks(),
        watcher,
        nested: &nested,
    };
    open.get(&id).is_some_and(|queue| {
        let armed = queue.notes.iter().filter(|(_, note)| note.enabled);
        armed.fold(false, |found, (&(ident, _), note)| {
            found | ready(ident, &mut note.clone(), &look).is_some()
        })
    })
}

pub(crate) fn poll(id: u32, watcher: Option<CPtr>) -> bool {
    let Some(queues) = state::created(&QUEUES) else {
        return false;
    };
    let mut queues = queues.lock();
    let found = pending(&queues.open, id, watcher, NESTING);
    if !found {
        await_changes(&mut queues.open, id, watcher);
    }
    found
}

pub(crate) fn next_timer(id: u32) -> Option<u64> {
    earliest_timer(&state::created(&QUEUES)?.lock().open, id)
}

fn await_changes(open: &mut BTreeMap<u32, Queue>, id: u32, watcher: Option<CPtr>) {
    let Some(watcher) = watcher else { return };
    for member in members(open, id) {
        if let Some(queue) = open.get_mut(&member) {
            queue.sleepers.push(watcher);
        }
    }
}

fn collect(queue: &mut Queue, out: &mut [Kevent], look: &Look) -> usize {
    let turn = queue.resume_after.take();
    let first = turn.map_or(Bound::Unbounded, Bound::Excluded);
    let mut filled = collect_within(queue, (first, Bound::Unbounded), out, look);
    if let Some(turn) = turn {
        filled += collect_within(
            queue,
            (Bound::Unbounded, Bound::Included(turn)),
            &mut out[filled..],
            look,
        );
    }
    if filled == out.len() {
        queue.resume_after = out.last().map(|event| (event.ident, event.filter));
    }
    filled
}

type Span = (Bound<(usize, c_short)>, Bound<(usize, c_short)>);

fn collect_within(queue: &mut Queue, span: Span, out: &mut [Kevent], look: &Look) -> usize {
    let mut filled = 0;
    let mut finished = Vec::new();
    for (&(ident, filter), note) in queue.notes.range_mut(span) {
        if filled == out.len() {
            break;
        }
        if !note.enabled {
            continue;
        }
        let Some(fired) = ready(ident, note, look) else {
            continue;
        };
        out[filled] = Kevent {
            ident,
            filter,
            flags: note.flags | fired.flags,
            fflags: fired.fflags.unwrap_or(note.fflags),
            data: fired.data,
            udata: note.udata as *mut c_void,
            ext: [0; 4],
        };
        filled += 1;
        if (note.flags | fired.flags) & EV_ONESHOT != 0 {
            finished.push((ident, filter));
        } else if note.flags & EV_DISPATCH != 0 {
            note.enabled = false;
        }
    }
    for key in finished {
        queue.notes.remove(&key);
    }
    filled
}

fn earliest_timer(open: &BTreeMap<u32, Queue>, id: u32) -> Option<u64> {
    members(open, id)
        .iter()
        .filter_map(|member| open.get(member))
        .flat_map(|queue| queue.notes.values())
        .filter(|n| n.enabled)
        .filter_map(|n| match n.source {
            Source::Timer { next, .. } => Some(next),
            _ => None,
        })
        .min()
}

fn wake_sleepers(queue: &Queue) {
    for &sleeper in &queue.sleepers {
        Notification(sleeper).signal();
    }
}

fn changes(id: u32, changes: &[Kevent], out: &mut [Kevent]) -> Result<usize, Errno> {
    let mut reported = 0;
    let mut queues = queues()?.lock();
    let queue = queues.open.get_mut(&id).ok_or(Errno(EBADF))?;
    for change in changes {
        let result = apply(queue, change);
        let error = match result {
            Ok(()) if change.flags & EV_RECEIPT == 0 => continue,
            Ok(()) => 0,
            Err(Errno(e)) => e,
        };
        let Some(slot) = out.get_mut(reported) else {
            return Err(Errno(error));
        };
        *slot = Kevent {
            flags: EV_ERROR,
            data: i64::from(error),
            ..*change
        };
        reported += 1;
    }
    wake_sleepers(queue);
    Ok(reported)
}

pub(crate) fn deadline_of(timeout: Option<&Timespec>) -> Result<Option<u64>, Errno> {
    let Some(t) = timeout else {
        return Ok(None);
    };
    let seconds = u64::try_from(t.tv_sec).map_err(|_| Errno(EINVAL))?;
    let nanos = u64::try_from(t.tv_nsec)
        .ok()
        .filter(|&n| n < NANOS_PER_SECOND)
        .ok_or(Errno(EINVAL))?;
    Ok(Some(park::deadline_after_ns(
        seconds.saturating_mul(NANOS_PER_SECOND).saturating_add(nanos),
    )))
}

fn scan(id: u32, out: &mut [Kevent], watcher: Option<CPtr>) -> Result<(usize, Option<u64>), Errno> {
    let mut queues = queues()?.lock();
    let nested = nested_ready(&queues.open, id, watcher, NESTING);
    let queue = queues.open.get_mut(&id).ok_or(Errno(EBADF))?;
    let look = Look {
        now: hxrt::time::ticks(),
        watcher,
        nested: &nested,
    };
    let filled = collect(queue, out, &look);
    if filled > 0 {
        return Ok((filled, None));
    }
    await_changes(&mut queues.open, id, watcher);
    Ok((filled, earliest_timer(&queues.open, id)))
}

pub(crate) fn stop_sleeping(waker: CPtr) {
    if let Some(queues) = state::created(&QUEUES) {
        for queue in queues.lock().open.values_mut() {
            queue.sleepers.retain(|&sleeper| sleeper != waker);
        }
    }
}

pub(crate) fn wait(
    id: u32,
    out: &mut [Kevent],
    deadline: Option<u64>,
    signals_since: Option<u64>,
) -> Result<usize, Errno> {
    let before = signals_since.unwrap_or_else(interrupt::caught);
    loop {
        let (filled, _) = scan(id, out, None)?;
        if filled > 0 || out.is_empty() || deadline.is_some_and(|d| hxrt::time::ticks() >= d) {
            return Ok(filled);
        }
        let parker = park::current()?;
        crate::pthread::prepare_cancellable_wait();
        let _attention = Attention::on(parker.signal);
        let (filled, timer) = scan(id, out, Some(parker.waker))?;
        if filled > 0 {
            return Ok(filled);
        }
        let wake_at = match (deadline, timer) {
            (Some(d), Some(t)) => Some(d.min(t)),
            (d, t) => d.or(t),
        };
        let woke = match interrupt::since(before) {
            true => Ok(Wake::Interrupted),
            false => parker.sleep(wake_at),
        };
        stop_sleeping(parker.waker);
        woke?;
        if interrupt::since(before) {
            let (filled, _) = scan(id, out, None)?;
            return if filled > 0 { Ok(filled) } else { Err(Errno(EINTR)) };
        }
    }
}

unsafe fn slice<'a, T>(items: *const T, count: c_int) -> Result<&'a [T], Errno> {
    let count = usize::try_from(count).map_err(|_| Errno(EINVAL))?;
    match (items.is_null(), count) {
        (_, 0) => Ok(&[]),
        (true, _) => Err(Errno(EFAULT)),
        (false, n) if n > MAX_EVENTS => Err(Errno(EINVAL)),
        (false, n) => Ok(unsafe { core::slice::from_raw_parts(items, n) }),
    }
}

unsafe fn slice_mut<'a, T>(items: *mut T, count: c_int) -> Result<&'a mut [T], Errno> {
    let count = usize::try_from(count).map_err(|_| Errno(EINVAL))?;
    match (items.is_null(), count) {
        (_, 0) => Ok(&mut []),
        (true, _) => Err(Errno(EFAULT)),
        (false, n) if n > MAX_EVENTS => Err(Errno(EINVAL)),
        (false, n) => Ok(unsafe { core::slice::from_raw_parts_mut(items, n) }),
    }
}

unsafe fn kevent_inner(
    kq: c_int,
    change_list: *const Kevent,
    change_count: c_int,
    event_list: *mut Kevent,
    event_count: c_int,
    timeout: *const Timespec,
) -> Result<c_int, Errno> {
    let id = queue_of(kq)?;
    let requested = unsafe { slice(change_list, change_count)? };
    let out = unsafe { slice_mut(event_list, event_count)? };
    let deadline = deadline_of(unsafe { timeout.as_ref() })?;
    let copied: Vec<Kevent> = requested.to_vec();
    let reported = changes(id, &copied, out)?;
    if reported > 0 {
        return Ok(reported as c_int);
    }
    wait(id, out, deadline, None).map(|n| n as c_int)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn kevent(
    kq: c_int,
    change_list: *const Kevent,
    change_count: c_int,
    event_list: *mut Kevent,
    event_count: c_int,
    timeout: *const Timespec,
) -> c_int {
    crate::pthread::testcancel();
    errno::status(unsafe { kevent_inner(kq, change_list, change_count, event_list, event_count, timeout) })
}

pub(crate) fn is_quiet() -> bool {
    state::created(&QUEUES).is_none_or(Mutex::is_free)
}

pub(crate) fn forget_all() {
    if let Some(queues) = state::created(&QUEUES) {
        core::mem::forget(core::mem::take(&mut queues.lock().open));
    }
}
