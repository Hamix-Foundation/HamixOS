use core::ffi::{c_char, c_int};
use core::ptr;

use crate::errno::{self, EILSEQ, EINVAL, Errno};
use crate::locale;

use super::{WChar, WEOF, WInt, is_scalar};

pub const INCOMPLETE: usize = usize::MAX - 1;
pub const INVALID: usize = usize::MAX;

const BYTE_BASE: u32 = 0xdf00;

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct MbState {
    partial: u32,
    progress: u32,
}

impl MbState {
    pub(crate) const fn initial() -> Self {
        Self {
            partial: 0,
            progress: 0,
        }
    }

    pub(crate) fn hold(&mut self, unit: u32) {
        self.partial = unit;
    }

    pub(crate) fn take_held(&mut self, mark: u32) -> Option<u32> {
        if self.progress != 0 || self.partial & mark == 0 {
            return None;
        }
        Some(core::mem::take(&mut self.partial) & !mark)
    }

    pub(crate) fn is_initial(&self) -> bool {
        self.partial == 0 && self.progress == 0
    }

    fn remaining(&self) -> u32 {
        self.progress & 0xff
    }

    fn total(&self) -> u32 {
        self.progress >> 8
    }

    fn reset(&mut self) {
        *self = Self::default();
    }
}

static mut MBRTOWC_STATE: MbState = MbState {
    partial: 0,
    progress: 0,
};
static mut MBRLEN_STATE: MbState = MbState {
    partial: 0,
    progress: 0,
};
static mut MBSRTOWCS_STATE: MbState = MbState {
    partial: 0,
    progress: 0,
};
static mut WCSRTOMBS_STATE: MbState = MbState {
    partial: 0,
    progress: 0,
};
static mut WCRTOMB_STATE: MbState = MbState {
    partial: 0,
    progress: 0,
};

fn lead(b: u8) -> Option<(u32, u32)> {
    match b {
        0xc2..=0xdf => Some((u32::from(b & 0x1f), 1)),
        0xe0..=0xef => Some((u32::from(b & 0x0f), 2)),
        0xf0..=0xf4 => Some((u32::from(b & 0x07), 3)),
        _ => None,
    }
}

fn smallest(total: u32) -> u32 {
    match total {
        2 => 0x80,
        3 => 0x800,
        _ => 0x10000,
    }
}

fn continuation_fits(state: &MbState, b: u8) -> bool {
    if b & 0xc0 != 0x80 {
        return false;
    }
    let value = state.partial << 6 | u32::from(b & 0x3f);
    let left = state.remaining() - 1;
    let low = smallest(state.total()) >> (6 * left);
    let high = super::MAX_CODE_POINT >> (6 * left);
    let surrogate = state.total() == 3 && left == 1 && (0x360..0x380).contains(&value);
    (low..=high).contains(&value) && !surrogate
}

pub enum Decoded {
    Char(WChar, usize),
    Incomplete,
    Invalid,
}

pub fn decode(byte: impl Fn(usize) -> Option<u8>, state: &mut MbState) -> Decoded {
    if !locale::utf8() {
        return match byte(0) {
            None => Decoded::Incomplete,
            Some(b) if b < 0x80 => Decoded::Char(WChar::from(b), 1),
            Some(b) => Decoded::Char(BYTE_BASE | WChar::from(b), 1),
        };
    }
    let mut used = 0;
    if state.remaining() == 0 {
        let Some(b) = byte(0) else {
            return Decoded::Incomplete;
        };
        used = 1;
        if b < 0x80 {
            return Decoded::Char(WChar::from(b), 1);
        }
        let Some((value, rest)) = lead(b) else {
            return Decoded::Invalid;
        };
        state.partial = value;
        state.progress = (rest + 1) << 8 | rest;
    }
    while state.remaining() > 0 {
        let Some(b) = byte(used) else {
            return Decoded::Incomplete;
        };
        if !continuation_fits(state, b) {
            state.reset();
            return Decoded::Invalid;
        }
        state.partial = state.partial << 6 | u32::from(b & 0x3f);
        state.progress -= 1;
        used += 1;
    }
    let c = state.partial;
    state.reset();
    Decoded::Char(c, used)
}

pub fn encode(c: WChar, out: &mut [u8; 4]) -> Option<usize> {
    if !locale::utf8() {
        return match c {
            0..0x80 => {
                out[0] = c as u8;
                Some(1)
            }
            _ if c & !0xff == BYTE_BASE && c & 0x80 != 0 => {
                out[0] = c as u8;
                Some(1)
            }
            _ => None,
        };
    }
    if !is_scalar(c) {
        return None;
    }
    let ch = char::from_u32(c)?;
    Some(ch.encode_utf8(out).len())
}

fn ilseq() -> usize {
    errno::set(Errno(EILSEQ));
    INVALID
}

unsafe fn state_or<'a>(given: *mut MbState, fallback: *mut MbState) -> &'a mut MbState {
    match given.is_null() {
        true => unsafe { &mut *fallback },
        false => unsafe { &mut *given },
    }
}

fn reader(text: *const c_char, n: usize) -> impl Fn(usize) -> Option<u8> {
    move |i| (i < n).then(|| unsafe { text.cast::<u8>().add(i).read() })
}

pub(crate) unsafe fn decode_into(out: *mut WChar, text: *const c_char, n: usize, state: &mut MbState) -> usize {
    if text.is_null() {
        state.reset();
        return 0;
    }
    match decode(reader(text, n), state) {
        Decoded::Char(c, used) => {
            if !out.is_null() {
                unsafe { *out = c };
            }
            match c {
                0 => 0,
                _ => used,
            }
        }
        Decoded::Incomplete => INCOMPLETE,
        Decoded::Invalid => {
            state.reset();
            ilseq()
        }
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn mbrtowc(out: *mut WChar, text: *const c_char, n: usize, state: *mut MbState) -> usize {
    let state = unsafe { state_or(state, &raw mut MBRTOWC_STATE) };
    unsafe { decode_into(out, text, n, state) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn mbrlen(text: *const c_char, n: usize, state: *mut MbState) -> usize {
    let state = unsafe { state_or(state, &raw mut MBRLEN_STATE) };
    unsafe { decode_into(ptr::null_mut(), text, n, state) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn mbtowc(out: *mut WChar, text: *const c_char, n: usize) -> c_int {
    if text.is_null() {
        return 0;
    }
    let mut state = MbState::default();
    match unsafe { decode_into(out, text, n, &mut state) } {
        INVALID => -1,
        INCOMPLETE => {
            errno::set(Errno(EILSEQ));
            -1
        }
        used => used as c_int,
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn mblen(text: *const c_char, n: usize) -> c_int {
    unsafe { mbtowc(ptr::null_mut(), text, n) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn mbsinit(state: *const MbState) -> c_int {
    c_int::from(state.is_null() || unsafe { (*state).remaining() } == 0)
}

pub(crate) unsafe fn encode_into(out: *mut c_char, c: WChar, state: &mut MbState) -> usize {
    state.reset();
    let mut bytes = [0u8; 4];
    let Some(n) = encode(c, &mut bytes) else {
        return ilseq();
    };
    if !out.is_null() {
        unsafe { ptr::copy_nonoverlapping(bytes.as_ptr(), out.cast::<u8>(), n) };
    }
    n
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn wcrtomb(out: *mut c_char, c: WChar, state: *mut MbState) -> usize {
    let state = unsafe { state_or(state, &raw mut WCRTOMB_STATE) };
    match out.is_null() {
        true => {
            state.reset();
            1
        }
        false => unsafe { encode_into(out, c, state) },
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn wctomb(out: *mut c_char, c: WChar) -> c_int {
    if out.is_null() {
        return 0;
    }
    match unsafe { encode_into(out, c, &mut MbState::default()) } {
        INVALID => -1,
        n => n as c_int,
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn btowc(c: c_int) -> WInt {
    let Ok(b) = u8::try_from(c) else {
        return WEOF;
    };
    match decode(|i| (i == 0).then_some(b), &mut MbState::default()) {
        Decoded::Char(w, _) => w,
        _ => WEOF,
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn wctob(c: WInt) -> c_int {
    let mut bytes = [0u8; 4];
    match encode(c, &mut bytes) {
        Some(1) => c_int::from(bytes[0]),
        _ => crate::stdio::EOF,
    }
}

pub(crate) unsafe fn to_wide(
    out: *mut WChar,
    source: *mut *const c_char,
    bytes: usize,
    limit: usize,
    state: &mut MbState,
) -> usize {
    let mut text = unsafe { *source };
    let mut produced = 0;
    let mut left = bytes;
    while out.is_null() || produced < limit {
        let mut c = 0;
        let used = unsafe { decode_into(&mut c, text, left, state) };
        match used {
            INVALID => {
                if !out.is_null() {
                    unsafe { *source = text };
                }
                return INVALID;
            }
            INCOMPLETE => {
                if !out.is_null() {
                    unsafe { *source = text.add(left) };
                }
                return produced;
            }
            0 => {
                if !out.is_null() {
                    unsafe {
                        *out.add(produced) = 0;
                        *source = ptr::null();
                    }
                }
                return produced;
            }
            n => {
                if !out.is_null() {
                    unsafe { *out.add(produced) = c };
                }
                text = unsafe { text.add(n) };
                left -= n;
                produced += 1;
            }
        }
    }
    unsafe { *source = text };
    produced
}

pub(crate) unsafe fn to_narrow(
    out: *mut c_char,
    source: *mut *const WChar,
    wides: usize,
    limit: usize,
    state: &mut MbState,
) -> usize {
    let mut text = unsafe { *source };
    let mut produced = 0;
    for _ in 0..wides {
        let c = unsafe { *text };
        let mut bytes = [0u8; 4];
        let Some(n) = encode(c, &mut bytes) else {
            if !out.is_null() {
                unsafe { *source = text };
            }
            return ilseq();
        };
        if c == 0 {
            if !out.is_null() {
                if produced < limit {
                    unsafe {
                        *out.add(produced) = 0;
                        *source = ptr::null();
                    }
                } else {
                    unsafe { *source = text };
                }
            }
            state.reset();
            return produced;
        }
        if !out.is_null() {
            if produced + n > limit {
                unsafe { *source = text };
                return produced;
            }
            unsafe { ptr::copy_nonoverlapping(bytes.as_ptr(), out.add(produced).cast::<u8>(), n) };
        }
        produced += n;
        text = unsafe { text.add(1) };
    }
    if !out.is_null() {
        unsafe { *source = text };
    }
    produced
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn mbsnrtowcs(
    out: *mut WChar,
    source: *mut *const c_char,
    bytes: usize,
    limit: usize,
    state: *mut MbState,
) -> usize {
    let state = unsafe { state_or(state, &raw mut MBSRTOWCS_STATE) };
    unsafe { to_wide(out, source, bytes, limit, state) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn mbsrtowcs(
    out: *mut WChar,
    source: *mut *const c_char,
    limit: usize,
    state: *mut MbState,
) -> usize {
    unsafe { mbsnrtowcs(out, source, usize::MAX, limit, state) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn wcsnrtombs(
    out: *mut c_char,
    source: *mut *const WChar,
    wides: usize,
    limit: usize,
    state: *mut MbState,
) -> usize {
    let state = unsafe { state_or(state, &raw mut WCSRTOMBS_STATE) };
    unsafe { to_narrow(out, source, wides, limit, state) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn wcsrtombs(
    out: *mut c_char,
    source: *mut *const WChar,
    limit: usize,
    state: *mut MbState,
) -> usize {
    unsafe { wcsnrtombs(out, source, usize::MAX, limit, state) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn mbstowcs(out: *mut WChar, text: *const c_char, limit: usize) -> usize {
    if text.is_null() {
        errno::set(Errno(EINVAL));
        return INVALID;
    }
    let mut source = text;
    unsafe { to_wide(out, &mut source, usize::MAX, limit, &mut MbState::default()) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn wcstombs(out: *mut c_char, text: *const WChar, limit: usize) -> usize {
    if text.is_null() {
        errno::set(Errno(EINVAL));
        return INVALID;
    }
    let mut source = text;
    unsafe { to_narrow(out, &mut source, usize::MAX, limit, &mut MbState::default()) }
}
