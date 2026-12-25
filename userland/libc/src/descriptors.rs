use core::ffi::{c_char, c_int};

use hxproto::vfs::KIND_DIRECTORY;

use crate::errno::{self, EBADF, EINVAL, ENOTDIR, ESPIPE, Errno};
use crate::stat::of_fd;
use crate::state;
use crate::unistd::{close, ftruncate};

pub const CLOSE_RANGE_CLOEXEC: c_int = 0x4;
pub const POSIX_FADV_NORMAL: c_int = 0;
pub const POSIX_FADV_DONTNEED: c_int = 4;
pub const POSIX_FADV_NOREUSE: c_int = 5;

fn change_directory(fd: c_int) -> Result<c_int, Errno> {
    let status = of_fd(fd)?;
    if status.kind != KIND_DIRECTORY {
        return Err(Errno(ENOTDIR));
    }
    let (file, root) = {
        let mut s = state::lock()?;
        let file = s.fd(fd)?.file;
        (file, s.files()?.root)
    };
    let copy = hxproto::vfs::handle(state::file(file).duplicate()?)
        .map_err(Errno::from)?
        .endpoint()
        .0;
    let path = crate::cwd::path_of(root, copy).ok();
    let previous = {
        let mut s = state::lock()?;
        let files = s.files()?;
        files.cwd_path = path;
        core::mem::replace(&mut files.cwd, copy)
    };
    state::release(previous);
    Ok(0)
}

#[unsafe(no_mangle)]
pub extern "C" fn fchdir(fd: c_int) -> c_int {
    errno::status(change_directory(fd))
}

fn open_in(first: c_int, last: c_int) -> impl Iterator<Item = c_int> {
    let limit = state::lock().map_or(state::OPEN_MAX, |s| s.open_limit.max(state::OPEN_MAX));
    let last = last.min(limit.saturating_sub(1) as c_int);
    (first.max(0)..=last).filter(|&fd| state::lock().is_ok_and(|s| s.fd(fd).is_ok()))
}

#[unsafe(no_mangle)]
pub extern "C" fn closefrom(first: c_int) {
    for fd in open_in(first, c_int::MAX) {
        close(fd);
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn close_range(first: u32, last: u32, flags: c_int) -> c_int {
    if flags & !CLOSE_RANGE_CLOEXEC != 0 || first > last {
        return errno::status(Err(Errno(EINVAL)));
    }
    let first = c_int::try_from(first).unwrap_or(c_int::MAX);
    let last = c_int::try_from(last).unwrap_or(c_int::MAX);
    for fd in open_in(first, last) {
        match flags & CLOSE_RANGE_CLOEXEC != 0 {
            true => {
                let _ = state::lock().and_then(|mut s| s.fd_mut(fd).map(|d| d.cloexec = true));
            }
            false => {
                close(fd);
            }
        }
    }
    0
}

#[unsafe(no_mangle)]
pub extern "C" fn getdtablesize() -> c_int {
    state::lock().map_or(state::OPEN_MAX, |s| s.open_limit) as c_int
}

fn seekable(fd: c_int) -> Result<(), Errno> {
    let status = of_fd(fd)?;
    match status.kind {
        hxproto::vfs::KIND_FIFO => Err(Errno(ESPIPE)),
        _ => Ok(()),
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn posix_fadvise(fd: c_int, offset: i64, length: i64, advice: c_int) -> c_int {
    if offset < 0 || length < 0 || !(POSIX_FADV_NORMAL..=POSIX_FADV_NOREUSE).contains(&advice) {
        return EINVAL;
    }
    match seekable(fd) {
        Ok(()) => 0,
        Err(Errno(e)) => e,
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn posix_fallocate(fd: c_int, offset: i64, length: i64) -> c_int {
    if offset < 0 || length <= 0 {
        return EINVAL;
    }
    let Some(end) = offset.checked_add(length) else {
        return crate::errno::EFBIG;
    };
    let grown = seekable(fd).and_then(|()| {
        let status = of_fd(fd)?;
        if status.kind == KIND_DIRECTORY {
            return Err(Errno(EBADF));
        }
        match (status.size as i64) < end {
            true => match ftruncate(fd, end) {
                0 => Ok(()),
                _ => Err(Errno(errno::get())),
            },
            false => Ok(()),
        }
    });
    match grown {
        Ok(()) => 0,
        Err(Errno(e)) => e,
    }
}

unsafe fn copy_out(text: &[u8], buf: *mut c_char, size: usize) -> Result<(), Errno> {
    if buf.is_null() || size <= text.len() {
        return Err(Errno(crate::errno::ENAMETOOLONG));
    }
    unsafe {
        core::ptr::copy_nonoverlapping(text.as_ptr(), buf.cast::<u8>(), text.len());
        *buf.add(text.len()) = 0;
    }
    Ok(())
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn gethostname(buf: *mut c_char, size: usize) -> c_int {
    errno::status(unsafe { copy_out(crate::system::host_name().as_bytes(), buf, size) }.map(|()| 0))
}

const LOGIN_BYTES: usize = 64;
static mut LOGIN: [u8; LOGIN_BYTES] = [0; LOGIN_BYTES];

fn login_name(out: &mut [u8]) -> Result<usize, Errno> {
    let mut entry = core::mem::MaybeUninit::<crate::accounts::Passwd>::uninit();
    let mut scratch = [0 as c_char; 1024];
    let mut found: *mut crate::accounts::Passwd = core::ptr::null_mut();
    let code = unsafe {
        crate::accounts::getpwuid_r(
            crate::cred::getuid(),
            entry.as_mut_ptr(),
            scratch.as_mut_ptr(),
            scratch.len(),
            &mut found,
        )
    };
    if code != 0 {
        return Err(Errno(code));
    }
    if found.is_null() {
        return Err(Errno(crate::errno::ENOENT));
    }
    let name = unsafe { core::ffi::CStr::from_ptr((*found).pw_name) }.to_bytes();
    if name.len() >= out.len() {
        return Err(Errno(crate::errno::ERANGE));
    }
    out[..name.len()].copy_from_slice(name);
    out[name.len()] = 0;
    Ok(name.len())
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn getlogin_r(buf: *mut c_char, size: usize) -> c_int {
    if buf.is_null() {
        return EINVAL;
    }
    let out = unsafe { core::slice::from_raw_parts_mut(buf.cast::<u8>(), size) };
    match login_name(out) {
        Ok(_) => 0,
        Err(Errno(e)) => e,
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn getlogin() -> *mut c_char {
    let buf = unsafe { core::slice::from_raw_parts_mut((&raw mut LOGIN).cast::<u8>(), LOGIN_BYTES) };
    match login_name(buf) {
        Ok(_) => buf.as_mut_ptr().cast(),
        Err(e) => {
            errno::set(e);
            core::ptr::null_mut()
        }
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn getdomainname(buf: *mut c_char, size: c_int) -> c_int {
    let size = usize::try_from(size).unwrap_or(0);
    errno::status(unsafe { copy_out(b"", buf, size) }.map(|()| 0))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ftok(path: *const c_char, project: c_int) -> i64 {
    match crate::stat::of_path(crate::fcntl::AT_FDCWD, path) {
        Ok(s) => (i64::from(project & 0xff)) << 24 | ((s.device & 0xff) << 16) as i64 | (s.inode & 0xffff) as i64,
        Err(e) => errno::status(Err(e)).into(),
    }
}

const COPY_CHUNK: usize = 65536;

fn offset_pointer<'a>(offset: *mut i64) -> Result<Option<&'a mut i64>, Errno> {
    let offset = unsafe { offset.as_mut() };
    match &offset {
        Some(at) if **at < 0 => Err(Errno(EINVAL)),
        _ => Ok(offset),
    }
}

fn copy_range(
    from: c_int,
    from_at: *mut i64,
    to: c_int,
    to_at: *mut i64,
    length: usize,
    flags: core::ffi::c_uint,
) -> Result<isize, Errno> {
    use crate::unistd::{pread, pwrite, read, write};
    if flags != 0 {
        return Err(Errno(EINVAL));
    }
    let (from_at, to_at) = (offset_pointer(from_at)?, offset_pointer(to_at)?);
    let mut chunk = alloc::vec![0u8; length.min(COPY_CHUNK)];
    let buffer = chunk.as_mut_ptr().cast();
    let got = match &from_at {
        Some(at) => unsafe { pread(from, buffer, chunk.len(), **at) },
        None => unsafe { read(from, buffer, chunk.len()) },
    };
    let got = usize::try_from(got).map_err(|_| Errno(errno::get()))?;
    let put = match &to_at {
        Some(at) => unsafe { pwrite(to, buffer, got, **at) },
        None => unsafe { write(to, buffer, got) },
    };
    let put = usize::try_from(put).map_err(|_| Errno(errno::get()))?;
    match from_at {
        Some(at) => *at += put as i64,
        None if put < got => {
            crate::unistd::lseek(from, put as i64 - got as i64, crate::unistd::SEEK_CURRENT);
        }
        None => {}
    }
    if let Some(at) = to_at {
        *at += put as i64;
    }
    Ok(put as isize)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn copy_file_range(
    from: c_int,
    from_at: *mut i64,
    to: c_int,
    to_at: *mut i64,
    length: usize,
    flags: core::ffi::c_uint,
) -> isize {
    copy_range(from, from_at, to, to_at, length, flags).unwrap_or_else(|e| errno::status(Err(e)) as isize)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn cuserid(out: *mut c_char) -> *mut c_char {
    let name = crate::accounts::getpwuid(crate::cred::geteuid());
    let Some(user) = (unsafe { name.as_ref() }) else {
        if !out.is_null() {
            unsafe { out.write(0) };
        }
        return core::ptr::null_mut();
    };
    let kept = match out.is_null() {
        true => (&raw mut LOGIN).cast::<c_char>(),
        false => out,
    };
    unsafe { crate::string::strlcpy(kept, user.pw_name, LOGIN_BYTES) };
    kept
}
