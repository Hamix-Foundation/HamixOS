use core::ffi::{CStr, c_char, c_int};

use hxcrypt::{Bcrypt, COST_DEFAULT, COST_MIN, HASH_LEN, SALT_BYTES};

use crate::errno::{self, EACCES, EINVAL, ERANGE, Errno};

const BCRYPT_PREFIX: &[u8] = b"$2";
const BCRYPT_PREFERENCE: &[u8] = b"bcrypt";
const AUTOMATIC: &[u8] = b"a";
const TARGET_NS: u64 = 100_000_000;
const AUTOMATIC_COST_MAX: u8 = COST_DEFAULT + 2;

#[thread_local]
static mut RESULT: [u8; HASH_LEN + 1] = [0; HASH_LEN + 1];

fn bytes<'a>(text: *const c_char) -> Option<&'a [u8]> {
    (!text.is_null()).then(|| unsafe { CStr::from_ptr(text) }.to_bytes())
}

fn salt() -> [u8; SALT_BYTES] {
    let mut salt = [0u8; SALT_BYTES];
    hxrt::random::fill(&mut salt);
    salt
}

fn automatic_cost() -> u8 {
    let start = hxrt::time::monotonic_ns();
    let _ = hxcrypt::hash(b"calibration", COST_MIN, [0; SALT_BYTES]);
    let mut spent = hxrt::time::monotonic_ns().saturating_sub(start).max(1);
    let mut cost = COST_MIN;
    while cost < AUTOMATIC_COST_MAX && spent * 2 <= TARGET_NS {
        cost += 1;
        spent *= 2;
    }
    cost
}

fn cost_from(preference: Option<&[u8]>) -> Result<u8, Errno> {
    let Some(preference) = preference else {
        return Ok(COST_DEFAULT);
    };
    let (method, rounds) = match preference.iter().position(|&b| b == b',') {
        Some(at) => (&preference[..at], Some(&preference[at + 1..])),
        None => (preference, None),
    };
    if method != BCRYPT_PREFERENCE {
        return Err(Errno(EINVAL));
    }
    match rounds {
        None => Ok(COST_DEFAULT),
        Some(AUTOMATIC) => Ok(automatic_cost()),
        Some(n) => core::str::from_utf8(n)
            .ok()
            .and_then(|n| n.parse().ok())
            .ok_or(Errno(EINVAL)),
    }
}

fn copy_out(made: &Bcrypt, out: *mut c_char, size: usize) -> Result<(), Errno> {
    let text = made.as_bytes();
    if out.is_null() || size < text.len() + 1 {
        return Err(Errno(ERANGE));
    }
    let out = unsafe { core::slice::from_raw_parts_mut(out.cast::<u8>(), size) };
    out[..text.len()].copy_from_slice(text);
    out[text.len()] = 0;
    Ok(())
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn crypt(key: *const c_char, setting: *const c_char) -> *mut c_char {
    let (Some(key), Some(setting)) = (bytes(key), bytes(setting)) else {
        errno::set(Errno(EINVAL));
        return core::ptr::null_mut();
    };
    match setting
        .starts_with(BCRYPT_PREFIX)
        .then(|| hxcrypt::rehash(key, setting))
    {
        Some(Ok(made)) => {
            let result = (&raw mut RESULT).cast::<u8>();
            unsafe {
                core::ptr::copy_nonoverlapping(made.as_bytes().as_ptr(), result, HASH_LEN);
                result.add(HASH_LEN).write(0);
            }
            result.cast()
        }
        _ => {
            errno::set(Errno(EINVAL));
            core::ptr::null_mut()
        }
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn crypt_checkpass(pass: *const c_char, goodhash: *const c_char) -> c_int {
    let Some(pass) = bytes(pass) else {
        return errno::status(Err(Errno(EACCES)));
    };
    let Some(good) = bytes(goodhash) else {
        let _ = core::hint::black_box(hxcrypt::hash(pass, COST_DEFAULT, salt()));
        return errno::status(Err(Errno(EACCES)));
    };
    let matched = match good.is_empty() {
        true => pass.is_empty(),
        false => good.starts_with(BCRYPT_PREFIX) && hxcrypt::check(pass, good) == Ok(true),
    };
    errno::status(if matched { Ok(0) } else { Err(Errno(EACCES)) })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn crypt_newhash(
    pass: *const c_char,
    pref: *const c_char,
    hash: *mut c_char,
    hashsize: usize,
) -> c_int {
    let Some(pass) = bytes(pass) else {
        return errno::status(Err(Errno(EINVAL)));
    };
    let made = cost_from(bytes(pref))
        .and_then(|cost| hxcrypt::hash(pass, cost, salt()).map_err(|_| Errno(EINVAL)))
        .and_then(|made| copy_out(&made, hash, hashsize));
    errno::status(made.map(|()| 0))
}
