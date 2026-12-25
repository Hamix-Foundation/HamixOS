use microhx_abi::object::MAX_DOMAIN_ENTRIES;

use crate::smp;
use crate::sync::Global;

pub const DOMAINS: usize = crate::config::DOMAINS;

const _: () = assert!(DOMAINS >= 1 && DOMAINS <= microhx_abi::object::MAX_DOMAINS);

#[derive(Clone, Copy)]
struct Entry {
    domain: usize,
    length: u64,
}

struct Schedule {
    entries: [Entry; MAX_DOMAIN_ENTRIES],
    len: usize,
    epoch: u64,
    period: u64,
}

static SCHEDULE: Global<Schedule> = Global::new(Schedule {
    entries: [Entry { domain: 0, length: 0 }; MAX_DOMAIN_ENTRIES],
    len: 1,
    epoch: 0,
    period: 0,
});

pub fn active() -> bool {
    DOMAINS > 1 && SCHEDULE.get().len > 1
}

pub fn current() -> (usize, Option<u64>) {
    let s = SCHEDULE.get();
    if DOMAINS == 1 {
        return (0, None);
    }
    if s.len == 1 {
        return (s.entries[0].domain, None);
    }
    let now = crate::time::now();
    let mut start = now - now.saturating_sub(s.epoch) % s.period;
    for e in &s.entries[..s.len] {
        let end = start + e.length;
        if now < end {
            return (e.domain, Some(end));
        }
        start = end;
    }
    (s.entries[0].domain, None)
}

pub fn configure(entries: &[(usize, u64)]) {
    let s = SCHEDULE.get();
    for (slot, &(domain, length)) in s.entries.iter_mut().zip(entries) {
        *slot = Entry { domain, length };
    }
    s.len = entries.len();
    s.period = entries.iter().map(|e| e.1).sum();
    s.epoch = crate::time::now();
    (0..smp::MAX_CPUS).for_each(smp::kick);
}
