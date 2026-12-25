use alloc::vec::Vec;
use core::ffi::{CStr, c_char, c_int, c_short};
use core::ptr::null_mut;

use crate::errno::{self, EINVAL, ESRCH, Errno};
use crate::fcntl::{AT_FDCWD, O_APPEND, O_CLOEXEC, O_CREAT, O_RDONLY, O_RDWR, O_WRONLY, open_at};
use crate::spin::Spin;
use crate::time::Timeval;

const ACTIVE: &CStr = c"/var/run/utx.active";
const LAST_LOGIN: &CStr = c"/var/log/utx.lastlogin";
const LOG: &CStr = c"/var/log/utx.log";
const DATABASES: [&CStr; 3] = [ACTIVE, LAST_LOGIN, LOG];
const EMPTY: c_short = 0;
const USER_PROCESS: c_short = 4;
const DEAD_PROCESS: c_short = 7;
const LOGIN_PROCESS: c_short = 6;
const INIT_PROCESS: c_short = 5;

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Utmpx {
    ut_type: c_short,
    ut_tv: Timeval,
    ut_id: [c_char; 8],
    ut_pid: c_int,
    ut_user: [c_char; 32],
    ut_line: [c_char; 16],
    ut_host: [c_char; 128],
}

const RECORD: usize = size_of::<Utmpx>();

struct Walk {
    path: Option<Vec<u8>>,
    records: Option<Vec<Utmpx>>,
    next: usize,
    shown: Option<alloc::boxed::Box<Utmpx>>,
}

static WALK: Spin<Walk> = Spin::new(Walk {
    path: None,
    records: None,
    next: 0,
    shown: None,
});

fn zeroed() -> Utmpx {
    unsafe { core::mem::zeroed() }
}

fn read_all(fd: c_int) -> Vec<Utmpx> {
    let mut found = Vec::new();
    loop {
        let mut record = zeroed();
        let got = unsafe { crate::unistd::read(fd, (&raw mut record).cast(), RECORD) };
        if got != RECORD as isize {
            return found;
        }
        found.push(record);
    }
}

fn load(path: *const c_char) -> Vec<Utmpx> {
    match open_at(AT_FDCWD, path, O_RDONLY | O_CLOEXEC, 0) {
        Ok(fd) => {
            let found = read_all(fd);
            crate::unistd::close(fd);
            found
        }
        Err(_) => Vec::new(),
    }
}

impl Walk {
    fn find(&mut self, wanted: impl Fn(&Utmpx) -> bool) -> *mut Utmpx {
        let path = self.path.as_ref().map_or(ACTIVE.as_ptr(), |path| path.as_ptr().cast());
        let records = self.records.get_or_insert_with(|| load(path));
        let rest = records.get(self.next..).unwrap_or_default();
        match rest.iter().position(wanted) {
            Some(at) => {
                let record = rest[at];
                self.next += at + 1;
                &raw mut **self.shown.insert(alloc::boxed::Box::new(record))
            }
            None => {
                self.next = records.len();
                null_mut()
            }
        }
    }

    fn rewind(&mut self) {
        self.records = None;
        self.next = 0;
    }
}

fn is_process(record: &Utmpx) -> bool {
    (USER_PROCESS..=DEAD_PROCESS).contains(&record.ut_type)
}

fn same_place(a: &Utmpx, b: &Utmpx) -> bool {
    match is_process(b) {
        true => is_process(a) && a.ut_id == b.ut_id,
        false => a.ut_type == b.ut_type,
    }
}

fn choose(database: c_int, path: *const c_char) -> Result<c_int, Errno> {
    let standard = usize::try_from(database).ok().and_then(|at| DATABASES.get(at));
    let standard = standard.ok_or(Errno(EINVAL))?;
    let chosen = match path.is_null() {
        true => *standard,
        false => unsafe { CStr::from_ptr(path) },
    };
    let fd = open_at(AT_FDCWD, chosen.as_ptr(), O_RDONLY | O_CLOEXEC, 0)?;
    crate::unistd::close(fd);
    WALK.with(|walk| {
        walk.rewind();
        walk.path = Some(chosen.to_bytes_with_nul().to_vec());
    });
    Ok(0)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn setutxdb(database: c_int, path: *const c_char) -> c_int {
    errno::status(choose(database, path))
}

#[unsafe(no_mangle)]
pub extern "C" fn setutxent() {
    WALK.with(|walk| {
        walk.rewind();
        walk.path = None;
    });
}

#[unsafe(no_mangle)]
pub extern "C" fn endutxent() {
    WALK.with(|walk| {
        walk.rewind();
        walk.path = None;
        walk.shown = None;
    });
}

#[unsafe(no_mangle)]
pub extern "C" fn getutxent() -> *mut Utmpx {
    WALK.with(|walk| walk.find(|record| record.ut_type != EMPTY))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn getutxid(wanted: *const Utmpx) -> *mut Utmpx {
    match unsafe { wanted.as_ref() } {
        Some(wanted) => WALK.with(|walk| walk.find(|record| same_place(record, wanted))),
        None => null_mut(),
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn getutxline(wanted: *const Utmpx) -> *mut Utmpx {
    let Some(wanted) = (unsafe { wanted.as_ref() }) else {
        return null_mut();
    };
    let on_line = |r: &Utmpx| matches!(r.ut_type, USER_PROCESS | LOGIN_PROCESS) && r.ut_line == wanted.ut_line;
    WALK.with(|walk| walk.find(on_line))
}

fn write_at(fd: c_int, record: &Utmpx, at: usize) -> Result<(), Errno> {
    let written = unsafe { crate::unistd::pwrite(fd, (&raw const *record).cast(), RECORD, at as i64) };
    match written == RECORD as isize {
        true => Ok(()),
        false => Err(Errno(errno::get())),
    }
}

fn remember_login(record: &Utmpx) -> Result<(), Errno> {
    let fd = open_at(AT_FDCWD, LAST_LOGIN.as_ptr(), O_RDWR | O_CREAT | O_CLOEXEC, 0o644)?;
    let known = read_all(fd);
    let place = known.iter().position(|other| other.ut_user == record.ut_user);
    let outcome = write_at(fd, record, place.unwrap_or(known.len()) * RECORD);
    crate::unistd::close(fd);
    outcome
}

fn append_to_log(record: &Utmpx) -> Result<(), Errno> {
    let flags = O_WRONLY | O_APPEND | O_CREAT | O_CLOEXEC;
    let fd = open_at(AT_FDCWD, LOG.as_ptr(), flags, 0o644)?;
    let written = unsafe { crate::unistd::write(fd, (&raw const *record).cast(), RECORD) };
    crate::unistd::close(fd);
    match written == RECORD as isize {
        true => Ok(()),
        false => Err(Errno(errno::get())),
    }
}

fn record_everywhere(record: &Utmpx) -> Result<(), Errno> {
    save(record)?;
    if record.ut_type == USER_PROCESS {
        remember_login(record)?;
    }
    append_to_log(record)
}

fn save(record: &Utmpx) -> Result<(), Errno> {
    if !(is_process(record) || record.ut_type == EMPTY) || record.ut_type == INIT_PROCESS {
        return Err(Errno(EINVAL));
    }
    let fd = open_at(AT_FDCWD, ACTIVE.as_ptr(), O_RDWR | O_CREAT | O_CLOEXEC, 0o644)?;
    let known = read_all(fd);
    let place = known
        .iter()
        .position(|other| same_place(other, record))
        .or_else(|| known.iter().position(|other| other.ut_type == DEAD_PROCESS));
    let at = match (place, record.ut_type) {
        (None, DEAD_PROCESS) => {
            crate::unistd::close(fd);
            return Err(Errno(ESRCH));
        }
        (place, _) => place.unwrap_or(known.len()) * RECORD,
    };
    let outcome = write_at(fd, record, at);
    crate::unistd::close(fd);
    outcome
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pututxline(record: *const Utmpx) -> *mut Utmpx {
    let Some(record) = (unsafe { record.as_ref() }) else {
        errno::set(Errno(EINVAL));
        return null_mut();
    };
    match record_everywhere(record) {
        Ok(()) => WALK.with(|walk| &raw mut **walk.shown.insert(alloc::boxed::Box::new(*record))),
        Err(e) => {
            errno::set(e);
            null_mut()
        }
    }
}
