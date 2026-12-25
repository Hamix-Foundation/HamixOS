use alloc::sync::Arc;
use alloc::vec::Vec;
use core::ffi::{c_int, c_void};
use core::sync::atomic::{AtomicI64, AtomicU32, Ordering};

use hxrt::space::PAGE_SIZE;

use super::segment::{self, Common, Kind, Segment, Shape};
use super::{IPC_RMID, IPC_SET, IPC_STAT, IpcPerm, KeyT, exclusive, is_alive, own_pid, reference, seconds};
use crate::errno::{self, EINVAL, EMFILE, Errno};
use crate::mman::{MAP_FAILED, MAP_SHARED, PROT_EXEC, PROT_READ, PROT_WRITE, mmap, munmap};
use crate::spin::Spin;

const SHM_RDONLY: c_int = 0o10000;
const SHM_RND: c_int = 0o20000;
const SHM_EXEC: c_int = 0o100000;
const HEADER_BYTES: usize = PAGE_SIZE;
const USERS_AT: usize = 512;
const USERS: usize = (HEADER_BYTES - USERS_AT) / size_of::<AtomicU32>();
const NOBODY: u32 = 0;

const _: () = assert!(size_of::<Header>() <= USERS_AT);

#[repr(C)]
struct Header {
    common: Common,
    creator: AtomicU32,
    last: AtomicU32,
    attached: AtomicI64,
    detached: AtomicI64,
}

#[repr(C)]
pub struct ShmidDs {
    perm: IpcPerm,
    segsz: usize,
    lpid: c_int,
    cpid: c_int,
    nattch: c_int,
    atime: i64,
    dtime: i64,
    ctime: i64,
}

struct Attachment {
    address: usize,
    bytes: usize,
    segment: Arc<Segment>,
}

static ATTACHED: Spin<Vec<Attachment>> = Spin::new(Vec::new());

pub fn is_quiet() -> bool {
    ATTACHED.is_free()
}

fn header(segment: &Segment) -> &Header {
    unsafe { &*segment.at(0) }
}

fn users(segment: &Segment) -> &[AtomicU32] {
    unsafe { core::slice::from_raw_parts(segment.at(USERS_AT), USERS) }
}

fn join(segment: &Segment) -> Result<(), Errno> {
    if !segment.writable {
        return Ok(());
    }
    let pid = own_pid();
    let taken = users(segment).iter().any(|user| {
        let seen = user.load(Ordering::Relaxed);
        (seen == NOBODY || !is_alive(seen))
            && user
                .compare_exchange(seen, pid, Ordering::AcqRel, Ordering::Relaxed)
                .is_ok()
    });
    if !taken {
        return Err(Errno(EMFILE));
    }
    header(segment).last.store(pid, Ordering::Relaxed);
    header(segment).attached.store(seconds(), Ordering::Relaxed);
    Ok(())
}

fn leave(segment: &Segment) {
    if !segment.writable {
        return;
    }
    let pid = own_pid();
    let freed = |user: &AtomicU32| {
        user.compare_exchange(pid, NOBODY, Ordering::AcqRel, Ordering::Relaxed)
            .is_ok()
    };
    if users(segment).iter().any(freed) {
        header(segment).last.store(pid, Ordering::Relaxed);
        header(segment).detached.store(seconds(), Ordering::Relaxed);
    }
}

fn each_attached(act: impl Fn(&Segment)) {
    let segments: Vec<Arc<Segment>> = ATTACHED.with(|list| list.iter().map(|a| a.segment.clone()).collect());
    segments.iter().for_each(|segment| act(segment));
}

pub(crate) fn follow_into_child() {
    each_attached(|segment| {
        let _ = join(segment);
    });
}

pub(crate) fn leave_all() {
    each_attached(leave);
}

pub(crate) fn rejoin_all() {
    follow_into_child();
}

fn obtain(key: KeyT, size: usize, flags: c_int) -> Result<c_int, Errno> {
    let total = size
        .checked_next_multiple_of(PAGE_SIZE)
        .and_then(|bytes| bytes.checked_add(HEADER_BYTES))
        .ok_or(Errno(EINVAL))?;
    let shape = Shape {
        units: size,
        mapped: HEADER_BYTES,
        total,
    };
    if size == 0 && (key == super::IPC_PRIVATE || flags & super::IPC_CREAT != 0) {
        return Err(Errno(EINVAL));
    }
    let id = segment::obtain(Kind::Memory, key, flags, &shape, |s| size <= s.common().shape)?;
    if let Ok(segment) = segment::find(Kind::Memory, id, Some(HEADER_BYTES))
        && segment.writable
    {
        let _ = header(&segment)
            .creator
            .compare_exchange(NOBODY, own_pid(), Ordering::Relaxed, Ordering::Relaxed);
    }
    Ok(id)
}

#[unsafe(no_mangle)]
pub extern "C" fn shmget(key: KeyT, size: usize, flags: c_int) -> c_int {
    errno::status(obtain(key, size, flags))
}

fn attach(id: c_int, wanted: usize, flags: c_int) -> Result<*mut c_void, Errno> {
    let wanted = match flags & SHM_RND {
        0 => wanted,
        _ => wanted / PAGE_SIZE * PAGE_SIZE,
    };
    if !wanted.is_multiple_of(PAGE_SIZE) {
        return Err(Errno(EINVAL));
    }
    let segment = segment::find(Kind::Memory, id, Some(HEADER_BYTES))?;
    let writable = flags & SHM_RDONLY == 0;
    let fd = segment::data(Kind::Memory, id, writable)?;
    let bytes = segment.common().shape.next_multiple_of(PAGE_SIZE);
    let write = if writable { PROT_WRITE } else { 0 };
    let execute = if flags & SHM_EXEC != 0 { PROT_EXEC } else { 0 };
    let mapped = mmap(
        wanted as *mut c_void,
        bytes,
        PROT_READ | write | execute,
        MAP_SHARED,
        fd.0,
        HEADER_BYTES as i64,
    );
    if mapped == MAP_FAILED {
        return Err(Errno(errno::get()));
    }
    let settled = match wanted == 0 || mapped as usize == wanted {
        true => join(&segment),
        false => Err(Errno(EINVAL)),
    };
    if let Err(e) = settled {
        munmap(mapped, bytes);
        return Err(e);
    }
    ATTACHED.with(|list| {
        list.push(Attachment {
            address: mapped as usize,
            bytes,
            segment,
        })
    });
    Ok(mapped)
}

#[unsafe(no_mangle)]
pub extern "C" fn shmat(id: c_int, address: *const c_void, flags: c_int) -> *mut c_void {
    attach(id, address as usize, flags).unwrap_or_else(|e| {
        errno::set(e);
        MAP_FAILED
    })
}

fn detach(address: usize) -> Result<c_int, Errno> {
    let attachment = ATTACHED
        .with(|list| {
            let at = list.iter().position(|a| a.address == address)?;
            Some(list.swap_remove(at))
        })
        .ok_or(Errno(EINVAL))?;
    munmap(address as *mut c_void, attachment.bytes);
    leave(&attachment.segment);
    Ok(0)
}

#[unsafe(no_mangle)]
pub extern "C" fn shmdt(address: *const c_void) -> c_int {
    errno::status(detach(address as usize))
}

fn control(id: c_int, command: c_int, buffer: *mut ShmidDs) -> Result<c_int, Errno> {
    let segment = segment::find(Kind::Memory, id, Some(HEADER_BYTES))?;
    match command {
        IPC_RMID => segment.remove()?,
        IPC_SET => segment.set_permissions(&reference(buffer)?.perm)?,
        IPC_STAT => {
            let head = header(&segment);
            let here = users(&segment)
                .iter()
                .map(|user| user.load(Ordering::Relaxed))
                .filter(|&pid| pid != NOBODY && is_alive(pid));
            *exclusive(buffer)? = ShmidDs {
                perm: segment.permissions(),
                segsz: head.common.shape,
                lpid: head.last.load(Ordering::Relaxed) as c_int,
                cpid: head.creator.load(Ordering::Relaxed) as c_int,
                nattch: here.count() as c_int,
                atime: head.attached.load(Ordering::Relaxed),
                dtime: head.detached.load(Ordering::Relaxed),
                ctime: head.common.changed,
            };
        }
        _ => return Err(Errno(EINVAL)),
    }
    Ok(0)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn shmctl(id: c_int, command: c_int, buffer: *mut ShmidDs) -> c_int {
    errno::status(control(id, command, buffer))
}
