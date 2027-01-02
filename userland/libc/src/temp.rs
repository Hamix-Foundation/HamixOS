use core::ffi::{c_char, c_int};
use core::ptr;

use crate::errno::{self, EEXIST, EINVAL, ENOENT, Errno};
use crate::fcntl::{AT_FDCWD, O_APPEND, O_CLOEXEC, O_CREAT, O_EXCL, O_RDWR, open_at};
use crate::random::arc4random_buf;
use crate::unistd::mkdirat;

const PLACEHOLDER: u8 = b'X';
const MIN_PLACEHOLDERS: usize = 6;
const ATTEMPTS: usize = 256;
const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789._";
const FILE_MODE: u32 = 0o600;
const DIRECTORY_MODE: u16 = 0o700;
const EXTRA_FLAGS: c_int = O_APPEND | O_CLOEXEC;

unsafe fn placeholders<'a>(template: *mut c_char, suffix: usize) -> Result<&'a mut [u8], Errno> {
    if template.is_null() {
        return Err(Errno(EINVAL));
    }
    let len = unsafe { core::ffi::CStr::from_ptr(template) }.count_bytes();
    let end = len.checked_sub(suffix).ok_or(Errno(EINVAL))?;
    let bytes = unsafe { core::slice::from_raw_parts_mut(template.cast::<u8>(), end) };
    let count = bytes.iter().rev().take_while(|&&b| b == PLACEHOLDER).count();
    if count < MIN_PLACEHOLDERS {
        return Err(Errno(EINVAL));
    }
    Ok(&mut bytes[end - count..])
}

fn fill(slots: &mut [u8]) {
    let mut noise = [0u8; 64];
    unsafe { arc4random_buf(noise.as_mut_ptr().cast(), noise.len()) };
    for (slot, n) in slots.iter_mut().zip(noise.iter().cycle()) {
        *slot = ALPHABET[usize::from(n % 64)];
    }
}

unsafe fn create_unique(
    template: *mut c_char,
    suffix: usize,
    create: impl Fn(*const c_char) -> Result<c_int, Errno>,
) -> Result<c_int, Errno> {
    let slots = unsafe { placeholders(template, suffix) }?;
    for _ in 0..ATTEMPTS {
        fill(slots);
        match create(template) {
            Err(Errno(EEXIST)) => continue,
            other => return other,
        }
    }
    Err(Errno(EEXIST))
}

unsafe fn make_file(at: c_int, template: *mut c_char, suffix: c_int, flags: c_int) -> c_int {
    let made = usize::try_from(suffix)
        .map_err(|_| Errno(EINVAL))
        .and_then(|suffix| match flags & !EXTRA_FLAGS {
            0 => unsafe {
                create_unique(template, suffix, |name| {
                    open_at(at, name, O_RDWR | O_CREAT | O_EXCL | flags, FILE_MODE)
                })
            },
            _ => Err(Errno(EINVAL)),
        });
    errno::status(made)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn mkstemp(template: *mut c_char) -> c_int {
    unsafe { make_file(AT_FDCWD, template, 0, 0) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn mkostemp(template: *mut c_char, flags: c_int) -> c_int {
    unsafe { make_file(AT_FDCWD, template, 0, flags) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn mkstemps(template: *mut c_char, suffix: c_int) -> c_int {
    unsafe { make_file(AT_FDCWD, template, suffix, 0) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn mkostemps(template: *mut c_char, suffix: c_int, flags: c_int) -> c_int {
    unsafe { make_file(AT_FDCWD, template, suffix, flags) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn mkdtemp(template: *mut c_char) -> *mut c_char {
    unsafe { make_directory(AT_FDCWD, template, 0) }
}

unsafe fn make_directory(at: c_int, template: *mut c_char, suffix: c_int) -> *mut c_char {
    let Ok(suffix) = usize::try_from(suffix) else {
        errno::set(Errno(EINVAL));
        return ptr::null_mut();
    };
    let made = unsafe {
        create_unique(template, suffix, |name| match mkdirat(at, name, DIRECTORY_MODE) {
            0 => Ok(0),
            _ => Err(Errno(errno::get())),
        })
    };
    match made {
        Ok(_) => template,
        Err(e) => {
            errno::set(e);
            ptr::null_mut()
        }
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn mkdtemps(template: *mut c_char, suffix: c_int) -> *mut c_char {
    unsafe { make_directory(AT_FDCWD, template, suffix) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn mkdtempat(at: c_int, template: *mut c_char) -> *mut c_char {
    unsafe { make_directory(at, template, 0) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn mkstempsat(at: c_int, template: *mut c_char, suffix: c_int) -> c_int {
    unsafe { make_file(at, template, suffix, 0) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn mkostempsat(at: c_int, template: *mut c_char, suffix: c_int, flags: c_int) -> c_int {
    unsafe { make_file(at, template, suffix, flags) }
}

fn vacant(name: *const c_char) -> Result<c_int, Errno> {
    let mut status = core::mem::MaybeUninit::uninit();
    match unsafe { crate::stat::lstat(name, status.as_mut_ptr()) } {
        0 => Err(Errno(EEXIST)),
        _ => match errno::get() {
            ENOENT => Ok(0),
            e => Err(Errno(e)),
        },
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn mktemp(template: *mut c_char) -> *mut c_char {
    if let Err(e) = unsafe { create_unique(template, 0, vacant) } {
        errno::set(e);
        if !template.is_null() {
            unsafe { template.write(0) };
        }
    }
    template
}

const L_TMPNAM: usize = 1024;
const TMPNAM_TEMPLATE: &[u8] = b"/tmp/tmp.XXXXXXXXXX\0";
static mut TMPNAM: [c_char; L_TMPNAM] = [0; L_TMPNAM];

#[unsafe(no_mangle)]
pub unsafe extern "C" fn tmpnam(out: *mut c_char) -> *mut c_char {
    let out = match out.is_null() {
        true => (&raw mut TMPNAM).cast(),
        false => out,
    };
    unsafe { ptr::copy_nonoverlapping(TMPNAM_TEMPLATE.as_ptr().cast(), out, TMPNAM_TEMPLATE.len()) };
    match unsafe { create_unique(out, 0, vacant) } {
        Ok(_) => out,
        Err(_) => ptr::null_mut(),
    }
}

fn usable_directory(name: *const c_char) -> bool {
    const WRITE_AND_SEARCH: c_int = 3;
    !name.is_null() && unsafe { crate::perm::access(name, WRITE_AND_SEARCH) } == 0
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn tempnam(directory: *const c_char, prefix: *const c_char) -> *mut c_char {
    let from_environment = unsafe { crate::env::secure_getenv(c"TMPDIR".as_ptr()) }.cast_const();
    let chosen = [from_environment, directory]
        .into_iter()
        .find(|&d| usable_directory(d))
        .unwrap_or(c"/tmp".as_ptr());
    let text = |p: *const c_char| match p.is_null() {
        true => &b""[..],
        false => unsafe { core::ffi::CStr::from_ptr(p) }.to_bytes(),
    };
    let name = [text(chosen), b"/", text(prefix), b"XXXXXXXXXX\0"].concat();
    let copy = crate::malloc::malloc(name.len()).cast::<c_char>();
    if copy.is_null() {
        return copy;
    }
    unsafe { ptr::copy_nonoverlapping(name.as_ptr().cast(), copy, name.len()) };
    match unsafe { create_unique(copy, 0, vacant) } {
        Ok(_) => copy,
        Err(e) => {
            errno::set(e);
            unsafe { crate::malloc::free(copy.cast()) };
            ptr::null_mut()
        }
    }
}
