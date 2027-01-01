use core::cmp::Ordering;

use crate::chunk::Chunk;

const PAGE_SIZE: usize = 4096;
const BLOCK: usize = 4;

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
unsafe fn load_block<C: Chunk>(from: *const u8) -> [C; BLOCK] {
    unsafe {
        [
            C::load(from),
            C::load(from.add(C::BYTES)),
            C::load(from.add(2 * C::BYTES)),
            C::load(from.add(3 * C::BYTES)),
        ]
    }
}

#[inline(always)]
fn any_equal<C: Chunk>(block: [C; BLOCK], wanted: C) -> C {
    let [a, b, c, d] = block;
    a.equal_bytes(wanted)
        .or(b.equal_bytes(wanted))
        .or(c.equal_bytes(wanted).or(d.equal_bytes(wanted)))
}

#[inline(always)]
unsafe fn skip_to_block<C: Chunk>(mut base: *const u8, first: C, second: C, end: usize) -> (*const u8, bool) {
    while !(base as usize).is_multiple_of(BLOCK * C::BYTES) {
        let chunk = unsafe { C::load(base) };
        if (base as usize).saturating_add(C::BYTES) >= end || chunk.matches(first) | chunk.matches(second) != 0 {
            return (base, false);
        }
        base = unsafe { base.add(C::BYTES) };
    }
    (base, true)
}

#[inline(always)]
unsafe fn skip_blocks_without<C: Chunk>(base: *const u8, wanted: u8, end: usize) -> *const u8 {
    let target = C::splat(wanted);
    let (mut base, is_aligned) = unsafe { skip_to_block::<C>(base, target, target, end) };
    while is_aligned && (base as usize).saturating_add(BLOCK * C::BYTES) < end {
        if any_equal(unsafe { load_block::<C>(base) }, target).mask() != 0 {
            break;
        }
        base = unsafe { base.add(BLOCK * C::BYTES) };
    }
    base
}

#[inline(always)]
unsafe fn skip_blocks_without_either<C: Chunk>(base: *const u8, wanted: u8) -> *const u8 {
    let (zero, target) = (C::splat(0), C::splat(wanted));
    let (mut base, is_aligned) = unsafe { skip_to_block::<C>(base, zero, target, usize::MAX) };
    if is_aligned {
        loop {
            let block = unsafe { load_block::<C>(base) };
            if any_equal(block, zero).or(any_equal(block, target)).mask() != 0 {
                break;
            }
            base = unsafe { base.add(BLOCK * C::BYTES) };
        }
    }
    base
}

#[inline(always)]
pub unsafe fn text_length<C: Chunk>(text: *const u8) -> usize {
    let zero = C::splat(0);
    let Aligned { mut base, mask, chunk } = unsafe { aligned_start::<C>(text) };
    let mut found = chunk.matches(zero) & mask;
    if found == 0 {
        base = unsafe { skip_blocks_without::<C>(base.add(C::BYTES), 0, usize::MAX) };
        found = unsafe { C::load(base) }.matches(zero);
        while found == 0 {
            base = unsafe { base.add(C::BYTES) };
            found = unsafe { C::load(base) }.matches(zero);
        }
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
    if found == 0 {
        base = unsafe { skip_blocks_without_either::<C>(base.add(C::BYTES), wanted).sub(C::BYTES) };
    }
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
    if found == 0 && end - base as usize > C::BYTES {
        base = unsafe { skip_blocks_without::<C>(base.add(C::BYTES), wanted, end).sub(C::BYTES) };
    }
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
fn within_page(at: *const u8, bytes: usize) -> bool {
    at as usize % PAGE_SIZE <= PAGE_SIZE - bytes
}

#[inline(always)]
unsafe fn same_text<C: Chunk>(a: *const u8, b: *const u8) -> bool {
    if !C::CHEAP_UNALIGNED {
        return false;
    }
    let zero = C::splat(0);
    let (left, right) = unsafe { (load_block::<C>(a), load_block::<C>(b)) };
    identical(left, right) && any_equal(left, zero).mask() == 0
}

#[inline(always)]
pub(crate) fn identical<C: Chunk>(left: [C; BLOCK], right: [C; BLOCK]) -> bool {
    let [a, b, c, d] = left;
    let [e, f, g, h] = right;
    let same = a
        .equal_bytes(e)
        .and(b.equal_bytes(f))
        .and(c.equal_bytes(g).and(d.equal_bytes(h)));
    same.mask() == C::FULL_MASK
}

#[inline(always)]
pub unsafe fn compare_text<C: Chunk>(a: *const u8, b: *const u8, limit: usize) -> Ordering {
    let zero = C::splat(0);
    let mut at = 0;
    while at < limit {
        let (x, y) = (a.wrapping_add(at), b.wrapping_add(at));
        let step = BLOCK * C::BYTES;
        if at != 0
            && limit - at >= step
            && within_page(x, step)
            && within_page(y, step)
            && unsafe { same_text::<C>(x, y) }
        {
            at += step;
            continue;
        }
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
