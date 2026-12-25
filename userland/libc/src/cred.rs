use core::ffi::c_int;
use core::sync::atomic::{AtomicBool, Ordering};

use hxproto::proc::{Credentials, KEEP_ID, MAX_GROUPS};

use crate::errno::{self, EINVAL, Errno};
use crate::job::processes;
use crate::spin::Spin;

pub type Uid = u32;
pub type Gid = u32;

const NGROUPS_MAX: usize = MAX_GROUPS;
const UNCHANGED: Uid = Uid::MAX;

static CACHE: Spin<Option<Credentials>> = Spin::new(None);
static TAINTED: AtomicBool = AtomicBool::new(false);

pub(crate) fn current() -> Result<Credentials, Errno> {
    if let Some(c) = CACHE.with(|c| *c) {
        return Ok(c);
    }
    let fresh = processes()?.credentials()?;
    if fresh.uid != fresh.euid || fresh.gid != fresh.egid {
        TAINTED.store(true, Ordering::Relaxed);
    }
    CACHE.with(|c| *c = Some(fresh));
    Ok(fresh)
}

fn forget() {
    CACHE.with(|c| *c = None);
}

fn or_root(get: impl FnOnce(&Credentials) -> u32) -> u32 {
    current().map_or(0, |c| get(&c))
}

#[unsafe(no_mangle)]
pub extern "C" fn getuid() -> Uid {
    or_root(|c| c.uid)
}

#[unsafe(no_mangle)]
pub extern "C" fn geteuid() -> Uid {
    or_root(|c| c.euid)
}

#[unsafe(no_mangle)]
pub extern "C" fn getgid() -> Gid {
    or_root(|c| c.gid)
}

#[unsafe(no_mangle)]
pub extern "C" fn getegid() -> Gid {
    or_root(|c| c.egid)
}

#[unsafe(no_mangle)]
pub extern "C" fn issetugid() -> c_int {
    let _ = current();
    c_int::from(TAINTED.load(Ordering::Relaxed))
}

fn wire(id: u32) -> u32 {
    if id == UNCHANGED { KEEP_ID } else { id }
}

fn change(users: bool, ids: [u32; 3]) -> Result<(), Errno> {
    let client = processes()?;
    let [real, effective, saved] = ids.map(wire);
    let changed = match users {
        true => client.set_user_ids(real, effective, saved),
        false => client.set_group_ids(real, effective, saved),
    };
    after_change(changed)
}

fn after_change(changed: Result<(), hxproto::proc::Error>) -> Result<(), Errno> {
    forget();
    changed?;
    TAINTED.store(true, Ordering::Relaxed);
    Ok(())
}

fn status(r: Result<(), Errno>) -> c_int {
    errno::status(r.map(|()| 0))
}

fn set_both(users: bool, id: u32) -> Result<(), Errno> {
    let c = current()?;
    match c.privileged() {
        true => change(users, [id, id, id]),
        false => change(users, [KEEP_ID, id, KEEP_ID]),
    }
}

fn set_real_effective(users: bool, real: u32, effective: u32) -> Result<(), Errno> {
    let c = current()?;
    let old_real = if users { c.uid } else { c.gid };
    let saved = match (real, effective) {
        (r, _) if r != UNCHANGED => effective_after(users, &c, effective),
        (_, e) if e != UNCHANGED && e != old_real => e,
        _ => KEEP_ID,
    };
    change(users, [wire(real), wire(effective), saved])
}

fn effective_after(users: bool, c: &Credentials, effective: u32) -> u32 {
    match (effective, users) {
        (UNCHANGED, true) => c.euid,
        (UNCHANGED, false) => c.egid,
        (e, _) => e,
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn setuid(uid: Uid) -> c_int {
    status(set_both(true, uid))
}

#[unsafe(no_mangle)]
pub extern "C" fn setgid(gid: Gid) -> c_int {
    status(set_both(false, gid))
}

#[unsafe(no_mangle)]
pub extern "C" fn seteuid(uid: Uid) -> c_int {
    status(change(true, [KEEP_ID, uid, KEEP_ID]))
}

#[unsafe(no_mangle)]
pub extern "C" fn setegid(gid: Gid) -> c_int {
    status(change(false, [KEEP_ID, gid, KEEP_ID]))
}

#[unsafe(no_mangle)]
pub extern "C" fn setreuid(real: Uid, effective: Uid) -> c_int {
    status(set_real_effective(true, real, effective))
}

#[unsafe(no_mangle)]
pub extern "C" fn setregid(real: Gid, effective: Gid) -> c_int {
    status(set_real_effective(false, real, effective))
}

#[unsafe(no_mangle)]
pub extern "C" fn setresuid(real: Uid, effective: Uid, saved: Uid) -> c_int {
    status(change(true, [real, effective, saved].map(wire)))
}

#[unsafe(no_mangle)]
pub extern "C" fn setresgid(real: Gid, effective: Gid, saved: Gid) -> c_int {
    status(change(false, [real, effective, saved].map(wire)))
}

fn store(out: *mut u32, value: u32) {
    if !out.is_null() {
        unsafe { out.write(value) };
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn getresuid(real: *mut Uid, effective: *mut Uid, saved: *mut Uid) -> c_int {
    status(current().map(|c| {
        store(real, c.uid);
        store(effective, c.euid);
        store(saved, c.suid);
    }))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn getresgid(real: *mut Gid, effective: *mut Gid, saved: *mut Gid) -> c_int {
    status(current().map(|c| {
        store(real, c.gid);
        store(effective, c.egid);
        store(saved, c.sgid);
    }))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn getgroups(size: c_int, out: *mut Gid) -> c_int {
    let listed = current().and_then(|c| {
        let groups = c.groups();
        let count = c_int::try_from(groups.len()).map_err(|_| Errno(EINVAL))?;
        match size {
            0 => Ok(count),
            n if n < count => Err(Errno(EINVAL)),
            _ => {
                unsafe { core::ptr::copy_nonoverlapping(groups.as_ptr(), out, groups.len()) };
                Ok(count)
            }
        }
    });
    errno::status(listed)
}

pub(crate) fn replace_groups(groups: &[Gid]) -> Result<(), Errno> {
    if groups.len() > NGROUPS_MAX {
        return Err(Errno(EINVAL));
    }
    let mut wire = [0; MAX_GROUPS];
    wire[..groups.len()].copy_from_slice(groups);
    after_change(processes()?.set_groups(groups.len() as u8, wire))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn setgroups(count: c_int, groups: *const Gid) -> c_int {
    let set = usize::try_from(count).map_err(|_| Errno(EINVAL)).and_then(|n| match n {
        0 => replace_groups(&[]),
        _ if groups.is_null() => Err(Errno(errno::EFAULT)),
        n => replace_groups(unsafe { core::slice::from_raw_parts(groups, n) }),
    });
    status(set)
}

pub(crate) fn is_quiet() -> bool {
    CACHE.is_free()
}
