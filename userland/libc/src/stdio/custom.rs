use alloc::boxed::Box;
use core::ffi::{c_char, c_int, c_void};

use super::{Backing, Buffering, File, NO_DESCRIPTOR, create_stream, mode_flags, null_with};
use crate::errno::{self, EBADF, EINVAL, ENOMEM, ENOSPC, ESPIPE, Errno};
use crate::fcntl::{O_ACCMODE, O_APPEND, O_RDONLY, O_TRUNC, O_WRONLY};
use crate::malloc::{calloc, free};
use crate::unistd::{SEEK_CURRENT, SEEK_FINISH, SEEK_START};

type BsdRead = unsafe extern "C" fn(*mut c_void, *mut c_char, c_int) -> c_int;
type BsdWrite = unsafe extern "C" fn(*mut c_void, *const c_char, c_int) -> c_int;
type BsdSeek = unsafe extern "C" fn(*mut c_void, i64, c_int) -> i64;
type Close = unsafe extern "C" fn(*mut c_void) -> c_int;
type CookieRead = unsafe extern "C" fn(*mut c_void, *mut c_char, usize) -> isize;
type CookieWrite = unsafe extern "C" fn(*mut c_void, *const c_char, usize) -> isize;
type CookieSeek = unsafe extern "C" fn(*mut c_void, *mut i64, c_int) -> c_int;

#[repr(C)]
pub struct CookieFunctions {
    read: Option<CookieRead>,
    write: Option<CookieWrite>,
    seek: Option<CookieSeek>,
    close: Option<Close>,
}

pub struct Area {
    data: *mut u8,
    size: usize,
    end: usize,
    position: usize,
    append: bool,
    readable: bool,
    writable: bool,
    owned: bool,
}

pub enum Handlers {
    Bsd {
        cookie: *mut c_void,
        read: Option<BsdRead>,
        write: Option<BsdWrite>,
        seek: Option<BsdSeek>,
        close: Option<Close>,
    },
    Cookie {
        cookie: *mut c_void,
        functions: CookieFunctions,
    },
    Area(Box<Area>),
}

unsafe impl Send for Handlers {}

impl Area {
    fn read(&mut self, out: &mut [u8]) -> Result<isize, Errno> {
        if !self.readable {
            return Err(Errno(EBADF));
        }
        let count = self.end.saturating_sub(self.position).min(out.len());
        unsafe { core::ptr::copy_nonoverlapping(self.data.add(self.position), out.as_mut_ptr(), count) };
        self.position += count;
        Ok(count as isize)
    }

    fn write(&mut self, bytes: &[u8]) -> Result<isize, Errno> {
        if !self.writable {
            return Err(Errno(EBADF));
        }
        if self.append {
            self.position = self.end;
        }
        let count = self.size.saturating_sub(self.position).min(bytes.len());
        if count == 0 {
            return Err(Errno(ENOSPC));
        }
        unsafe { core::ptr::copy_nonoverlapping(bytes.as_ptr(), self.data.add(self.position), count) };
        self.position += count;
        if self.position > self.end {
            self.end = self.position;
            if self.end < self.size {
                unsafe { self.data.add(self.end).write(0) };
            }
        }
        Ok(count as isize)
    }

    fn seek(&mut self, offset: i64, whence: c_int) -> Result<isize, Errno> {
        let base = match whence {
            SEEK_START => 0,
            SEEK_CURRENT => self.position,
            SEEK_FINISH => self.end,
            _ => return Err(Errno(EINVAL)),
        };
        let target = base as i64 + offset;
        self.position = usize::try_from(target)
            .ok()
            .filter(|&at| at <= self.size)
            .ok_or(Errno(EINVAL))?;
        Ok(self.position as isize)
    }
}

impl Drop for Area {
    fn drop(&mut self) {
        if self.owned {
            unsafe { free(self.data.cast()) };
        }
    }
}

fn clamped(length: usize) -> c_int {
    c_int::try_from(length).unwrap_or(c_int::MAX)
}

impl Handlers {
    pub fn read(&mut self, out: &mut [u8]) -> isize {
        let at = out.as_mut_ptr().cast();
        match self {
            Self::Bsd {
                cookie,
                read: Some(read),
                ..
            } => unsafe { read(*cookie, at, clamped(out.len())) as isize },
            Self::Cookie {
                cookie,
                functions: CookieFunctions { read: Some(read), .. },
            } => unsafe { read(*cookie, at, out.len()) },
            Self::Area(area) => errno::size(area.read(out)),
            _ => errno::size(Err(Errno(EBADF))),
        }
    }

    pub fn write(&mut self, bytes: &[u8]) -> isize {
        let at = bytes.as_ptr().cast();
        match self {
            Self::Bsd {
                cookie,
                write: Some(write),
                ..
            } => unsafe { write(*cookie, at, clamped(bytes.len())) as isize },
            Self::Cookie {
                cookie,
                functions: CookieFunctions { write: Some(write), .. },
            } => unsafe { write(*cookie, at, bytes.len()) },
            Self::Area(area) => errno::size(area.write(bytes)),
            _ => errno::size(Err(Errno(EBADF))),
        }
    }

    pub fn seek(&mut self, offset: i64, whence: c_int) -> i64 {
        match self {
            Self::Bsd {
                cookie,
                seek: Some(seek),
                ..
            } => unsafe { seek(*cookie, offset, whence) },
            Self::Cookie {
                cookie,
                functions: CookieFunctions { seek: Some(seek), .. },
            } => {
                let mut position = offset;
                match unsafe { seek(*cookie, &raw mut position, whence) } {
                    0 => position,
                    _ => -1,
                }
            }
            Self::Area(area) => errno::size(area.seek(offset, whence)) as i64,
            _ => errno::size(Err(Errno(ESPIPE))) as i64,
        }
    }

    pub fn close(&mut self) -> c_int {
        match self {
            Self::Bsd {
                cookie,
                close: Some(close),
                ..
            }
            | Self::Cookie {
                cookie,
                functions: CookieFunctions { close: Some(close), .. },
            } => unsafe { close(*cookie) },
            _ => 0,
        }
    }
}

fn open(handlers: Handlers) -> Result<*mut File, Errno> {
    create_stream(NO_DESCRIPTOR, Buffering::Full, Backing::Custom(handlers))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn funopen(
    cookie: *const c_void,
    read: Option<BsdRead>,
    write: Option<BsdWrite>,
    seek: Option<BsdSeek>,
    close: Option<Close>,
) -> *mut File {
    if read.is_none() && write.is_none() {
        return null_with(Errno(EINVAL));
    }
    open(Handlers::Bsd {
        cookie: cookie.cast_mut(),
        read,
        write,
        seek,
        close,
    })
    .unwrap_or_else(null_with)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn fopencookie(
    cookie: *mut c_void,
    mode: *const c_char,
    functions: CookieFunctions,
) -> *mut File {
    crate::path::c_bytes(mode)
        .and_then(mode_flags)
        .and_then(|flags| {
            let access = flags & O_ACCMODE;
            let functions = CookieFunctions {
                read: functions.read.filter(|_| access != O_WRONLY),
                write: functions.write.filter(|_| access != O_RDONLY),
                ..functions
            };
            open(Handlers::Cookie { cookie, functions })
        })
        .unwrap_or_else(null_with)
}

fn area(buffer: *mut c_void, size: usize, mode: *const c_char) -> Result<Area, Errno> {
    let flags = crate::path::c_bytes(mode).and_then(mode_flags)?;
    if size == 0 {
        return Err(Errno(EINVAL));
    }
    let owned = buffer.is_null();
    let data = match owned {
        true => calloc(size, 1),
        false => buffer,
    }
    .cast::<u8>();
    if data.is_null() {
        return Err(Errno(ENOMEM));
    }
    let append = flags & O_APPEND != 0;
    let contents = || {
        let bytes = unsafe { core::slice::from_raw_parts(data, size) };
        bytes.iter().position(|&b| b == 0).unwrap_or(size)
    };
    let end = match flags & O_ACCMODE {
        _ if flags & O_TRUNC != 0 => {
            unsafe { data.write(0) };
            0
        }
        _ if append => contents(),
        _ => size,
    };
    Ok(Area {
        data,
        size,
        end,
        position: if append { end } else { 0 },
        append,
        readable: flags & O_ACCMODE != O_WRONLY,
        writable: flags & O_ACCMODE != O_RDONLY,
        owned,
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn fmemopen(buffer: *mut c_void, size: usize, mode: *const c_char) -> *mut File {
    area(buffer, size, mode)
        .and_then(|area| open(Handlers::Area(Box::new(area))))
        .unwrap_or_else(null_with)
}
