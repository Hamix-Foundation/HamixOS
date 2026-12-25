use core::ffi::{CStr, c_char, c_int};

use super::{Range, WEOF, WInt, is_scalar, within};

const LETTERS: &[Range] = &[
    (0x41, 0x5a),
    (0x61, 0x7a),
    (0xaa, 0xaa),
    (0xb5, 0xb5),
    (0xba, 0xba),
    (0xc0, 0xd6),
    (0xd8, 0xf6),
    (0xf8, 0x2c1),
    (0x2c6, 0x2d1),
    (0x2e0, 0x2e4),
    (0x2ec, 0x2ec),
    (0x2ee, 0x2ee),
    (0x370, 0x374),
    (0x376, 0x377),
    (0x37a, 0x37d),
    (0x37f, 0x37f),
    (0x386, 0x386),
    (0x388, 0x38a),
    (0x38c, 0x38c),
    (0x38e, 0x3a1),
    (0x3a3, 0x3f5),
    (0x3f7, 0x481),
    (0x48a, 0x52f),
    (0x531, 0x556),
    (0x559, 0x559),
    (0x560, 0x588),
    (0x5d0, 0x5ea),
    (0x5ef, 0x5f2),
    (0x620, 0x64a),
    (0x66e, 0x66f),
    (0x671, 0x6d3),
    (0x6d5, 0x6d5),
    (0x6e5, 0x6e6),
    (0x6ee, 0x6ef),
    (0x6fa, 0x6fc),
    (0x6ff, 0x6ff),
    (0x710, 0x710),
    (0x712, 0x72f),
    (0x74d, 0x7a5),
    (0x7b1, 0x7b1),
    (0x904, 0x939),
    (0x93d, 0x93d),
    (0x950, 0x950),
    (0x958, 0x961),
    (0x971, 0x980),
    (0xe01, 0xe30),
    (0xe32, 0xe33),
    (0xe40, 0xe46),
    (0x10a0, 0x10c5),
    (0x10d0, 0x10fa),
    (0x10fc, 0x1248),
    (0x1e00, 0x1f15),
    (0x1f18, 0x1f1d),
    (0x1f20, 0x1f45),
    (0x1f48, 0x1f4d),
    (0x1f50, 0x1f57),
    (0x1f59, 0x1f59),
    (0x1f5b, 0x1f5b),
    (0x1f5d, 0x1f5d),
    (0x1f5f, 0x1f7d),
    (0x1f80, 0x1fb4),
    (0x1fb6, 0x1fbc),
    (0x1fbe, 0x1fbe),
    (0x1fc2, 0x1fc4),
    (0x1fc6, 0x1fcc),
    (0x1fd0, 0x1fd3),
    (0x1fd6, 0x1fdb),
    (0x1fe0, 0x1fec),
    (0x1ff2, 0x1ff4),
    (0x1ff6, 0x1ffc),
    (0x2c00, 0x2ce4),
    (0x3041, 0x3096),
    (0x30a1, 0x30fa),
    (0x3105, 0x312f),
    (0x3131, 0x318e),
    (0x3400, 0x4dbf),
    (0x4e00, 0x9fff),
    (0xa000, 0xa48c),
    (0xac00, 0xd7a3),
    (0xf900, 0xfa6d),
    (0xff21, 0xff3a),
    (0xff41, 0xff5a),
    (0xff66, 0xffbe),
    (0x20000, 0x2a6df),
    (0x2a700, 0x2ebe0),
    (0x30000, 0x3134a),
];

const SPACES: &[Range] = &[
    (0x9, 0xd),
    (0x20, 0x20),
    (0x85, 0x85),
    (0x1680, 0x1680),
    (0x2000, 0x2006),
    (0x2008, 0x200a),
    (0x2028, 0x2029),
    (0x205f, 0x205f),
    (0x3000, 0x3000),
];

const CONTROLS: &[Range] = &[(0, 0x1f), (0x7f, 0x9f), (0x2028, 0x2029), (0xfff9, 0xfffb)];

const SHIFTED: &[(u32, u32, u32)] = &[
    (0x41, 0x5a, 0x20),
    (0xc0, 0xd6, 0x20),
    (0xd8, 0xde, 0x20),
    (0x388, 0x38a, 0x25),
    (0x38e, 0x38f, 0x3f),
    (0x391, 0x3a1, 0x20),
    (0x3a3, 0x3ab, 0x20),
    (0x400, 0x40f, 0x50),
    (0x410, 0x42f, 0x20),
    (0x531, 0x556, 0x30),
    (0xff21, 0xff3a, 0x20),
];

const ALTERNATING: &[Range] = &[
    (0x100, 0x12f),
    (0x132, 0x137),
    (0x139, 0x148),
    (0x14a, 0x177),
    (0x179, 0x17e),
    (0x460, 0x481),
    (0x48a, 0x4bf),
    (0x4c1, 0x4ce),
    (0x4d0, 0x52f),
    (0x1e00, 0x1e95),
    (0x1ea0, 0x1eff),
];

const PAIRS: &[(u32, u32)] = &[(0x178, 0xff), (0x386, 0x3ac), (0x38c, 0x3cc), (0x4c0, 0x4cf)];
const ONLY_LOWER: &[(u32, u32)] = &[(0x130, 0x69)];
const ONLY_UPPER: &[(u32, u32)] = &[(0xb5, 0x39c), (0x131, 0x49), (0x17f, 0x53), (0x3c2, 0x3a3)];

fn lower_of(c: u32) -> Option<u32> {
    let shifted = SHIFTED
        .iter()
        .find(|&&(first, last, _)| (first..=last).contains(&c))
        .map(|&(_, _, delta)| c + delta);
    let alternating = || {
        ALTERNATING
            .iter()
            .find(|&&(first, last)| (first..=last).contains(&c) && (c - first).is_multiple_of(2))
            .map(|_| c + 1)
    };
    let single = || {
        PAIRS
            .iter()
            .chain(ONLY_LOWER)
            .find(|&&(upper, _)| upper == c)
            .map(|&(_, lower)| lower)
    };
    shifted.or_else(alternating).or_else(single)
}

fn upper_of(c: u32) -> Option<u32> {
    let shifted = SHIFTED
        .iter()
        .find(|&&(first, last, delta)| (first + delta..=last + delta).contains(&c))
        .map(|&(_, _, delta)| c - delta);
    let alternating = || {
        ALTERNATING
            .iter()
            .find(|&&(first, last)| (first..=last).contains(&c) && !(c - first).is_multiple_of(2))
            .map(|_| c - 1)
    };
    let single = || {
        PAIRS
            .iter()
            .map(|&(upper, lower)| (lower, upper))
            .chain(ONLY_UPPER.iter().copied())
            .find(|&(lower, _)| lower == c)
            .map(|(_, upper)| upper)
    };
    shifted.or_else(alternating).or_else(single)
}

#[unsafe(no_mangle)]
pub extern "C" fn towlower(c: WInt) -> WInt {
    lower_of(c).unwrap_or(c)
}

#[unsafe(no_mangle)]
pub extern "C" fn towupper(c: WInt) -> WInt {
    upper_of(c).unwrap_or(c)
}

fn flag(b: bool) -> c_int {
    c_int::from(b)
}

fn alpha(c: u32) -> bool {
    within(LETTERS, c)
}

fn digit(c: u32) -> bool {
    (0x30..=0x39).contains(&c)
}

fn space(c: u32) -> bool {
    within(SPACES, c)
}

fn control(c: u32) -> bool {
    within(CONTROLS, c)
}

fn printable(c: u32) -> bool {
    is_scalar(c) && !control(c) && c & 0xfffe != 0xfffe
}

fn graphic(c: u32) -> bool {
    printable(c) && !space(c)
}

#[unsafe(no_mangle)]
pub extern "C" fn iswalpha(c: WInt) -> c_int {
    flag(alpha(c))
}

#[unsafe(no_mangle)]
pub extern "C" fn iswdigit(c: WInt) -> c_int {
    flag(digit(c))
}

#[unsafe(no_mangle)]
pub extern "C" fn iswalnum(c: WInt) -> c_int {
    flag(alpha(c) || digit(c))
}

#[unsafe(no_mangle)]
pub extern "C" fn iswxdigit(c: WInt) -> c_int {
    flag(digit(c) || (0x41..=0x46).contains(&(c & !0x20)))
}

#[unsafe(no_mangle)]
pub extern "C" fn iswspace(c: WInt) -> c_int {
    flag(space(c))
}

#[unsafe(no_mangle)]
pub extern "C" fn iswblank(c: WInt) -> c_int {
    flag(c == 0x20 || c == 0x9 || (space(c) && !control(c) && c != 0x85 && c > 0x20))
}

#[unsafe(no_mangle)]
pub extern "C" fn iswcntrl(c: WInt) -> c_int {
    flag(control(c))
}

#[unsafe(no_mangle)]
pub extern "C" fn iswprint(c: WInt) -> c_int {
    flag(printable(c))
}

#[unsafe(no_mangle)]
pub extern "C" fn iswgraph(c: WInt) -> c_int {
    flag(graphic(c))
}

#[unsafe(no_mangle)]
pub extern "C" fn iswpunct(c: WInt) -> c_int {
    flag(graphic(c) && !alpha(c) && !digit(c))
}

#[unsafe(no_mangle)]
pub extern "C" fn iswupper(c: WInt) -> c_int {
    flag(lower_of(c).is_some())
}

#[unsafe(no_mangle)]
pub extern "C" fn iswlower(c: WInt) -> c_int {
    flag(upper_of(c).is_some())
}

pub type WCType = core::ffi::c_ulong;
pub type WCTrans = core::ffi::c_ulong;

const CLASSES: [(&CStr, extern "C" fn(WInt) -> c_int); 12] = [
    (c"alnum", iswalnum),
    (c"alpha", iswalpha),
    (c"blank", iswblank),
    (c"cntrl", iswcntrl),
    (c"digit", iswdigit),
    (c"graph", iswgraph),
    (c"lower", iswlower),
    (c"print", iswprint),
    (c"punct", iswpunct),
    (c"space", iswspace),
    (c"upper", iswupper),
    (c"xdigit", iswxdigit),
];

const MAPPINGS: [(&CStr, extern "C" fn(WInt) -> WInt); 2] = [(c"tolower", towlower), (c"toupper", towupper)];

unsafe fn find<T>(table: &[(&CStr, T)], name: *const c_char) -> core::ffi::c_ulong {
    if name.is_null() {
        return 0;
    }
    let name = unsafe { CStr::from_ptr(name) };
    table
        .iter()
        .position(|(n, _)| *n == name)
        .map_or(0, |i| i as core::ffi::c_ulong + 1)
}

fn entry<T: Copy>(table: &[(&CStr, T)], handle: core::ffi::c_ulong) -> Option<T> {
    let index = usize::try_from(handle).ok()?.checked_sub(1)?;
    table.get(index).map(|&(_, f)| f)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn wctype(name: *const c_char) -> WCType {
    unsafe { find(&CLASSES, name) }
}

#[unsafe(no_mangle)]
pub extern "C" fn iswctype(c: WInt, class: WCType) -> c_int {
    entry(&CLASSES, class).map_or(0, |f| f(c))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn wctrans(name: *const c_char) -> WCTrans {
    unsafe { find(&MAPPINGS, name) }
}

#[unsafe(no_mangle)]
pub extern "C" fn towctrans(c: WInt, mapping: WCTrans) -> WInt {
    match c {
        WEOF => WEOF,
        _ => entry(&MAPPINGS, mapping).map_or(c, |f| f(c)),
    }
}
