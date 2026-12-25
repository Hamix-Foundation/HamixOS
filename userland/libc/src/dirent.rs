use alloc::boxed::Box;
use alloc::vec::Vec;
use core::ffi::{c_char, c_int, c_void};
use core::mem::offset_of;
use core::ptr;

use hxproto::vfs::{KIND_CHARACTER, KIND_DIRECTORY, KIND_FIFO, KIND_FILE, KIND_SOCKET, KIND_SYMLINK, NAME_BYTES};
use hxproto::vfs::{SEEK_CUR, SEEK_SET};
use hxrt::sys::abi::CPtr;

use crate::errno::{self, EBADF, EFAULT, EINVAL, ENOTDIR, EOVERFLOW, Errno};
use crate::fcntl::{AT_FDCWD, O_CLOEXEC, O_DIRECTORY, O_RDONLY, open_at};
use crate::stat::of_fd;
use crate::state;
use crate::unistd::close;

pub const DT_UNKNOWN: u8 = 0;
pub const DT_FIFO: u8 = 1;
pub const DT_CHR: u8 = 2;
pub const DT_DIR: u8 = 4;
pub const DT_REG: u8 = 8;
pub const DT_LNK: u8 = 10;
pub const DT_SOCK: u8 = 12;

#[repr(C)]
pub struct Dirent {
    pub d_fileno: u64,
    pub d_off: i64,
    pub d_reclen: u16,
    pub d_type: u8,
    pub d_pad0: u8,
    pub d_namlen: u16,
    pub d_pad1: u16,
    pub d_name: [c_char; NAME_BYTES + 1],
}

pub struct Dir {
    fd: c_int,
    cookie: u64,
    entry: Dirent,
}

fn entry_type(kind: u8) -> u8 {
    match kind {
        KIND_FILE => DT_REG,
        KIND_DIRECTORY => DT_DIR,
        KIND_CHARACTER => DT_CHR,
        KIND_FIFO => DT_FIFO,
        KIND_SOCKET => DT_SOCK,
        KIND_SYMLINK => DT_LNK,
        _ => DT_UNKNOWN,
    }
}

fn wrap(fd: c_int) -> *mut Dir {
    Box::into_raw(Box::new(Dir {
        fd,
        cookie: 0,
        entry: blank_entry(),
    }))
}

fn null_with(e: Errno) -> *mut Dir {
    errno::set(e);
    ptr::null_mut()
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn opendir(name: *const c_char) -> *mut Dir {
    match open_at(AT_FDCWD, name, O_RDONLY | O_DIRECTORY | O_CLOEXEC, 0) {
        Ok(fd) => wrap(fd),
        Err(e) => null_with(e),
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn fdopendir(fd: c_int) -> *mut Dir {
    match of_fd(fd) {
        Ok(s) if s.kind == KIND_DIRECTORY => wrap(fd),
        Ok(_) => null_with(Errno(ENOTDIR)),
        Err(e) => null_with(e),
    }
}

fn blank_entry() -> Dirent {
    Dirent {
        d_fileno: 0,
        d_off: 0,
        d_reclen: size_of::<Dirent>() as u16,
        d_type: DT_UNKNOWN,
        d_pad0: 0,
        d_namlen: 0,
        d_pad1: 0,
        d_name: [0; NAME_BYTES + 1],
    }
}

fn read_entry(file: CPtr, cookie: u64, entry: &mut Dirent) -> Result<Option<u64>, Errno> {
    let Some(found) = state::file(file).read_dir(cookie)? else {
        return Ok(None);
    };
    let name = found.name.as_slice();
    entry.d_fileno = found.inode;
    entry.d_off = found.next as i64;
    entry.d_type = entry_type(found.kind);
    entry.d_namlen = name.len() as u16;
    for (dst, &b) in entry.d_name.iter_mut().zip(name) {
        *dst = c_char::from_ne_bytes([b]);
    }
    entry.d_name[name.len()] = 0;
    Ok(Some(found.next))
}

fn next(dir: &mut Dir) -> Result<Option<*mut Dirent>, Errno> {
    let file = state::lock()?.fd(dir.fd)?.file;
    let Some(next) = read_entry(file, dir.cookie, &mut dir.entry)? else {
        return Ok(None);
    };
    dir.cookie = next;
    Ok(Some(&raw mut dir.entry))
}

fn fill_entries(fd: c_int, out: *mut c_void, room: usize) -> Result<(usize, u64), Errno> {
    if out.is_null() {
        return Err(Errno(EFAULT));
    }
    if of_fd(fd)?.kind != KIND_DIRECTORY {
        return Err(Errno(ENOTDIR));
    }
    let file = state::lock()?.fd(fd)?.file;
    let start = state::file(file).seek(0, SEEK_CUR)?;
    let mut cookie = start;
    let mut used = 0;
    let mut entry = blank_entry();
    while let Some(next) = read_entry(file, cookie, &mut entry)? {
        let length = offset_of!(Dirent, d_name) + usize::from(entry.d_namlen) + 1;
        let record = length.next_multiple_of(align_of::<Dirent>());
        if record > room - used {
            if used == 0 {
                return Err(Errno(EINVAL));
            }
            break;
        }
        entry.d_reclen = record as u16;
        unsafe { ptr::copy_nonoverlapping((&raw const entry).cast::<u8>(), out.cast::<u8>().add(used), length) };
        used += record;
        cookie = next;
    }
    let end = i64::try_from(cookie).map_err(|_| Errno(EOVERFLOW))?;
    state::file(file).seek(end, SEEK_SET)?;
    Ok((used, start))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn posix_getdents(fd: c_int, out: *mut c_void, room: usize, flags: c_int) -> isize {
    errno::size(match flags {
        0 => fill_entries(fd, out, room).map(|(used, _)| used as isize),
        _ => Err(Errno(EINVAL)),
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn getdents(fd: c_int, out: *mut c_char, room: usize) -> isize {
    unsafe { posix_getdents(fd, out.cast(), room, 0) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn getdirentries(fd: c_int, out: *mut c_char, room: usize, base: *mut i64) -> isize {
    errno::size(fill_entries(fd, out.cast(), room).map(|(used, start)| {
        if let Some(base) = unsafe { base.as_mut() } {
            *base = start as i64;
        }
        used as isize
    }))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn readdir(dir: *mut Dir) -> *mut Dirent {
    let Some(dir) = (unsafe { dir.as_mut() }) else {
        errno::set(Errno(EBADF));
        return ptr::null_mut();
    };
    match next(dir) {
        Ok(Some(e)) => e,
        Ok(None) => ptr::null_mut(),
        Err(e) => {
            errno::set(e);
            ptr::null_mut()
        }
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rewinddir(dir: *mut Dir) {
    if let Some(dir) = unsafe { dir.as_mut() } {
        dir.cookie = 0;
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn dirfd(dir: *mut Dir) -> c_int {
    match unsafe { dir.as_ref() } {
        Some(d) => d.fd,
        None => errno::status(Err(Errno(EBADF))),
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn closedir(dir: *mut Dir) -> c_int {
    if dir.is_null() {
        return errno::status(Err(Errno(EBADF)));
    }
    let dir = unsafe { Box::from_raw(dir) };
    close(dir.fd)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn fdclosedir(dir: *mut Dir) -> c_int {
    match dir.is_null() {
        true => errno::status(Err(Errno(EBADF))),
        false => unsafe { Box::from_raw(dir) }.fd,
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn telldir(dir: *mut Dir) -> core::ffi::c_long {
    match unsafe { dir.as_ref() } {
        Some(d) => d.cookie as core::ffi::c_long,
        None => errno::status(Err(Errno(EBADF))) as core::ffi::c_long,
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn seekdir(dir: *mut Dir, at: core::ffi::c_long) {
    if let Some(dir) = unsafe { dir.as_mut() } {
        dir.cookie = at as u64;
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn readdir_r(dir: *mut Dir, entry: *mut Dirent, result: *mut *mut Dirent) -> c_int {
    let Some(dir) = (unsafe { dir.as_mut() }) else {
        return EBADF;
    };
    match next(dir) {
        Ok(Some(found)) => {
            unsafe {
                ptr::copy_nonoverlapping(found, entry, 1);
                *result = entry;
            }
            0
        }
        Ok(None) => {
            unsafe { *result = ptr::null_mut() };
            0
        }
        Err(Errno(e)) => e,
    }
}

type Filter = Option<unsafe extern "C" fn(*const Dirent) -> c_int>;
type Compare = Option<unsafe extern "C" fn(*const *const Dirent, *const *const Dirent) -> c_int>;

fn collect(dir: &mut Dir, keep: Filter) -> Result<Vec<*mut Dirent>, Errno> {
    let mut found: Vec<*mut Dirent> = Vec::new();
    let mut failure = None;
    while let Some(entry) = next(dir).inspect_err(|&e| failure = Some(e)).ok().flatten() {
        if keep.is_some_and(|f| unsafe { f(entry) } == 0) {
            continue;
        }
        let copy = crate::malloc::malloc(size_of::<Dirent>()).cast::<Dirent>();
        if copy.is_null() || found.try_reserve(1).is_err() {
            unsafe { crate::malloc::free(copy.cast()) };
            failure = Some(Errno(crate::errno::ENOMEM));
            break;
        }
        unsafe { ptr::copy_nonoverlapping(entry, copy, 1) };
        found.push(copy);
    }
    match failure {
        Some(e) => {
            found.into_iter().for_each(|e| unsafe { crate::malloc::free(e.cast()) });
            Err(e)
        }
        None => Ok(found),
    }
}

fn hand_out(found: Vec<*mut Dirent>, out: *mut *mut *mut Dirent) -> Result<c_int, Errno> {
    let count = found.len();
    let list = crate::malloc::malloc(count.max(1) * size_of::<*mut Dirent>()).cast::<*mut Dirent>();
    if list.is_null() {
        found.into_iter().for_each(|e| unsafe { crate::malloc::free(e.cast()) });
        return Err(Errno(crate::errno::ENOMEM));
    }
    unsafe {
        ptr::copy_nonoverlapping(found.as_ptr(), list, count);
        *out = list;
    }
    c_int::try_from(count).map_err(|_| Errno(EOVERFLOW))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn scandir(
    name: *const c_char,
    out: *mut *mut *mut Dirent,
    keep: Filter,
    compare: Compare,
) -> c_int {
    unsafe { scandirat(AT_FDCWD, name, out, keep, compare) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn scandirat(
    at: c_int,
    name: *const c_char,
    out: *mut *mut *mut Dirent,
    keep: Filter,
    compare: Compare,
) -> c_int {
    let dir = match open_at(at, name, O_RDONLY | O_DIRECTORY | O_CLOEXEC, 0) {
        Ok(fd) => wrap(fd),
        Err(e) => return errno::status(Err(e)),
    };
    let Some(open) = (unsafe { dir.as_mut() }) else {
        return -1;
    };
    let collected = collect(open, keep);
    unsafe { closedir(dir) };
    let scanned = collected.and_then(|mut found| {
        if let Some(compare) = compare {
            found.sort_by(|a, b| {
                let (a, b) = (a.cast_const(), b.cast_const());
                unsafe { compare(&a, &b) }.cmp(&0)
            });
        }
        hand_out(found, out)
    });
    errno::status(scanned)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn alphasort(a: *const *const Dirent, b: *const *const Dirent) -> c_int {
    unsafe { crate::string::strcoll((**a).d_name.as_ptr(), (**b).d_name.as_ptr()) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn versionsort(a: *const *const Dirent, b: *const *const Dirent) -> c_int {
    unsafe { crate::textual::strverscmp((**a).d_name.as_ptr(), (**b).d_name.as_ptr()) }
}
