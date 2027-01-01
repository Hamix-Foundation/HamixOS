use alloc::boxed::Box;
use alloc::vec::Vec;
use core::ffi::{c_char, c_int};
use core::ptr;

use crate::errno::{self, EINVAL, Errno};
use crate::path::c_bytes;
use crate::spin::Spin;

#[unsafe(no_mangle)]
pub static mut environ: *const *mut c_char = EMPTY.0.as_ptr();

const LOADER_PREFIX: &[u8] = b"LD_";

struct Empty([*mut c_char; 1]);

unsafe impl Sync for Empty {}

static EMPTY: Empty = Empty([ptr::null_mut()]);

struct Entry {
    text: *mut c_char,
    _storage: Option<Box<[u8]>>,
}

struct Table {
    entries: Vec<Entry>,
    pointers: Vec<*mut c_char>,
}

unsafe impl Send for Table {}

static STORE: Spin<Table> = Spin::new(Table {
    entries: Vec::new(),
    pointers: Vec::new(),
});

fn owned(bytes: &[u8]) -> Entry {
    let mut text: Box<[u8]> = bytes.iter().copied().chain([0]).collect();
    Entry {
        text: text.as_mut_ptr().cast(),
        _storage: Some(text),
    }
}

pub(crate) fn entries(envp: *const *mut c_char) -> impl Iterator<Item = *mut c_char> {
    let mut at = envp;
    core::iter::from_fn(move || {
        if at.is_null() {
            return None;
        }
        let entry = unsafe { at.read() };
        if entry.is_null() {
            return None;
        }
        at = unsafe { at.add(1) };
        Some(entry)
    })
}

pub(crate) fn current() -> *const *mut c_char {
    unsafe { ptr::addr_of!(environ).read() }
}

impl Table {
    fn publish(&mut self) {
        self.pointers = self.entries.iter().map(|e| e.text).chain([ptr::null_mut()]).collect();
        unsafe { ptr::addr_of_mut!(environ).write(self.pointers.as_ptr()) };
    }

    fn adopt_replaced(&mut self) {
        if current() == self.pointers.as_ptr() {
            return;
        }
        let adopted: Vec<Entry> = entries(current())
            .map(|text| match self.entries.iter().position(|e| e.text == text) {
                Some(at) => self.entries.swap_remove(at),
                None => Entry { text, _storage: None },
            })
            .collect();
        self.entries = adopted;
    }

    fn remove(&mut self, name: &[u8]) {
        self.entries.retain(|e| key_of(e.text) != Some(name));
    }
}

fn key_of<'a>(text: *const c_char) -> Option<&'a [u8]> {
    let bytes = c_bytes(text).ok()?;
    let at = bytes.iter().position(|&b| b == b'=')?;
    Some(&bytes[..at])
}

fn valid_name(name: &[u8]) -> bool {
    !name.is_empty() && !name.contains(&b'=')
}

fn steers_loader(entry: &[u8]) -> bool {
    entry.starts_with(LOADER_PREFIX)
}

pub fn init() {
    let drops_loader = hxrt::environment().any(steers_loader) && crate::cred::issetugid() != 0;
    let collected: Vec<Entry> = hxrt::environment()
        .filter(|e| e.contains(&b'=') && !(drops_loader && steers_loader(e)))
        .map(owned)
        .collect();
    STORE.with(|t| {
        t.entries = collected;
        t.publish();
    });
}

pub fn lookup(name: &[u8]) -> Option<*mut c_char> {
    entries(current()).find_map(|text| {
        let bytes = c_bytes(text).ok()?;
        let value = bytes.strip_prefix(name)?.strip_prefix(b"=")?;
        Some(value.as_ptr().cast_mut().cast())
    })
}

pub fn value(name: &[u8]) -> Option<&'static [u8]> {
    lookup(name).and_then(|p| c_bytes(p).ok())
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn getenv(name: *const c_char) -> *mut c_char {
    c_bytes(name)
        .ok()
        .filter(|n| valid_name(n))
        .and_then(lookup)
        .unwrap_or(ptr::null_mut())
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn secure_getenv(name: *const c_char) -> *mut c_char {
    match crate::cred::issetugid() {
        0 => unsafe { getenv(name) },
        _ => ptr::null_mut(),
    }
}

fn set(name: &[u8], value: &[u8], overwrite: bool) -> Result<(), Errno> {
    if !valid_name(name) {
        return Err(Errno(EINVAL));
    }
    STORE.with(|t| {
        t.adopt_replaced();
        if !overwrite && t.entries.iter().any(|e| key_of(e.text) == Some(name)) {
            return;
        }
        t.remove(name);
        let text: Vec<u8> = name.iter().chain(b"=").chain(value).copied().collect();
        t.entries.push(owned(&text));
        t.publish();
    });
    Ok(())
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn setenv(name: *const c_char, value: *const c_char, overwrite: c_int) -> c_int {
    let set = c_bytes(name).and_then(|n| set(n, c_bytes(value)?, overwrite != 0));
    errno::status(set.map(|()| 0))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn unsetenv(name: *const c_char) -> c_int {
    let removed = c_bytes(name).and_then(|n| match valid_name(n) {
        true => {
            STORE.with(|t| {
                t.adopt_replaced();
                t.remove(n);
                t.publish();
            });
            Ok(0)
        }
        false => Err(Errno(EINVAL)),
    });
    errno::status(removed)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn putenv(text: *mut c_char) -> c_int {
    let put = c_bytes(text).and_then(|bytes| match bytes.iter().position(|&b| b == b'=') {
        Some(at) if at > 0 => {
            let name = &bytes[..at];
            STORE.with(|t| {
                t.adopt_replaced();
                t.remove(name);
                t.entries.push(Entry { text, _storage: None });
                t.publish();
            });
            Ok(0)
        }
        _ => Err(Errno(EINVAL)),
    });
    errno::status(put)
}

#[unsafe(no_mangle)]
pub extern "C" fn clearenv() -> c_int {
    STORE.with(|t| {
        t.entries.clear();
        t.publish();
    });
    0
}

pub(crate) fn is_quiet() -> bool {
    STORE.is_free()
}
