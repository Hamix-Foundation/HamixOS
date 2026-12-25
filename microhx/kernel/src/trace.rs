pub use microhx_abi::trace::Kind;
use microhx_abi::trace::{self as abi, COUNTERS, Event};

use crate::config::TRACE_BUFFER;
use crate::smp::MAX_CPUS;
use crate::sync::{Global, Spin};

struct Ring {
    events: [Event; TRACE_BUFFER],
    head: usize,
    mask: usize,
}

static RING: Global<Ring> = Global::new(Ring {
    events: [Event {
        time: 0,
        kind: 0,
        cpu: 0,
        reserved: 0,
        thread: 0,
        arg: 0,
    }; TRACE_BUFFER],
    head: 0,
    mask: 0,
});

static WRITER: Spin = Spin::new();

struct PerCpu {
    counters: [usize; COUNTERS],
    idle_since: u64,
}

static STATS: Global<[PerCpu; MAX_CPUS]> = Global::new(
    [const {
        PerCpu {
            counters: [0; COUNTERS],
            idle_since: 0,
        }
    }; MAX_CPUS],
);

fn local() -> &'static mut PerCpu {
    &mut STATS.get()[crate::smp::cpu_id()]
}

fn counter(kind: Kind) -> usize {
    match kind {
        Kind::Syscall => abi::COUNTER_SYSCALLS,
        Kind::Fastpath => abi::COUNTER_FASTPATH,
        Kind::Switch => abi::COUNTER_SWITCHES,
        Kind::Interrupt => abi::COUNTER_INTERRUPTS,
        Kind::Fault => abi::COUNTER_FAULTS,
        Kind::Idle => abi::COUNTER_IDLE,
        Kind::Preempt => abi::COUNTER_PREEMPTIONS,
    }
}

pub fn configure(cmdline: &str) {
    if TRACE_BUFFER != 0 && cmdline.split_ascii_whitespace().any(|a| a == "trace") {
        RING.get().mask = abi::ALL;
    }
}

fn current_tid() -> u32 {
    crate::sched::current().map_or(0, |t| t.tid)
}

#[inline]
pub fn record(kind: Kind, arg: usize) {
    record_as(kind, current_tid(), arg);
}

pub fn record_as(kind: Kind, thread: u32, arg: usize) {
    local().counters[counter(kind)] += 1;
    if TRACE_BUFFER == 0 {
        return;
    }
    let r = RING.get();
    if r.mask & kind.bit() == 0 {
        return;
    }
    let taken = WRITER.take();
    r.events[r.head % TRACE_BUFFER.max(1)] = Event {
        time: crate::time::now(),
        kind: kind as u8,
        cpu: crate::smp::cpu_id() as u8,
        reserved: 0,
        thread,
        arg: arg as u64,
    };
    r.head += 1;
    WRITER.give(taken);
}

pub fn idle_ticks(cpu: usize) -> u64 {
    let p = &STATS.get()[crate::nospec::index(cpu, MAX_CPUS)];
    let ongoing = match p.idle_since {
        0 => 0,
        since => crate::time::now().saturating_sub(since),
    };
    (p.counters[abi::COUNTER_IDLE_TIME] as u64).saturating_add(ongoing)
}

pub fn bump(index: usize) {
    local().counters[index] += 1;
}

pub fn idle() {
    record_as(Kind::Idle, 0, 0);
    local().idle_since = crate::time::now();
}

pub fn wake() {
    let p = local();
    if p.idle_since != 0 {
        p.counters[abi::COUNTER_IDLE_TIME] += crate::time::now().saturating_sub(p.idle_since) as usize;
        p.idle_since = 0;
    }
}

pub fn counters(cpu: usize) -> Option<[usize; COUNTERS]> {
    let stats = STATS.get();
    if cpu == abi::ALL_CPUS {
        let mut sum = [0; COUNTERS];
        for p in stats.iter() {
            sum.iter_mut().zip(p.counters.iter()).for_each(|(s, c)| *s += c);
        }
        return Some(sum);
    }
    crate::smp::is_online(cpu).then(|| stats[crate::nospec::index(cpu, MAX_CPUS)].counters)
}

pub fn control(mask: usize) -> (usize, usize) {
    let r = RING.get();
    let old = r.mask;
    if TRACE_BUFFER != 0 {
        r.mask = mask & abi::ALL;
    }
    (old, r.head)
}

pub fn read(pos: usize, out: &mut [Event]) -> (usize, usize, usize) {
    let r = RING.get();
    let start = pos.clamp(r.head.saturating_sub(TRACE_BUFFER), r.head);
    let n = (r.head - start).min(out.len());
    for (i, e) in out[..n].iter_mut().enumerate() {
        *e = r.events[(start + i) % TRACE_BUFFER.max(1)];
    }
    (start, n, r.head)
}
