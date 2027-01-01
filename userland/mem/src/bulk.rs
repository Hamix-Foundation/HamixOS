use core::cmp::Ordering;

use crate::chunk::Chunk;
use crate::scan::identical;
use crate::wide_copy;

const STRIDE: usize = 4;

#[inline(always)]
unsafe fn copy_ends<T: Copy>(to: *mut u8, from: *const u8, count: usize) {
    let tail = count - size_of::<T>();
    unsafe {
        let first = from.cast::<T>().read_unaligned();
        let last = from.add(tail).cast::<T>().read_unaligned();
        to.cast::<T>().write_unaligned(first);
        to.add(tail).cast::<T>().write_unaligned(last);
    }
}

#[inline(always)]
unsafe fn copy_tiny(to: *mut u8, from: *const u8, count: usize) {
    unsafe {
        match count {
            0 => {}
            1 => to.write(from.read()),
            2..=3 => copy_ends::<u16>(to, from, count),
            4..=7 => copy_ends::<u32>(to, from, count),
            _ => copy_ends::<u64>(to, from, count),
        }
    }
}

#[inline(always)]
unsafe fn load_group<C: Chunk>(from: *const u8) -> [C; STRIDE] {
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
unsafe fn store_group<C: Chunk>(group: [C; STRIDE], to: *mut u8) {
    unsafe {
        group[0].store(to);
        group[1].store(to.add(C::BYTES));
        group[2].store(to.add(2 * C::BYTES));
        group[3].store(to.add(3 * C::BYTES));
    }
}

#[inline(always)]
unsafe fn copy_pairs<C: Chunk>(to: *mut u8, from: *const u8, count: usize) {
    unsafe {
        let (first, second) = (C::load(from), C::load(from.add(C::BYTES)));
        let tail = count - 2 * C::BYTES;
        let (third, fourth) = (C::load(from.add(tail)), C::load(from.add(tail + C::BYTES)));
        first.store(to);
        second.store(to.add(C::BYTES));
        third.store(to.add(tail));
        fourth.store(to.add(tail + C::BYTES));
    }
}

#[inline(always)]
unsafe fn copy_forward<C: Chunk>(to: *mut u8, from: *const u8, count: usize) {
    let group = STRIDE * C::BYTES;
    unsafe {
        let head = C::load(from);
        let tail = load_group::<C>(from.add(count - group));
        let mut at = C::BYTES - to as usize % C::BYTES;
        while at + group < count {
            store_group(load_group::<C>(from.add(at)), to.add(at));
            at += group;
        }
        head.store(to);
        store_group(tail, to.add(count - group));
    }
}

#[inline(always)]
unsafe fn copy_backward<C: Chunk>(to: *mut u8, from: *const u8, count: usize) {
    let group = STRIDE * C::BYTES;
    unsafe {
        let head = load_group::<C>(from);
        let mut left = count;
        while left > group {
            left -= group;
            let moved = load_group::<C>(from.add(left));
            store_group(moved, to.add(left));
        }
        store_group(head, to);
    }
}

#[inline(always)]
pub unsafe fn copy<C: Chunk>(to: *mut u8, from: *const u8, count: usize) {
    unsafe {
        if count < C::BYTES {
            copy_tiny(to, from, count);
        } else if count <= 2 * C::BYTES {
            let last = C::load(from.add(count - C::BYTES));
            C::load(from).store(to);
            last.store(to.add(count - C::BYTES));
        } else if count <= STRIDE * C::BYTES {
            copy_pairs::<C>(to, from, count);
        } else if (to as usize).wrapping_sub(from as usize) < count {
            copy_backward::<C>(to, from, count);
        } else if !wide_copy::copy_forward(to, from, count) {
            copy_forward::<C>(to, from, count);
        }
    }
}

#[inline(always)]
unsafe fn fill_ends<T: Copy>(to: *mut u8, value: T, count: usize) {
    unsafe {
        to.cast::<T>().write_unaligned(value);
        to.add(count - size_of::<T>()).cast::<T>().write_unaligned(value);
    }
}

#[inline(always)]
pub unsafe fn fill<C: Chunk>(to: *mut u8, byte: u8, count: usize) {
    unsafe {
        if count < C::BYTES {
            let word = u64::from_ne_bytes([byte; 8]);
            match count {
                0 => {}
                1 => to.write(byte),
                2..=3 => fill_ends(to, word as u16, count),
                4..=7 => fill_ends(to, word as u32, count),
                _ => fill_ends(to, word, count),
            }
            return;
        }
        if wide_copy::fill(to, byte, count) {
            return;
        }
        let value = C::splat(byte);
        let group = STRIDE * C::BYTES;
        value.store(to);
        let mut at = C::BYTES - to as usize % C::BYTES;
        while at + group <= count {
            store_group([value; STRIDE], to.add(at));
            at += group;
        }
        while at + C::BYTES <= count {
            value.store(to.add(at));
            at += C::BYTES;
        }
        value.store(to.add(count - C::BYTES));
    }
}

#[inline(always)]
unsafe fn first_difference<C: Chunk>(a: *const u8, b: *const u8, count: usize) -> Option<usize> {
    if count < C::BYTES {
        return (0..count).find(|&at| unsafe { *a.add(at) != *b.add(at) });
    }
    let last = count - C::BYTES;
    let mut at = 0;
    let group = STRIDE * C::BYTES;
    while at + group <= count {
        let (left, right) = unsafe { (load_group::<C>(a.add(at)), load_group::<C>(b.add(at))) };
        if !identical(left, right) {
            break;
        }
        at += group;
    }
    if at == count {
        return None;
    }
    at = at.min(last);
    loop {
        let differing = !unsafe { C::load(a.add(at)).matches(C::load(b.add(at))) } & C::FULL_MASK;
        if differing != 0 {
            return Some(at + C::first(differing));
        }
        if at == last {
            return None;
        }
        at = (at + C::BYTES).min(last);
    }
}

#[inline(always)]
pub unsafe fn compare<C: Chunk>(a: *const u8, b: *const u8, count: usize) -> Ordering {
    match unsafe { first_difference::<C>(a, b, count) } {
        Some(at) => unsafe { (*a.add(at)).cmp(&*b.add(at)) },
        None => Ordering::Equal,
    }
}

#[inline(always)]
pub unsafe fn equal<C: Chunk>(a: *const u8, b: *const u8, count: usize) -> bool {
    if (size_of::<u64>()..C::BYTES).contains(&count) {
        let tail = count - size_of::<u64>();
        let word = |p: *const u8| unsafe { p.cast::<u64>().read_unaligned() };
        return word(a) == word(b) && word(a.wrapping_add(tail)) == word(b.wrapping_add(tail));
    }
    unsafe { first_difference::<C>(a, b, count) }.is_none()
}
