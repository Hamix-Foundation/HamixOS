use crate::errno::{self, EINVAL, Errno};
use core::ffi::{c_int, c_uint, c_void};
use core::ptr;

pub type Compare = unsafe extern "C" fn(*const c_void, *const c_void) -> c_int;
pub type CompareWith = unsafe extern "C" fn(*const c_void, *const c_void, *mut c_void) -> c_int;

const INSERTION_LIMIT: usize = 16;

struct Elements<F> {
    base: *mut u8,
    size: usize,
    order: F,
}

impl<F: Fn(*const u8, *const u8) -> c_int> Elements<F> {
    fn at(&self, i: usize) -> *mut u8 {
        unsafe { self.base.add(i * self.size) }
    }

    fn less(&self, a: usize, b: usize) -> bool {
        (self.order)(self.at(a), self.at(b)) < 0
    }

    fn swap(&self, a: usize, b: usize) {
        const WORD: usize = size_of::<u64>();
        let (a, b) = (self.at(a), self.at(b));
        match self.size {
            WORD => unsafe {
                let held = a.cast::<u64>().read_unaligned();
                a.cast::<u64>().write_unaligned(b.cast::<u64>().read_unaligned());
                b.cast::<u64>().write_unaligned(held);
            },
            _ if a == b => {}
            size => unsafe { ptr::swap_nonoverlapping(a, b, size) },
        }
    }

    fn insertion(&self, low: usize, high: usize) {
        for i in low + 1..high {
            let mut j = i;
            while j > low && self.less(j, j - 1) {
                self.swap(j, j - 1);
                j -= 1;
            }
        }
    }

    fn median_first(&self, low: usize, high: usize) {
        let (middle, last) = (low + (high - low) / 2, high - 1);
        if self.less(middle, low) {
            self.swap(middle, low);
        }
        if self.less(last, middle) {
            self.swap(last, middle);
            if self.less(middle, low) {
                self.swap(middle, low);
            }
        }
        self.swap(low, middle);
    }

    fn partition(&self, low: usize, high: usize) -> usize {
        self.median_first(low, high);
        let (mut left, mut right) = (low, high);
        loop {
            left += 1;
            while left < high && self.less(left, low) {
                left += 1;
            }
            right -= 1;
            while right > low && self.less(low, right) {
                right -= 1;
            }
            if left >= right {
                self.swap(low, right);
                return right;
            }
            self.swap(left, right);
        }
    }

    fn quick(&self, mut low: usize, mut high: usize, mut depth: u32) {
        while high - low > INSERTION_LIMIT {
            if depth == 0 {
                let rest = Elements {
                    base: self.at(low),
                    size: self.size,
                    order: &self.order,
                };
                return rest.heap(high - low);
            }
            depth -= 1;
            let pivot = self.partition(low, high);
            if pivot - low < high - pivot {
                self.quick(low, pivot, depth);
                low = pivot + 1;
            } else {
                self.quick(pivot + 1, high, depth);
                high = pivot;
            }
        }
        self.insertion(low, high);
    }

    fn sift_down(&self, mut root: usize, count: usize) {
        loop {
            let left = 2 * root + 1;
            if left >= count {
                return;
            }
            let right = left + 1;
            let child = if right < count && self.less(left, right) {
                right
            } else {
                left
            };
            if !self.less(root, child) {
                return;
            }
            self.swap(root, child);
            root = child;
        }
    }

    fn heap(&self, count: usize) {
        for root in (0..count / 2).rev() {
            self.sift_down(root, count);
        }
        for end in (1..count).rev() {
            self.swap(0, end);
            self.sift_down(0, end);
        }
    }

    fn sort(&self, count: usize) {
        let depth = 2 * (usize::BITS - count.leading_zeros());
        self.quick(0, count, depth);
    }
}

fn sort_with(base: *mut c_void, count: usize, size: usize, order: impl Fn(*const u8, *const u8) -> c_int) {
    if base.is_null() || size == 0 || count.checked_mul(size).is_none() {
        return;
    }
    Elements {
        base: base.cast(),
        size,
        order,
    }
    .sort(count);
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn qsort(base: *mut c_void, count: usize, size: usize, compare: Option<Compare>) {
    if let Some(compare) = compare {
        sort_with(base, count, size, |a, b| unsafe { compare(a.cast(), b.cast()) });
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn qsort_r(
    base: *mut c_void,
    count: usize,
    size: usize,
    compare: Option<CompareWith>,
    argument: *mut c_void,
) {
    if let Some(compare) = compare {
        sort_with(base, count, size, |a, b| unsafe {
            compare(a.cast(), b.cast(), argument)
        });
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn bsearch(
    key: *const c_void,
    base: *const c_void,
    count: usize,
    size: usize,
    compare: Option<Compare>,
) -> *mut c_void {
    let Some(compare) = compare else {
        return ptr::null_mut();
    };
    let (mut low, mut high) = (0, count);
    while low < high {
        let middle = low + (high - low) / 2;
        let element = unsafe { base.cast::<u8>().add(middle * size) }.cast::<c_void>();
        match unsafe { compare(key, element) } {
            0 => return element.cast_mut(),
            order if order < 0 => high = middle,
            _ => low = middle + 1,
        }
    }
    ptr::null_mut()
}

const TOO_LARGE: c_int = crate::errno::EDOM;

fn searched(
    key: *const c_void,
    base: *const c_void,
    count: usize,
    size: usize,
    compare: impl Fn(*const c_void, *const c_void) -> c_int,
) -> *mut c_void {
    let (mut low, mut high) = (0, count);
    while low < high {
        let middle = low + (high - low) / 2;
        let candidate = unsafe { base.byte_add(middle * size) };
        match compare(key, candidate) {
            0 => return candidate.cast_mut(),
            order if order < 0 => high = middle,
            _ => low = middle + 1,
        }
    }
    ptr::null_mut()
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn bsearch_s(
    key: *const c_void,
    base: *const c_void,
    count: usize,
    size: usize,
    compare: Option<CompareWith>,
    argument: *mut c_void,
) -> *mut c_void {
    match compare {
        Some(compare) if size != 0 => searched(key, base, count, size, |a, b| unsafe { compare(a, b, argument) }),
        _ => ptr::null_mut(),
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn qsort_s(
    base: *mut c_void,
    count: usize,
    size: usize,
    compare: Option<CompareWith>,
    argument: *mut c_void,
) -> c_int {
    let bounded = count
        .checked_mul(size)
        .is_some_and(|bytes| bytes <= isize::MAX as usize);
    if !bounded || count > 0 && (base.is_null() || size == 0 || compare.is_none()) {
        return TOO_LARGE;
    }
    unsafe { qsort_r(base, count, size, compare, argument) };
    0
}

fn weights_until(text: *const u8, weights: Option<&[u8; 256]>, end: u8) -> impl Iterator<Item = u8> {
    let weigh = move |byte: u8| weights.map_or(byte, |w| w[usize::from(byte)]);
    let bytes = (0..).map(move |i| unsafe { *text.add(i) });
    bytes
        .take_while(move |&byte| byte != end)
        .map(weigh)
        .chain(core::iter::once(weigh(end)))
}

unsafe fn sort_texts(base: *mut *const u8, count: c_int, weights: *const [u8; 256], end: c_uint) -> c_int {
    let (Ok(count), Ok(end)) = (usize::try_from(count), u8::try_from(end)) else {
        return errno::status(Err(Errno(EINVAL)));
    };
    if count > 1 {
        let texts = unsafe { core::slice::from_raw_parts_mut(base, count) };
        let weights = unsafe { weights.as_ref() };
        texts.sort_by(|&a, &b| weights_until(a, weights, end).cmp(weights_until(b, weights, end)));
    }
    0
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn radixsort(
    base: *mut *const u8,
    count: c_int,
    weights: *const [u8; 256],
    end: c_uint,
) -> c_int {
    unsafe { sort_texts(base, count, weights, end) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn sradixsort(
    base: *mut *const u8,
    count: c_int,
    weights: *const [u8; 256],
    end: c_uint,
) -> c_int {
    unsafe { sort_texts(base, count, weights, end) }
}
