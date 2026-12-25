use core::ffi::{c_int, c_long};
use core::sync::atomic::{AtomicUsize, Ordering};

use hxproto::proc::USER_PROCESSES;
use hxrt::hxabi::start::{Limit, Limits};

use crate::errno::{self, EINVAL, EPERM, Errno};
use crate::spin::Spin;
use crate::state;
use crate::time::Timeval;

pub type RlimT = u64;

pub const RLIM_INFINITY: RlimT = i64::MAX as RlimT;
pub const RLIMIT_CPU: c_int = 0;
pub const RLIMIT_FSIZE: c_int = 1;
pub const RLIMIT_DATA: c_int = 2;
pub const RLIMIT_STACK: c_int = 3;
pub const RLIMIT_CORE: c_int = 4;
pub const RLIMIT_RSS: c_int = 5;
pub const RLIMIT_MEMLOCK: c_int = 6;
pub const RLIMIT_NPROC: c_int = 7;
pub const RLIMIT_NOFILE: c_int = 8;
pub const RLIMIT_SBSIZE: c_int = 9;
pub const RLIMIT_AS: c_int = 10;
pub const RLIM_NLIMITS: usize = 11;

pub const RUSAGE_SELF: c_int = 0;
pub const RUSAGE_THREAD: c_int = 1;
pub const RUSAGE_CHILDREN: c_int = -1;

const MICROS: u64 = 1_000_000;

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Rlimit {
    pub rlim_cur: RlimT,
    pub rlim_max: RlimT,
}

#[repr(C)]
#[derive(Default)]
pub struct Rusage {
    pub ru_utime: Timeval,
    pub ru_stime: Timeval,
    pub ru_maxrss: c_long,
    pub ru_ixrss: c_long,
    pub ru_idrss: c_long,
    pub ru_isrss: c_long,
    pub ru_minflt: c_long,
    pub ru_majflt: c_long,
    pub ru_nswap: c_long,
    pub ru_inblock: c_long,
    pub ru_oublock: c_long,
    pub ru_msgsnd: c_long,
    pub ru_msgrcv: c_long,
    pub ru_nsignals: c_long,
    pub ru_nvcsw: c_long,
    pub ru_nivcsw: c_long,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Descriptors,
    Cores,
    Processes,
    Unbounded,
}

fn kind(resource: c_int) -> Result<Kind, Errno> {
    match resource {
        RLIMIT_NOFILE => Ok(Kind::Descriptors),
        RLIMIT_CORE => Ok(Kind::Cores),
        RLIMIT_NPROC => Ok(Kind::Processes),
        0..=10 => Ok(Kind::Unbounded),
        _ => Err(Errno(EINVAL)),
    }
}

static DESCRIPTOR_CEILING: AtomicUsize = AtomicUsize::new(state::OPEN_MAX);
static CORES: Spin<Rlimit> = Spin::new(Rlimit {
    rlim_cur: RLIM_INFINITY,
    rlim_max: RLIM_INFINITY,
});

pub fn inherit() {
    let Some(start) = hxrt::start_info() else { return };
    let limits = start.inheritance().limits;
    DESCRIPTOR_CEILING.store(descriptors_within(limits.descriptors.ceiling), Ordering::Release);
    CORES.with(|cores| {
        *cores = Rlimit {
            rlim_cur: limits.cores.current.min(RLIM_INFINITY),
            rlim_max: limits.cores.ceiling.min(RLIM_INFINITY),
        }
    });
}

fn descriptors_within(limit: u64) -> usize {
    limit.min(state::OPEN_MAX as u64) as usize
}

pub fn inherited_open_limit() -> usize {
    hxrt::start_info().map_or(state::OPEN_MAX, |start| {
        descriptors_within(start.inheritance().limits.descriptors.current)
    })
}

pub fn inheritable() -> Limits {
    let limit = |kind| {
        current(kind).map_or(Limit::NONE, |limit| Limit {
            current: limit.rlim_cur,
            ceiling: limit.rlim_max,
        })
    };
    Limits {
        descriptors: limit(Kind::Descriptors),
        cores: limit(Kind::Cores),
    }
}

fn current(kind: Kind) -> Result<Rlimit, Errno> {
    Ok(match kind {
        Kind::Descriptors => Rlimit {
            rlim_cur: state::lock()?.open_limit as RlimT,
            rlim_max: DESCRIPTOR_CEILING.load(Ordering::Acquire) as RlimT,
        },
        Kind::Cores => CORES.with(|cores| *cores),
        Kind::Processes if crate::cred::geteuid() != 0 => Rlimit {
            rlim_cur: USER_PROCESSES as RlimT,
            rlim_max: USER_PROCESSES as RlimT,
        },
        Kind::Processes | Kind::Unbounded => Rlimit {
            rlim_cur: RLIM_INFINITY,
            rlim_max: RLIM_INFINITY,
        },
    })
}

fn change(kind: Kind, new: Rlimit) -> Result<(), Errno> {
    let old = current(kind)?;
    if new.rlim_cur > new.rlim_max {
        return Err(Errno(EINVAL));
    }
    if new.rlim_max > old.rlim_max {
        return Err(Errno(EPERM));
    }
    match kind {
        Kind::Descriptors => {
            state::lock()?.open_limit = descriptors_within(new.rlim_cur);
            DESCRIPTOR_CEILING.store(descriptors_within(new.rlim_max), Ordering::Release);
        }
        Kind::Cores => CORES.with(|cores| *cores = new),
        Kind::Processes | Kind::Unbounded if new.rlim_cur == old.rlim_cur => {}
        Kind::Processes | Kind::Unbounded => return Err(Errno(EINVAL)),
    }
    Ok(())
}

pub(crate) fn process_limit() -> c_long {
    match current(Kind::Processes) {
        Ok(limit) if limit.rlim_cur != RLIM_INFINITY => limit.rlim_cur as c_long,
        _ => -1,
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn getrlimit(resource: c_int, out: *mut Rlimit) -> c_int {
    let read = kind(resource).and_then(current).and_then(|limit| match out.is_null() {
        true => Err(Errno(EINVAL)),
        false => {
            unsafe { out.write(limit) };
            Ok(0)
        }
    });
    errno::status(read)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn setrlimit(resource: c_int, new: *const Rlimit) -> c_int {
    let changed = kind(resource).and_then(|kind| {
        let new = unsafe { new.as_ref() }.ok_or(Errno(EINVAL))?;
        change(kind, *new).map(|()| 0)
    });
    errno::status(changed)
}

fn timeval_of(us: u64) -> Timeval {
    Timeval {
        tv_sec: (us / MICROS) as i64,
        tv_usec: (us % MICROS) as i64,
    }
}

impl Rusage {
    pub fn spent(us: u64) -> Self {
        Self {
            ru_utime: timeval_of(us),
            ..Self::default()
        }
    }
}

fn children_us() -> Result<u64, Errno> {
    let service = state::lock()?.processes()?.service;
    state::proc_client(service).children_usage().map_err(Errno::from)
}

fn used_us(who: c_int) -> Result<u64, Errno> {
    match who {
        RUSAGE_SELF => Ok(hxrt::cputime::process_us()),
        RUSAGE_THREAD => hxrt::cputime::thread_us().ok_or(Errno(EINVAL)),
        RUSAGE_CHILDREN => children_us(),
        _ => Err(Errno(EINVAL)),
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn getrusage(who: c_int, out: *mut Rusage) -> c_int {
    let read = used_us(who).and_then(|us| match out.is_null() {
        true => Err(Errno(EINVAL)),
        false => {
            unsafe { out.write(Rusage::spent(us)) };
            Ok(0)
        }
    });
    errno::status(read)
}

pub type ClockT = c_long;

pub const CLOCKS_PER_SEC: ClockT = 1_000_000;
pub const CLK_TCK: u64 = 100;

#[repr(C)]
pub struct Tms {
    pub tms_utime: ClockT,
    pub tms_stime: ClockT,
    pub tms_cutime: ClockT,
    pub tms_cstime: ClockT,
}

#[unsafe(no_mangle)]
pub extern "C" fn clock() -> ClockT {
    ClockT::try_from(hxrt::cputime::process_us()).unwrap_or(-1)
}

fn ticks_of(us: u64) -> ClockT {
    ClockT::try_from(us / (MICROS / CLK_TCK)).unwrap_or(ClockT::MAX)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn times(out: *mut Tms) -> ClockT {
    if !out.is_null() {
        unsafe {
            out.write(Tms {
                tms_utime: ticks_of(hxrt::cputime::process_us()),
                tms_stime: 0,
                tms_cutime: ticks_of(children_us().unwrap_or(0)),
                tms_cstime: 0,
            })
        };
    }
    ticks_of(hxrt::time::monotonic_ns() / 1000)
}
