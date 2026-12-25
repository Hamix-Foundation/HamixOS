use alloc::vec::Vec;
use core::ffi::{c_char, c_int, c_uint, c_void};

use crate::errno::{self, EEXIST, EINVAL, ENOENT, ENOMEM, Errno};
use crate::fcntl::{AT_FDCWD, O_CREAT, O_EXCL, O_RDWR};
use crate::mman::{MAP_FAILED, MAP_SHARED, PROT_READ, PROT_WRITE, mmap, munmap, shared_path};
use crate::semaphore::{SEM_VALUE_MAX, Semaphore};
use crate::spin::Spin;

const PREFIX: &[u8] = b"sem.";
const SEM_BYTES: usize = size_of::<Semaphore>();
const ATTEMPTS: usize = 16;

#[derive(Clone, Copy)]
struct Opened {
    device: u64,
    inode: u64,
    address: usize,
    users: usize,
}

static OPENED: Spin<Vec<Opened>> = Spin::new(Vec::new());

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

fn unlink(path: &[u8]) -> Result<c_int, Errno> {
    crate::unistd::remove_at(AT_FDCWD, path.as_ptr().cast(), 0)
}

fn publish(path: &[u8], mode: c_uint, value: u32) -> Result<Descriptor, Errno> {
    let draft = alloc::format!("/dev/shm/.sem-{:016x}\0", hxrt::random::u64());
    let draft = draft.as_bytes();
    let fd = open(draft, O_RDWR | O_CREAT | O_EXCL, mode)?;
    let initial = Semaphore::new(value, true);
    let written = unsafe { crate::unistd::write(fd.0, (&raw const initial).cast(), SEM_BYTES) };
    let linked = match written == SEM_BYTES as isize {
        true => unsafe { crate::unistd::link(draft.as_ptr().cast(), path.as_ptr().cast()) },
        false => -1,
    };
    let outcome = match linked {
        0 => Ok(fd),
        _ => Err(Errno(errno::get())),
    };
    unlink(draft)?;
    outcome
}

fn obtain(path: &[u8], flags: c_int, mode: c_uint, value: u32) -> Result<Descriptor, Errno> {
    if flags & O_CREAT != 0 && value > SEM_VALUE_MAX {
        return Err(Errno(EINVAL));
    }
    for _ in 0..ATTEMPTS {
        if flags & O_EXCL == 0 || flags & O_CREAT == 0 {
            match open(path, O_RDWR, 0) {
                Err(Errno(ENOENT)) if flags & O_CREAT != 0 => {}
                done => return done,
            }
        }
        match publish(path, mode, value) {
            Err(Errno(EEXIST)) if flags & O_EXCL == 0 => {}
            done => return done,
        }
    }
    Err(Errno(EEXIST))
}

fn reuse(device: u64, inode: u64) -> Option<usize> {
    OPENED.with(|opened| {
        let known = opened.iter_mut().find(|o| o.device == device && o.inode == inode)?;
        known.users += 1;
        Some(known.address)
    })
}

fn attach(fd: &Descriptor) -> Result<usize, Errno> {
    let status = crate::stat::of_fd(fd.0)?;
    if status.size < SEM_BYTES as u64 {
        return Err(Errno(EINVAL));
    }
    if let Some(address) = reuse(status.device, status.inode) {
        return Ok(address);
    }
    let mapped = mmap(
        core::ptr::null_mut(),
        SEM_BYTES,
        PROT_READ | PROT_WRITE,
        MAP_SHARED,
        fd.0,
        0,
    );
    if mapped == MAP_FAILED {
        return Err(Errno(errno::get()));
    }
    if let Some(address) = reuse(status.device, status.inode) {
        munmap(mapped, SEM_BYTES);
        return Ok(address);
    }
    let kept = OPENED.with(|opened| {
        opened.try_reserve(1).map_err(|_| Errno(ENOMEM))?;
        opened.push(Opened {
            device: status.device,
            inode: status.inode,
            address: mapped as usize,
            users: 1,
        });
        Ok(mapped as usize)
    });
    if kept.is_err() {
        munmap(mapped, SEM_BYTES);
    }
    kept
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn sem_open(name: *const c_char, flags: c_int, mut args: ...) -> *mut Semaphore {
    let (mode, value) = match flags & O_CREAT {
        0 => (0, 0),
        _ => unsafe { (args.next_arg::<c_uint>(), args.next_arg::<c_uint>()) },
    };
    let opened = match flags & !(O_CREAT | O_EXCL) {
        0 => shared_path(name, PREFIX)
            .and_then(|path| obtain(&path, flags, mode, value))
            .and_then(|fd| attach(&fd)),
        _ => Err(Errno(EINVAL)),
    };
    match opened {
        Ok(address) => address as *mut Semaphore,
        Err(e) => {
            errno::set(e);
            core::ptr::null_mut()
        }
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn sem_close(sem: *mut Semaphore) -> c_int {
    let last = OPENED.with(|opened| {
        let at = opened.iter().position(|o| o.address == sem as usize)?;
        opened[at].users -= 1;
        Some(opened[at].users == 0).inspect(|&last| {
            if last {
                opened.swap_remove(at);
            }
        })
    });
    match last {
        Some(true) => munmap(sem.cast::<c_void>(), SEM_BYTES),
        Some(false) => 0,
        None => errno::status(Err(Errno(EINVAL))),
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn sem_unlink(name: *const c_char) -> c_int {
    errno::status(shared_path(name, PREFIX).and_then(|path| unlink(&path)))
}

pub(crate) fn is_quiet() -> bool {
    OPENED.is_free()
}
