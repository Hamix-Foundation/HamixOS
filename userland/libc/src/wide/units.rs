use core::ffi::c_char;

use super::{MbState, WChar, is_scalar, mbrtowc, wcrtomb};
use crate::errno::{self, EILSEQ, Errno};

const INVALID: usize = usize::MAX;
const FROM_STATE: usize = usize::MAX - 2;
const INCOMPLETE: usize = usize::MAX - 1;
const HIGH_FIRST: u32 = 0xd800;
const LOW_FIRST: u32 = 0xdc00;
const LOW_LAST: u32 = 0xdfff;
const SUPPLEMENTARY: u32 = 0x1_0000;
const HELD: u32 = 1 << 31;
const MAX_UTF8_BYTES: usize = 4;
const HELD_COUNT_SHIFT: u32 = 24;
const CONTINUATION: u8 = 0x80;
const CONTINUATION_BITS: u32 = 6;

static mut BYTES_FROM: MbState = MbState::initial();
static mut BYTES_TO: MbState = MbState::initial();
static mut FROM_UTF8: MbState = MbState::initial();
static mut TO_UTF8: MbState = MbState::initial();
static mut FROM_UTF8_WIDE: MbState = MbState::initial();
static mut TO_UTF8_WIDE: MbState = MbState::initial();

fn chosen<'a>(state: *mut MbState, own: *mut MbState) -> &'a mut MbState {
    unsafe { &mut *if state.is_null() { own } else { state } }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn mbrtoc16(out: *mut u16, text: *const c_char, n: usize, state: *mut MbState) -> usize {
    let state = chosen(state, &raw mut FROM_UTF8);
    if let Some(low) = state.take_held(HELD) {
        if !out.is_null() {
            unsafe { out.write(low as u16) };
        }
        return FROM_STATE;
    }
    let mut c: WChar = 0;
    let used = unsafe { mbrtowc(&raw mut c, text, n, state) };
    if used >= FROM_STATE {
        return used;
    }
    let unit = match c.checked_sub(SUPPLEMENTARY) {
        None => c,
        Some(offset) => {
            state.hold(HELD | LOW_FIRST | (offset & 0x3ff));
            HIGH_FIRST | (offset >> 10)
        }
    };
    if !out.is_null() && !text.is_null() {
        unsafe { out.write(unit as u16) };
    }
    used
}

fn combine(state: &mut MbState, unit: u32) -> Option<Option<u32>> {
    match (state.take_held(HELD), unit) {
        (Some(high), LOW_FIRST..=LOW_LAST) => {
            Some(Some(SUPPLEMENTARY + ((high - HIGH_FIRST) << 10) + (unit - LOW_FIRST)))
        }
        (Some(_), _) => None,
        (None, HIGH_FIRST..LOW_FIRST) => {
            state.hold(HELD | unit);
            Some(None)
        }
        (None, _) => Some(Some(unit)),
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn c16rtomb(out: *mut c_char, unit: u16, state: *mut MbState) -> usize {
    let state = chosen(state, &raw mut TO_UTF8);
    if out.is_null() {
        *state = MbState::initial();
        return 1;
    }
    match combine(state, u32::from(unit)) {
        Some(Some(c)) => unsafe { wcrtomb(out, c, state) },
        Some(None) => 0,
        None => {
            errno::set(Errno(EILSEQ));
            INVALID
        }
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn mbrtoc32(out: *mut u32, text: *const c_char, n: usize, state: *mut MbState) -> usize {
    unsafe { mbrtowc(out, text, n, chosen(state, &raw mut FROM_UTF8_WIDE)) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn c32rtomb(out: *mut c_char, c: u32, state: *mut MbState) -> usize {
    if !out.is_null() && !is_scalar(c) {
        errno::set(Errno(EILSEQ));
        return INVALID;
    }
    unsafe { wcrtomb(out, c, chosen(state, &raw mut TO_UTF8_WIDE)) }
}

fn hold_bytes(state: &mut MbState, rest: &[u8]) {
    if rest.is_empty() {
        return;
    }
    let bits = rest.iter().fold(0, |bits, byte| {
        bits << CONTINUATION_BITS | u32::from(byte & !CONTINUATION)
    });
    state.hold(HELD | (rest.len() as u32) << HELD_COUNT_SHIFT | bits);
}

fn next_held_byte(state: &mut MbState) -> Option<u8> {
    let held = state.take_held(HELD)?;
    let left = (held >> HELD_COUNT_SHIFT) - 1;
    let shift = left * CONTINUATION_BITS;
    let bits = held & ((1 << HELD_COUNT_SHIFT) - 1);
    if left > 0 {
        state.hold(HELD | left << HELD_COUNT_SHIFT | bits & ((1 << shift) - 1));
    }
    Some(CONTINUATION | (bits >> shift) as u8)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn mbrtoc8(out: *mut u8, text: *const c_char, n: usize, state: *mut MbState) -> usize {
    let state = chosen(state, &raw mut BYTES_FROM);
    if let Some(byte) = next_held_byte(state) {
        if !out.is_null() {
            unsafe { out.write(byte) };
        }
        return FROM_STATE;
    }
    let mut c: WChar = 0;
    let used = unsafe { mbrtowc(&raw mut c, text, n, state) };
    if used >= FROM_STATE || text.is_null() {
        return used;
    }
    let mut encoded = [0; MAX_UTF8_BYTES];
    let Some(encoded) = char::from_u32(c).map(|c| c.encode_utf8(&mut encoded).as_bytes()) else {
        errno::set(Errno(EILSEQ));
        return INVALID;
    };
    hold_bytes(state, &encoded[1..]);
    if !out.is_null() {
        unsafe { out.write(encoded[0]) };
    }
    used
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn c8rtomb(out: *mut c_char, unit: u8, state: *mut MbState) -> usize {
    let state = chosen(state, &raw mut BYTES_TO);
    if out.is_null() {
        *state = MbState::initial();
        return 1;
    }
    if unit == 0 && !state.is_initial() {
        errno::set(Errno(EILSEQ));
        return INVALID;
    }
    let mut c: WChar = 0;
    match unsafe { mbrtowc(&raw mut c, (&raw const unit).cast(), 1, state) } {
        INVALID => INVALID,
        INCOMPLETE => 0,
        _ => unsafe { wcrtomb(out, c, state) },
    }
}
