use alloc::vec::Vec;
use core::ffi::{c_int, c_void};

use crate::errno::{self, EINVAL, ENOMEM, EOPNOTSUPP, Errno};

pub const IOV_MAX: usize = 1024;
const READ_STEP: usize = 1 << 20;

#[repr(C)]
pub struct Iovec {
    pub iov_base: *mut c_void,
    pub iov_len: usize,
}

pub(crate) fn vectors<'a>(iov: *const Iovec, count: c_int) -> Result<&'a [Iovec], Errno> {
    let count = usize::try_from(count)
        .ok()
        .filter(|&n| n <= IOV_MAX)
        .ok_or(Errno(EINVAL))?;
    if count == 0 {
        return Ok(&[]);
    }
    if iov.is_null() {
        return Err(Errno(EINVAL));
    }
    let vectors = unsafe { core::slice::from_raw_parts(iov, count) };
    vectors
        .iter()
        .try_fold(0usize, |total, v| total.checked_add(v.iov_len))
        .filter(|&total| total <= isize::MAX as usize)
        .ok_or(Errno(EINVAL))?;
    Ok(vectors)
}

fn parts(vectors: &[Iovec]) -> impl Iterator<Item = (*mut u8, usize)> + '_ {
    vectors
        .iter()
        .filter(|v| v.iov_len != 0)
        .map(|v| (v.iov_base.cast::<u8>(), v.iov_len))
}

fn buffer(size: usize) -> Result<Vec<u8>, Errno> {
    let mut data = Vec::new();
    data.try_reserve_exact(size).map_err(|_| Errno(ENOMEM))?;
    Ok(data)
}

pub(crate) fn gather(vectors: &[Iovec]) -> Result<Vec<u8>, Errno> {
    let mut data = buffer(vectors.iter().map(|v| v.iov_len).sum())?;
    for (base, len) in parts(vectors) {
        data.extend_from_slice(unsafe { core::slice::from_raw_parts(base, len) });
    }
    Ok(data)
}

fn scatter(vectors: &[Iovec], mut skipped: usize, mut data: &[u8]) {
    for (base, len) in parts(vectors) {
        let from = skipped.min(len);
        skipped -= from;
        let n = (len - from).min(data.len());
        unsafe { core::ptr::copy_nonoverlapping(data.as_ptr(), base.add(from), n) };
        data = &data[n..];
        if data.is_empty() {
            return;
        }
    }
}

fn read_vectors(fd: c_int, vectors: &[Iovec]) -> Result<isize, Errno> {
    if let [only] = vectors {
        return crate::unistd::read_into(fd, only.iov_base, only.iov_len);
    }
    let wanted: usize = vectors.iter().map(|v| v.iov_len).sum();
    let mut data = buffer(wanted.min(READ_STEP))?;
    data.resize(wanted.min(READ_STEP), 0);
    let mut done = 0;
    loop {
        let step = (wanted - done).min(data.len());
        let got = match crate::unistd::read_into(fd, data.as_mut_ptr().cast(), step) {
            Ok(got) => got as usize,
            Err(_) if done > 0 => break,
            Err(e) => return Err(e),
        };
        scatter(vectors, done, &data[..got]);
        done += got;
        if got < step || done == wanted || !crate::unistd::is_seekable(fd) {
            break;
        }
    }
    Ok(done as isize)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn readv(fd: c_int, iov: *const Iovec, count: c_int) -> isize {
    crate::pthread::testcancel();
    errno::size(vectors(iov, count).and_then(|v| read_vectors(fd, v)))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn writev(fd: c_int, iov: *const Iovec, count: c_int) -> isize {
    crate::pthread::testcancel();
    match vectors(iov, count).and_then(gather) {
        Ok(data) => unsafe { crate::unistd::write(fd, data.as_ptr().cast(), data.len()) },
        Err(e) => {
            errno::set(e);
            -1
        }
    }
}

fn at_offset(vectors: &[Iovec], offset: i64, transfer: impl Fn(*mut u8, usize, i64) -> isize) -> Result<isize, Errno> {
    if offset < 0 {
        return Err(Errno(EINVAL));
    }
    let mut done = 0;
    for (base, len) in parts(vectors) {
        let at = offset.checked_add(done as i64).ok_or(Errno(EINVAL))?;
        match transfer(base, len, at) {
            n if n < 0 && done == 0 => return Err(Errno(errno::get())),
            n if n < 0 => return Ok(done),
            n => {
                done += n;
                if (n as usize) < len {
                    return Ok(done);
                }
            }
        }
    }
    Ok(done)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn preadv(fd: c_int, iov: *const Iovec, count: c_int, offset: i64) -> isize {
    let read = |base: *mut u8, len, at| unsafe { crate::unistd::pread(fd, base.cast(), len, at) };
    errno::size(vectors(iov, count).and_then(|v| at_offset(v, offset, read)))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pwritev(fd: c_int, iov: *const Iovec, count: c_int, offset: i64) -> isize {
    let write = |base: *mut u8, len, at| unsafe { crate::unistd::pwrite(fd, base.cast(), len, at) };
    errno::size(vectors(iov, count).and_then(|v| at_offset(v, offset, write)))
}

fn plain(flags: c_int) -> Result<(), Errno> {
    match flags {
        0 => Ok(()),
        _ => Err(Errno(EOPNOTSUPP)),
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn preadv2(fd: c_int, iov: *const Iovec, count: c_int, offset: i64, flags: c_int) -> isize {
    match (plain(flags), offset) {
        (Err(e), _) => errno::size(Err(e)),
        (Ok(()), -1) => unsafe { readv(fd, iov, count) },
        (Ok(()), offset) => unsafe { preadv(fd, iov, count, offset) },
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pwritev2(fd: c_int, iov: *const Iovec, count: c_int, offset: i64, flags: c_int) -> isize {
    match (plain(flags), offset) {
        (Err(e), _) => errno::size(Err(e)),
        (Ok(()), -1) => unsafe { writev(fd, iov, count) },
        (Ok(()), offset) => unsafe { pwritev(fd, iov, count, offset) },
    }
}
