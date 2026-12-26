use core::ffi::{CStr, c_char, c_int, c_uint, c_void};

use alloc::vec::Vec;

use hxproto::Cap;
use hxproto::vfs::KIND_FILE;
use hxrt::pages::{self, Protection, Shared};
use hxrt::space::PAGE_SIZE;
use hxrt::sys::abi::CPtr;

use crate::errno::{self, EACCES, EEXIST, EFAULT, EINVAL, ENODEV, ENOMEM, ENOTSUP, EPERM, Errno};
use crate::fcntl::{AT_FDCWD, O_ACCMODE, O_CLOEXEC, O_CREAT, O_EXCL, O_RDWR, O_TRUNC, O_WRONLY};
use crate::state;

pub const PROT_NONE: c_int = 0;
pub const PROT_READ: c_int = 1;
pub const PROT_WRITE: c_int = 2;
pub const PROT_EXEC: c_int = 4;
pub const MAP_SHARED: c_int = 0x0001;
pub const MAP_PRIVATE: c_int = 0x0002;
pub const MAP_FIXED: c_int = 0x0010;
pub const MAP_STACK: c_int = 0x0400;
pub const MAP_NOSYNC: c_int = 0x0800;
pub const MAP_ANON: c_int = 0x1000;
pub const MAP_EXCL: c_int = 0x4000;
pub const MAP_NOCORE: c_int = 0x0002_0000;
pub const MS_SYNC: c_int = 0;
pub const MS_ASYNC: c_int = 1;
pub const MS_INVALIDATE: c_int = 2;
pub const MCL_CURRENT: c_int = 1;
pub const MCL_FUTURE: c_int = 2;
pub const MADV_NORMAL: c_int = 0;
pub const MADV_FREE: c_int = 5;

const KNOWN_FLAGS: c_int =
    MAP_SHARED | MAP_PRIVATE | MAP_FIXED | MAP_STACK | MAP_NOSYNC | MAP_ANON | MAP_EXCL | MAP_NOCORE;
const SHARING: c_int = MAP_SHARED | MAP_PRIVATE;
pub const MAP_FAILED: *mut c_void = usize::MAX as *mut c_void;

fn protection(prot: c_int) -> Result<Protection, Errno> {
    let bits = u8::try_from(prot).map_err(|_| Errno(EINVAL))?;
    Protection::new(bits).map_err(|e| from_pages(e, EINVAL))
}

fn from_pages(e: pages::Error, not_mapped: c_int) -> Errno {
    Errno(match e {
        pages::Error::Invalid => EINVAL,
        pages::Error::WritableCode => ENOTSUP,
        pages::Error::NoMemory => ENOMEM,
        pages::Error::NotMapped => not_mapped,
        pages::Error::Denied => EACCES,
    })
}

fn aligned(addr: *const c_void, length: usize) -> Result<usize, Errno> {
    let va = addr as usize;
    match va.is_multiple_of(PAGE_SIZE) && length > 0 {
        true => Ok(va),
        false => Err(Errno(EINVAL)),
    }
}

struct Source {
    fd: c_int,
    file: CPtr,
    offset: i64,
    writable: bool,
    executable: bool,
}

fn source(prot: c_int, flags: c_int, fd: c_int, offset: i64) -> Result<Option<Source>, Errno> {
    if flags & MAP_ANON != 0 {
        return match fd == -1 && offset == 0 {
            true => Ok(None),
            false => Err(Errno(EINVAL)),
        };
    }
    if offset < 0 || !(offset as u64).is_multiple_of(PAGE_SIZE as u64) {
        return Err(Errno(EINVAL));
    }
    let opened = state::lock()?.fd(fd)?;
    if opened.status & O_ACCMODE == O_WRONLY {
        return Err(Errno(EACCES));
    }
    if crate::stat::of_fd(fd)?.kind != KIND_FILE {
        return Err(Errno(ENODEV));
    }
    let executable = !state::file(opened.file).mount_options()?.no_execute;
    if !executable && prot & PROT_EXEC != 0 {
        return Err(Errno(EACCES));
    }
    Ok(Some(Source {
        fd,
        file: opened.file,
        offset,
        writable: opened.status & O_ACCMODE == O_RDWR,
        executable,
    }))
}

fn release_anchors() {
    pages::released_anchors().into_iter().for_each(state::release);
}

fn destroy_all(frames: &[CPtr]) {
    frames.iter().for_each(|&f| {
        let _ = hxrt::space::destroy(f);
    });
}

fn lent_frames(from: &Source, count: usize) -> Result<Vec<CPtr>, Errno> {
    let file = state::file(from.file);
    let first = from.offset as u64 / PAGE_SIZE as u64;
    let mut frames = Vec::new();
    frames.try_reserve_exact(count).map_err(|_| Errno(ENOMEM))?;
    for index in first..first + count as u64 {
        let failure = match file.map_page(index, from.writable) {
            Ok(Cap::Slot(frame)) => {
                frames.push(frame);
                continue;
            }
            Ok(Cap::Badge(_)) => Errno(ENODEV),
            Err(e) => Errno::from(e),
        };
        destroy_all(&frames);
        return Err(failure);
    }
    Ok(frames)
}

fn share(addr: *mut c_void, length: usize, prot: Protection, flags: c_int, from: &Source) -> Result<usize, Errno> {
    let allowed = |granted: bool, right: c_int| if granted { right } else { PROT_NONE };
    let max_bits = PROT_READ | allowed(from.writable, PROT_WRITE) | allowed(from.executable, PROT_EXEC);
    let max = Protection::from_mask(max_bits as u8);
    if !prot.fits(max) {
        return Err(Errno(EACCES));
    }
    let fixed = match flags & MAP_FIXED {
        0 => None,
        _ => Some(aligned(addr, length)?),
    };
    let frames = lent_frames(from, length.div_ceil(PAGE_SIZE))?;
    let duplicated = state::file(from.file)
        .duplicate()
        .map_err(Errno::from)
        .and_then(|cap| hxproto::vfs::handle(cap).map_err(Errno::from));
    let anchor = match duplicated {
        Ok(client) => client.endpoint().0,
        Err(e) => {
            destroy_all(&frames);
            return Err(e);
        }
    };
    let shared = Shared {
        frames,
        max,
        anchor,
        first: from.offset as u64 / PAGE_SIZE as u64,
    };
    let placed = match fixed {
        Some(va) => pages::map_shared_fixed(va, &shared, prot).map(|()| va),
        None => pages::map_shared(&shared, prot),
    };
    placed.map_err(|e| from_pages(e, EINVAL))
}

fn share_anonymous(addr: *mut c_void, length: usize, prot: Protection, flags: c_int) -> Result<usize, Errno> {
    let size = i64::try_from(length).map_err(|_| Errno(ENOMEM))?;
    let fd = anonymous(true)?;
    let shared = match crate::unistd::ftruncate(fd, size) {
        0 => state::lock().and_then(|s| s.fd(fd)).and_then(|opened| {
            let memory = Source {
                fd,
                file: opened.file,
                offset: 0,
                writable: true,
                executable: true,
            };
            share(addr, length, prot, flags, &memory)
        }),
        _ => Err(Errno(errno::get())),
    };
    crate::unistd::close(fd);
    shared
}

fn load(va: usize, length: usize, from: &Source) -> Result<(), Errno> {
    let mut done = 0;
    while done < length {
        let at = from.offset.checked_add(done as i64).ok_or(Errno(EINVAL))?;
        let got = unsafe { crate::unistd::pread(from.fd, (va + done) as *mut c_void, length - done, at) };
        match got {
            0 => return Ok(()),
            n if n < 0 => return Err(Errno(errno::get())),
            n => done += n as usize,
        }
    }
    Ok(())
}

fn place(addr: *mut c_void, length: usize, prot: Protection, flags: c_int) -> Result<usize, Errno> {
    if flags & MAP_FIXED == 0 {
        return pages::map(length, prot).map_err(|e| from_pages(e, EINVAL));
    }
    if flags & MAP_EXCL != 0 {
        return Err(Errno(EINVAL));
    }
    let va = aligned(addr, length)?;
    pages::map_fixed(va, length, prot).map_err(|e| from_pages(e, EINVAL))?;
    Ok(va)
}

fn map(addr: *mut c_void, length: usize, prot: c_int, flags: c_int, fd: c_int, offset: i64) -> Result<usize, Errno> {
    let final_prot = protection(prot)?;
    let sharing = flags & SHARING;
    if length == 0 || flags & !KNOWN_FLAGS != 0 || sharing == 0 || sharing == SHARING {
        return Err(Errno(EINVAL));
    }
    let Some(from) = source(prot, flags, fd, offset)? else {
        if sharing == MAP_SHARED {
            return share_anonymous(addr, length, final_prot, flags);
        }
        return place(addr, length, final_prot, flags);
    };
    if flags & MAP_SHARED != 0 {
        return match share(addr, length, final_prot, flags, &from) {
            Err(Errno(EPERM)) if from.writable && prot & PROT_WRITE == 0 => {
                let sealed = Source {
                    writable: false,
                    ..from
                };
                share(addr, length, final_prot, flags, &sealed)
            }
            shared => shared,
        };
    }
    let writable = Protection::new(PROT_READ as u8 | PROT_WRITE as u8).map_err(|e| from_pages(e, EINVAL))?;
    let va = place(addr, length, writable, flags)?;
    let ready = load(va, length, &from).and_then(|()| {
        if prot & PROT_EXEC != 0 {
            hxrt::cache::sync_instructions(va, length);
        }
        pages::protect(va, length, final_prot).map_err(|e| from_pages(e, ENOMEM))
    });
    if let Err(e) = ready {
        let _ = pages::unmap(va, length);
        return Err(e);
    }
    Ok(va)
}

#[unsafe(no_mangle)]
pub extern "C" fn mmap(
    addr: *mut c_void,
    length: usize,
    prot: c_int,
    flags: c_int,
    fd: c_int,
    offset: i64,
) -> *mut c_void {
    let mapped = map(addr, length, prot, flags, fd, offset);
    release_anchors();
    match mapped {
        Ok(va) => va as *mut c_void,
        Err(e) => {
            errno::set(e);
            MAP_FAILED
        }
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn munmap(addr: *mut c_void, length: usize) -> c_int {
    let done = aligned(addr, length).and_then(|va| pages::unmap(va, length).map_err(|e| from_pages(e, EINVAL)));
    release_anchors();
    errno::status(done.map(|()| 0))
}

#[unsafe(no_mangle)]
pub extern "C" fn mprotect(addr: *mut c_void, length: usize, prot: c_int) -> c_int {
    let done = aligned(addr, length).and_then(|va| {
        let prot = protection(prot)?;
        pages::protect(va, length, prot).map_err(|e| from_pages(e, ENOMEM))
    });
    errno::status(done.map(|()| 0))
}

fn mapped(addr: *const c_void, length: usize) -> Result<(), Errno> {
    let va = aligned(addr, length)?;
    match pages::mapped(va, length).map_err(|e| from_pages(e, ENOMEM))? {
        true => Ok(()),
        false => Err(Errno(ENOMEM)),
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn msync(addr: *mut c_void, length: usize, flags: c_int) -> c_int {
    let known = MS_ASYNC | MS_INVALIDATE;
    let checked = match flags & !known == 0 {
        true => mapped(addr, length),
        false => Err(Errno(EINVAL)),
    };
    errno::status(checked.map(|()| 0))
}

fn set_resident(addr: *const c_void, length: usize, pinned: bool) -> c_int {
    let range = (addr as usize).checked_add(length).ok_or(Errno(ENOMEM));
    errno::status(range.map(|end| {
        hxpager::set_pinned(addr as usize..end, pinned);
        0
    }))
}

#[unsafe(no_mangle)]
pub extern "C" fn mlock(addr: *const c_void, length: usize) -> c_int {
    set_resident(addr, length, true)
}

#[unsafe(no_mangle)]
pub extern "C" fn munlock(addr: *const c_void, length: usize) -> c_int {
    set_resident(addr, length, false)
}

#[unsafe(no_mangle)]
pub extern "C" fn mlockall(flags: c_int) -> c_int {
    let valid = flags != 0 && flags & !(MCL_CURRENT | MCL_FUTURE) == 0;
    if !valid {
        return errno::status(Err(Errno(EINVAL)));
    }
    hxpager::pin_all(flags & MCL_CURRENT != 0, flags & MCL_FUTURE != 0);
    0
}

#[unsafe(no_mangle)]
pub extern "C" fn munlockall() -> c_int {
    hxpager::unpin_all();
    0
}

fn advice(addr: *mut c_void, length: usize, advice: c_int) -> Result<(), Errno> {
    if !(MADV_NORMAL..=MADV_FREE).contains(&advice) || !(addr as usize).is_multiple_of(PAGE_SIZE) {
        return Err(Errno(EINVAL));
    }
    (addr as usize).checked_add(length).map(|_| ()).ok_or(Errno(ENOMEM))
}

#[unsafe(no_mangle)]
pub extern "C" fn madvise(addr: *mut c_void, length: usize, advice_code: c_int) -> c_int {
    errno::status(advice(addr, length, advice_code).map(|()| 0))
}

#[unsafe(no_mangle)]
pub extern "C" fn posix_madvise(addr: *mut c_void, length: usize, advice_code: c_int) -> c_int {
    match advice(addr, length, advice_code) {
        Ok(()) => 0,
        Err(e) => e.0,
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn getpagesize() -> c_int {
    PAGE_SIZE as c_int
}

const SHM_DIRECTORY: &[u8] = b"/dev/shm";
const ANONYMOUS_PREFIX: &str = "/dev/shm/.anon.";
const SHM_ANON: usize = 1;
const SHM_FLAGS: c_int = O_ACCMODE | O_CREAT | O_EXCL | O_TRUNC;
const MEMFD_NAME_MAX: usize = 249;
const MEMFD_ATTEMPTS: usize = 8;
const MEMFD_MODE: c_uint = 0o600;
pub const MFD_CLOEXEC: c_uint = 1;
pub const MFD_ALLOW_SEALING: c_uint = 2;

fn shm_path(name: *const c_char) -> Result<Vec<u8>, Errno> {
    shared_path(name, b"")
}

pub(crate) fn shared_path(name: *const c_char, prefix: &[u8]) -> Result<Vec<u8>, Errno> {
    if name.is_null() {
        return Err(Errno(EINVAL));
    }
    let bytes = unsafe { CStr::from_ptr(name) }.to_bytes();
    let Some(rest) = bytes.strip_prefix(b"/") else {
        return Err(Errno(EINVAL));
    };
    if rest.is_empty() || rest.contains(&b'/') || rest == b"." || rest == b".." {
        return Err(Errno(EINVAL));
    }
    let mut path = Vec::new();
    path.try_reserve_exact(SHM_DIRECTORY.len() + prefix.len() + bytes.len() + 1)
        .map_err(|_| Errno(ENOMEM))?;
    path.extend_from_slice(SHM_DIRECTORY);
    path.push(b'/');
    path.extend_from_slice(prefix);
    path.extend_from_slice(rest);
    path.push(0);
    Ok(path)
}

fn sealable(cloexec: bool) -> Result<c_int, Errno> {
    let fd = anonymous(cloexec)?;
    let file = state::lock()?.fd(fd)?.file;
    match state::file(file).permit_seals() {
        Ok(()) => Ok(fd),
        Err(e) => {
            crate::unistd::close(fd);
            Err(e.into())
        }
    }
}

fn anonymous(cloexec: bool) -> Result<c_int, Errno> {
    let mut last = Errno(EEXIST);
    for _ in 0..MEMFD_ATTEMPTS {
        let path = alloc::format!("{ANONYMOUS_PREFIX}{:016x}\0", hxrt::random::u64());
        let flags = O_RDWR | O_CREAT | O_EXCL | if cloexec { O_CLOEXEC } else { 0 };
        match crate::fcntl::open_at(AT_FDCWD, path.as_ptr().cast(), flags, MEMFD_MODE) {
            Ok(fd) => {
                let _ = crate::unistd::remove_at(AT_FDCWD, path.as_ptr().cast(), 0);
                return Ok(fd);
            }
            Err(e) if e.0 == EEXIST => last = e,
            Err(e) => return Err(e),
        }
    }
    Err(last)
}

fn open_shared(name: *const c_char, flags: c_int, mode: c_uint) -> Result<c_int, Errno> {
    if name as usize == SHM_ANON {
        return match flags & O_ACCMODE == O_RDWR {
            true => anonymous(true),
            false => Err(Errno(EINVAL)),
        };
    }
    if flags & !SHM_FLAGS != 0 || flags & O_ACCMODE == O_WRONLY {
        return Err(Errno(EINVAL));
    }
    let path = shm_path(name)?;
    crate::fcntl::open_at(AT_FDCWD, path.as_ptr().cast(), flags | O_CLOEXEC, mode)
}

#[unsafe(no_mangle)]
pub extern "C" fn shm_open(name: *const c_char, flags: c_int, mode: u16) -> c_int {
    errno::status(open_shared(name, flags, c_uint::from(mode)))
}

#[unsafe(no_mangle)]
pub extern "C" fn shm_unlink(name: *const c_char) -> c_int {
    let removed = shm_path(name).and_then(|path| crate::unistd::remove_at(AT_FDCWD, path.as_ptr().cast(), 0));
    errno::status(removed)
}

#[unsafe(no_mangle)]
pub extern "C" fn memfd_create(name: *const c_char, flags: c_uint) -> c_int {
    let checked = match name.is_null() || flags & !(MFD_CLOEXEC | MFD_ALLOW_SEALING) != 0 {
        true => Err(Errno(EINVAL)),
        false => match unsafe { CStr::from_ptr(name) }.to_bytes().len() > MEMFD_NAME_MAX {
            true => Err(Errno(EINVAL)),
            false => Ok(flags & MFD_CLOEXEC != 0),
        },
    };
    let made = checked.and_then(|cloexec| match flags & MFD_ALLOW_SEALING {
        0 => anonymous(cloexec),
        _ => sealable(cloexec),
    });
    errno::status(made)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn mincore(addr: *const c_void, length: usize, states: *mut c_char) -> c_int {
    const RESIDENT: c_char = 1;
    if states.is_null() {
        return errno::status(Err(Errno(EFAULT)));
    }
    let checked = mapped(addr, length);
    if checked.is_ok() {
        let pages = length.div_ceil(PAGE_SIZE);
        (0..pages).for_each(|at| unsafe { states.add(at).write(RESIDENT) });
    }
    errno::status(checked.map(|()| 0))
}
