use alloc::boxed::Box;
use alloc::ffi::CString;
use alloc::vec::Vec;
use core::ffi::{CStr, c_char, c_int};

use crate::errno::{self, EBADF, EINVAL, ENOENT, ENOMSG, Errno};
use crate::locale::LC_MESSAGES;

const NL_CAT_LOCALE: c_int = 1;
const MAGIC: u32 = 0xff88_ff89;
const HEADER_BYTES: usize = 20;
const RECORD_BYTES: usize = 12;
const INVALID: usize = usize::MAX;
const DEFAULT_PATH: &[u8] =
    b"/usr/share/nls/%L/%N.cat:/usr/share/nls/%N/%L:/usr/local/share/nls/%L/%N.cat:/usr/local/share/nls/%N/%L";

pub struct Catalog {
    data: Vec<u8>,
    sets: usize,
    messages: usize,
    texts: usize,
}

impl Catalog {
    fn parse(data: Vec<u8>) -> Option<Self> {
        let mut catalog = Self {
            data,
            sets: 0,
            messages: 0,
            texts: 0,
        };
        if catalog.word(0)? != MAGIC as usize || catalog.word(8)?.checked_add(HEADER_BYTES)? > catalog.data.len() {
            return None;
        }
        catalog.sets = catalog.word(4)?;
        catalog.messages = HEADER_BYTES + catalog.word(12)?;
        catalog.texts = HEADER_BYTES + catalog.word(16)?;
        Some(catalog)
    }

    fn word(&self, at: usize) -> Option<usize> {
        let bytes = self.data.get(at..at.checked_add(4)?)?;
        Some(u32::from_be_bytes(bytes.try_into().ok()?) as usize)
    }

    fn record(&self, table: usize, first: usize, count: usize, number: usize) -> Option<(usize, usize)> {
        let (mut low, mut high) = (first, first.checked_add(count)?);
        while low < high {
            let middle = low + (high - low) / 2;
            let at = middle.checked_mul(RECORD_BYTES)?.checked_add(table)?;
            match self.word(at)?.cmp(&number) {
                core::cmp::Ordering::Less => low = middle + 1,
                core::cmp::Ordering::Greater => high = middle,
                core::cmp::Ordering::Equal => return Some((self.word(at + 4)?, self.word(at + 8)?)),
            }
        }
        None
    }

    fn message(&self, set: c_int, number: c_int) -> Option<&CStr> {
        let (set, number) = (usize::try_from(set).ok()?, usize::try_from(number).ok()?);
        let (count, first) = self.record(HEADER_BYTES, 0, self.sets, set)?;
        let (_, offset) = self.record(self.messages, first, count, number)?;
        let text = self.data.get(self.texts.checked_add(offset)?..)?;
        CStr::from_bytes_until_nul(text).ok()
    }
}

fn expand(template: &[u8], name: &[u8], locale: &[u8]) -> Vec<u8> {
    let (body, modifier) = locale.split_at(locale.iter().position(|&b| b == b'@').unwrap_or(locale.len()));
    let mut parts = body.splitn(2, |&b| b == b'.');
    let place = parts.next().unwrap_or_default();
    let codeset = parts.next().unwrap_or_default();
    let mut place = place.splitn(2, |&b| b == b'_');
    let language = place.next().unwrap_or_default();
    let territory = place.next().unwrap_or_default();
    let mut path = Vec::new();
    let mut bytes = template.iter();
    while let Some(&byte) = bytes.next() {
        if byte != b'%' {
            path.push(byte);
            continue;
        }
        match bytes.next() {
            Some(b'N') => path.extend_from_slice(name),
            Some(b'L') => path.extend_from_slice(&locale[..locale.len() - modifier.len()]),
            Some(b'l') => path.extend_from_slice(language),
            Some(b't') => path.extend_from_slice(territory),
            Some(b'c') => path.extend_from_slice(codeset),
            Some(&other) => path.push(other),
            None => {}
        }
    }
    path
}

fn read(path: &[u8]) -> Result<Catalog, Errno> {
    let path = CString::new(path).map_err(|_| Errno(EINVAL))?;
    Catalog::parse(crate::accounts::read_file(&path)?).ok_or(Errno(EINVAL))
}

fn open(name: &[u8], flag: c_int) -> Result<Catalog, Errno> {
    if name.is_empty() {
        return Err(Errno(ENOENT));
    }
    if name.contains(&b'/') {
        return read(name);
    }
    let locale = match flag {
        NL_CAT_LOCALE => crate::locale::category_locale(LC_MESSAGES),
        _ => crate::env::value(b"LANG").map(<[u8]>::to_vec),
    }
    .filter(|l| !l.contains(&b'/'))
    .unwrap_or_else(|| b"C".to_vec());
    let path = match crate::cred::issetugid() {
        0 => crate::env::value(b"NLSPATH").unwrap_or(DEFAULT_PATH),
        _ => DEFAULT_PATH,
    };
    path.split(|&b| b == b':')
        .map(|template| match template.is_empty() {
            true => name.to_vec(),
            false => expand(template, name, &locale),
        })
        .find_map(|path| read(&path).ok())
        .ok_or(Errno(ENOENT))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn catopen(name: *const c_char, flag: c_int) -> *mut Catalog {
    match crate::path::c_bytes(name).and_then(|name| open(name, flag)) {
        Ok(catalog) => Box::into_raw(Box::new(catalog)),
        Err(e) => {
            errno::set(e);
            INVALID as *mut Catalog
        }
    }
}

fn valid(catalog: *mut Catalog) -> bool {
    !catalog.is_null() && catalog as usize != INVALID
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn catgets(
    catalog: *mut Catalog,
    set: c_int,
    number: c_int,
    fallback: *const c_char,
) -> *mut c_char {
    if !valid(catalog) {
        errno::set(Errno(EBADF));
        return fallback.cast_mut();
    }
    match unsafe { &*catalog }.message(set, number) {
        Some(text) => text.as_ptr().cast_mut(),
        None => {
            errno::set(Errno(ENOMSG));
            fallback.cast_mut()
        }
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn catclose(catalog: *mut Catalog) -> c_int {
    if !valid(catalog) {
        return errno::status(Err(Errno(EBADF)));
    }
    drop(unsafe { Box::from_raw(catalog) });
    0
}
