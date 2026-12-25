mod classify;
mod convert;
mod multibyte;
mod strings;
mod units;
mod width;

pub use classify::*;
pub use convert::*;
pub use multibyte::*;
pub use strings::*;
pub use units::*;
pub use width::*;

pub type WChar = u32;
pub type WInt = u32;

pub const WEOF: WInt = u32::MAX;
pub const MAX_CODE_POINT: u32 = 0x10ffff;

pub(crate) type Range = (u32, u32);

pub(crate) fn within(table: &[Range], c: u32) -> bool {
    let at = table.partition_point(|&(_, last)| last < c);
    table.get(at).is_some_and(|&(first, _)| first <= c)
}

pub(crate) fn is_scalar(c: u32) -> bool {
    c <= MAX_CODE_POINT && !(0xd800..0xe000).contains(&c)
}

pub(crate) unsafe fn length(text: *const WChar) -> usize {
    let mut n = 0;
    while unsafe { *text.add(n) } != 0 {
        n += 1;
    }
    n
}

pub(crate) unsafe fn slice<'a>(text: *const WChar) -> &'a [WChar] {
    unsafe { core::slice::from_raw_parts(text, length(text)) }
}
