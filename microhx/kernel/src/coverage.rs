use core::ptr::{read_volatile, write_volatile};

use crate::sync::Global;

const MAX_EDGES: usize = if crate::config::COVERAGE { 1 << 18 } else { 64 };

struct State {
    seen: [u64; MAX_EDGES / 64],
    total: usize,
}

static STATE: Global<State> = Global::new(State {
    seen: [0; MAX_EDGES / 64],
    total: 0,
});

unsafe extern "C" {
    static mut __start___sancov_bools: u8;
    static mut __stop___sancov_bools: u8;
}

#[unsafe(no_mangle)]
extern "C" fn __sanitizer_cov_bool_flag_init(_start: *mut u8, _end: *mut u8) {}

fn flags() -> (*mut u8, usize) {
    let start = &raw mut __start___sancov_bools;
    let end = &raw mut __stop___sancov_bools;
    (start, (end as usize - start as usize).min(MAX_EDGES))
}

pub fn edges() -> usize {
    if crate::config::COVERAGE { flags().1 } else { 0 }
}

pub fn scan() -> [usize; 3] {
    if !crate::config::COVERAGE {
        return [0; 3];
    }
    let (start, n) = flags();
    let st = STATE.get();
    let mut new = 0;
    for i in 0..n {
        let p = unsafe { start.add(i) };
        if unsafe { read_volatile(p) } == 0 {
            continue;
        }
        unsafe { write_volatile(p, 0) };
        let (word, bit) = (i / 64, 1u64 << (i % 64));
        if st.seen[word] & bit == 0 {
            st.seen[word] |= bit;
            new += 1;
        }
    }
    st.total += new;
    [new, st.total, n]
}
