use core::cmp::Ordering;

use crate::chunk::Chunk;

const PAGE_SIZE: usize = 4096;

struct Aligned<C> {
    base: *const u8,
    mask: u64,
    chunk: C,
}

#[inline(always)]
unsafe fn aligned_start<C: Chunk>(from: *const u8) -> Aligned<C> {
    let lead = from as usize % C::BYTES;
    let base = unsafe { from.sub(lead) };
    Aligned {
        base,
        mask: C::from_byte(lead),
        chunk: unsafe { C::load(base) },
    }
}

#[inline(always)]
pub unsafe fn text_length<C: Chunk>(text: *const u8) -> usize {
    let zero = C::splat(0);
    let Aligned { mut base, mask, chunk } = unsafe { aligned_start::<C>(text) };
    let mut found = chunk.matches(zero) & mask;
    while found == 0 {
        base = unsafe { base.add(C::BYTES) };
        found = unsafe { C::load(base) }.matches(zero);
    }
    base as usize + C::first(found) - text as usize
}

#[inline(always)]
pub unsafe fn find_byte_or_end<C: Chunk>(text: *const u8, wanted: u8) -> *const u8 {
    let (zero, target) = (C::splat(0), C::splat(wanted));
    let Aligned {
        mut base,
        mask,
        mut chunk,
    } = unsafe { aligned_start::<C>(text) };
    let mut found = (chunk.matches(zero) | chunk.matches(target)) & mask;
    while found == 0 {
        base = unsafe { base.add(C::BYTES) };
        chunk = unsafe { C::load(base) };
        found = chunk.matches(zero) | chunk.matches(target);
    }
    unsafe { base.add(C::first(found)) }
}

#[inline(always)]
pub unsafe fn find_byte<C: Chunk>(bytes: *const u8, wanted: u8, count: usize) -> Option<usize> {
    if count == 0 {
        return None;
    }
    let target = C::splat(wanted);
    let end = (bytes as usize).saturating_add(count);
    let Aligned { mut base, mask, chunk } = unsafe { aligned_start::<C>(bytes) };
    let mut found = chunk.matches(target) & mask;
    loop {
        if found != 0 {
            let at = base as usize + C::first(found);
            return (at < end).then(|| at - bytes as usize);
        }
        if end - base as usize <= C::BYTES {
            return None;
        }
        base = unsafe { base.add(C::BYTES) };
        found = unsafe { C::load(base) }.matches(target);
    }
}

#[inline(always)]
pub unsafe fn find_last_byte<C: Chunk>(bytes: *const u8, wanted: u8, count: usize) -> Option<usize> {
    let target = C::splat(wanted);
    let mut left = count;
    while left > 0 && !(bytes as usize + left).is_multiple_of(C::BYTES) {
        left -= 1;
        if unsafe { *bytes.add(left) } == wanted {
            return Some(left);
        }
    }
    while left >= C::BYTES {
        left -= C::BYTES;
        let found = unsafe { C::load(bytes.add(left)) }.matches(target);
        if found != 0 {
            return Some(left + C::last(found));
        }
    }
    (0..left).rev().find(|&at| unsafe { *bytes.add(at) } == wanted)
}

#[inline(always)]
fn readable<C: Chunk>(at: *const u8) -> bool {
    match C::CHEAP_UNALIGNED {
        true => at as usize % PAGE_SIZE <= PAGE_SIZE - C::BYTES,
        false => (at as usize).is_multiple_of(C::BYTES),
    }
}

#[inline(always)]
pub unsafe fn compare_text<C: Chunk>(a: *const u8, b: *const u8, limit: usize) -> Ordering {
    let zero = C::splat(0);
    let mut at = 0;
    while at < limit {
        let (x, y) = (a.wrapping_add(at), b.wrapping_add(at));
        if limit - at >= C::BYTES && readable::<C>(x) && readable::<C>(y) {
            let (left, right) = unsafe { (C::load(x), C::load(y)) };
            let stop = !left.matches(right) & C::FULL_MASK | left.matches(zero);
            if stop == 0 {
                at += C::BYTES;
                continue;
            }
            let found = C::first(stop);
            return unsafe { (*x.add(found)).cmp(&*y.add(found)) };
        }
        let (left, right) = unsafe { (*x, *y) };
        if left != right || left == 0 {
            return left.cmp(&right);
        }
        at += 1;
    }
    Ordering::Equal
}
