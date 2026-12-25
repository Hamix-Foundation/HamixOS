use core::sync::atomic::{AtomicBool, Ordering};

use microhx_abi::trace as abi;

use crate::smp::MAX_CPUS;
use crate::sync::Global;

pub const MAX_STATES: usize = 8;
const HISTORY: usize = 8;
const POLL_LIMIT_US: u64 = 20;
const TIGHT_VARIANCE_US2: u64 = 400;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Poll,
    Wait,
    Deep(usize),
}

#[derive(Clone, Copy)]
pub struct State {
    pub name: &'static str,
    pub kind: Kind,
    pub exit_us: u32,
    pub residency_us: u32,
    pub stops_timer: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Auto,
    Wait,
    Poll,
}

struct Table {
    states: [State; MAX_STATES],
    count: usize,
    mode: Mode,
    latency_us: u32,
}

static TABLE: Global<Table> = Global::new(Table {
    states: [State {
        name: "",
        kind: Kind::Wait,
        exit_us: 0,
        residency_us: 0,
        stops_timer: false,
    }; MAX_STATES],
    count: 0,
    mode: Mode::Auto,
    latency_us: u32::MAX,
});

static DISABLED: [AtomicBool; MAX_STATES] = [const { AtomicBool::new(false) }; MAX_STATES];

#[derive(Clone, Copy)]
struct Local {
    since: u64,
    state: usize,
    history: [u32; HISTORY],
    next: usize,
    filled: usize,
    stats: [usize; abi::IDLE_WORDS],
}

static LOCAL: Global<[Local; MAX_CPUS]> = Global::new(
    [Local {
        since: 0,
        state: 0,
        history: [0; HISTORY],
        next: 0,
        filled: 0,
        stats: [0; abi::IDLE_WORDS],
    }; MAX_CPUS],
);

pub fn stats(cpu: usize) -> Option<[usize; abi::IDLE_WORDS]> {
    if !crate::smp::is_online(cpu) {
        return None;
    }
    let mut s = LOCAL.get()[crate::nospec::index(cpu, MAX_CPUS)].stats;
    s[abi::IDLE_DEEP_STATES] = TABLE.get().count.saturating_sub(2);
    Some(s)
}

fn local() -> &'static mut Local {
    &mut LOCAL.get()[crate::smp::cpu_id()]
}

pub fn configure(cmdline: &str) {
    let t = TABLE.get();
    for arg in cmdline.split_ascii_whitespace() {
        match arg.split_once('=') {
            Some(("idle", "auto")) => t.mode = Mode::Auto,
            Some(("idle", "wait" | "halt")) => t.mode = Mode::Wait,
            Some(("idle", "poll")) => t.mode = Mode::Poll,
            Some(("idle", v)) => crate::kwarn!("cmdline: unknown idle mode '{v}'"),
            Some(("idle_latency", v)) => match v.parse() {
                Ok(us) => t.latency_us = us,
                Err(_) => crate::kwarn!("cmdline: bad idle_latency '{v}'"),
            },
            _ => {}
        }
    }
}

pub fn add(state: State) {
    let t = TABLE.get();
    if t.count < MAX_STATES && t.states[..t.count].iter().all(|s| s.name != state.name) {
        t.states[t.count] = state;
        t.count += 1;
    }
}

pub fn init(wait_name: &'static str) {
    let t = TABLE.get();
    let mut list = [State {
        name: "poll",
        kind: Kind::Poll,
        exit_us: 0,
        residency_us: 0,
        stops_timer: false,
    }; MAX_STATES];
    list[1] = State {
        name: wait_name,
        kind: Kind::Wait,
        exit_us: 1,
        residency_us: 5,
        stops_timer: false,
    };
    let mut n = 2;
    let mut deep: [State; MAX_STATES] = t.states;
    let found = t.count;
    deep[..found].sort_unstable_by_key(|s| (s.residency_us, s.exit_us));
    for s in deep[..found]
        .iter()
        .filter(|s| s.kind != Kind::Poll && s.kind != Kind::Wait)
    {
        if n == MAX_STATES {
            break;
        }
        list[n] = *s;
        n += 1;
    }
    t.states = list;
    t.count = n;
    let mut line = [0u8; 160];
    let mut len = 0;
    for s in &t.states[2..n] {
        for b in s.name.bytes().chain(*b" ") {
            if len < line.len() {
                line[len] = b;
                len += 1;
            }
        }
    }
    let names = core::str::from_utf8(&line[..len]).unwrap_or("").trim_end();
    let mode = match t.mode {
        Mode::Auto => "auto",
        Mode::Wait => "wait",
        Mode::Poll => "poll",
    };
    crate::kprintln!(
        "idle: {} deep state(s){}{}, poll and {wait_name}, governor {mode}",
        n - 2,
        if n > 2 { ": " } else { "" },
        names
    );
    for s in &t.states[2..n] {
        crate::kdebug!(
            "idle: {} exit {} us, residency {} us{}",
            s.name,
            s.exit_us,
            s.residency_us,
            if s.stops_timer { ", stops the timer" } else { "" }
        );
    }
}

pub fn disable(state: usize) {
    if state < MAX_STATES && !DISABLED[state].swap(true, Ordering::Relaxed) {
        crate::kwarn!("idle: state {} failed and is disabled", TABLE.get().states[state].name);
    }
}

fn typical(l: &Local) -> Option<u64> {
    let n = l.filled.min(HISTORY);
    if n < HISTORY / 2 {
        return None;
    }
    let mut limit = u64::MAX;
    loop {
        let (mut sum, mut count, mut max) = (0u64, 0u64, 0u64);
        for &v in &l.history[..n] {
            let v = u64::from(v);
            if v <= limit {
                sum += v;
                count += 1;
                max = max.max(v);
            }
        }
        if count == 0 {
            return None;
        }
        let avg = sum / count;
        let var = l.history[..n]
            .iter()
            .map(|&v| u64::from(v))
            .filter(|&v| v <= limit)
            .map(|v| v.abs_diff(avg).pow(2))
            .sum::<u64>()
            / count;
        if var <= TIGHT_VARIANCE_US2 || avg.pow(2) > 36 * var {
            return Some(avg);
        }
        if count * 4 <= n as u64 * 3 {
            return None;
        }
        limit = max - 1;
    }
}

fn longest_recent(l: &Local) -> Option<u64> {
    let n = l.filled.min(HISTORY);
    (n >= HISTORY / 2).then(|| l.history[..n].iter().copied().map(u64::from).max().unwrap_or(0))
}

fn select(expected_us: u64, timer_armed: bool) -> usize {
    let t = TABLE.get();
    match t.mode {
        Mode::Poll => return 0,
        Mode::Wait => return 1,
        Mode::Auto => {}
    }
    let mut best = 1;
    for (i, s) in t.states[..t.count].iter().enumerate().skip(1) {
        if DISABLED[i].load(Ordering::Relaxed)
            || u64::from(s.residency_us) > expected_us
            || s.exit_us > t.latency_us
            || (s.stops_timer && timer_armed)
        {
            continue;
        }
        best = i;
    }
    if best == 1 && expected_us < u64::from(t.states[1].residency_us) {
        0
    } else {
        best
    }
}

#[unsafe(no_mangle)]
extern "C" fn microhx_idle_run() -> ! {
    let now = crate::time::now();
    let l = local();
    let armed = crate::time::armed();
    let until_timer = armed.map_or(u64::MAX, |d| crate::time::to_us(d.saturating_sub(now)));
    let expected = typical(l)
        .or_else(|| longest_recent(l))
        .map_or(until_timer, |p| p.min(until_timer));
    let index = select(expected, armed.is_some());
    l.since = now;
    l.state = index;
    let t = TABLE.get();
    let state = t.states[index];
    match state.kind {
        Kind::Poll => {
            l.stats[abi::IDLE_POLL] += 1;
            let limit = crate::time::from_us(POLL_LIMIT_US.min(until_timer));
            crate::arch::idle::enable_interrupts();
            while crate::time::now().wrapping_sub(now) < limit || t.mode == Mode::Poll {
                core::hint::spin_loop();
            }
            crate::arch::idle::disable_interrupts();
            crate::arch::idle::wait()
        }
        Kind::Wait => crate::arch::idle::wait(),
        Kind::Deep(param) => {
            l.stats[abi::IDLE_DEEP] += 1;
            crate::arch::idle::deep(index, param)
        }
    }
}

pub fn wake() {
    let l = local();
    if l.since == 0 {
        return;
    }
    let us = crate::time::to_us(crate::time::now().saturating_sub(l.since));
    l.since = 0;
    l.history[l.next] = us.min(u64::from(u32::MAX)) as u32;
    l.next = (l.next + 1) % HISTORY;
    l.filled += 1;
    let state = TABLE.get().states[l.state];
    if matches!(state.kind, Kind::Deep(_)) && us < u64::from(state.residency_us) {
        l.stats[abi::IDLE_EARLY] += 1;
    }
}

const NAME_BYTES: usize = 24;

static NAMES: Global<[[u8; NAME_BYTES]; MAX_STATES]> = Global::new([[0; NAME_BYTES]; MAX_STATES]);
static NAMED: Global<usize> = Global::new(0);

fn keep_name(name: &str) -> &'static str {
    let i = *NAMED.get();
    if i == MAX_STATES {
        return "deep";
    }
    *NAMED.get() += 1;
    let slot = &mut NAMES.get()[i];
    let bytes = name.split('@').next().unwrap_or(name).as_bytes();
    let n = bytes.len().min(NAME_BYTES);
    slot[..n].copy_from_slice(&bytes[..n]);
    core::str::from_utf8(&slot[..n]).unwrap_or("deep")
}

pub fn from_fdt(fdt: &crate::boot::fdt::Fdt, compat: &str, param: &str, kind: impl Fn(u32) -> Option<Kind>) -> usize {
    let mut found = 0;
    fdt.walk(|n, parents| {
        if parents.last() == Some(&"idle-states")
            && n.is_compatible(&[compat])
            && n.is_enabled()
            && let Some(k) = n.u32_prop(param).and_then(&kind)
        {
            let entry = n.u32_prop("entry-latency-us").unwrap_or(0);
            let exit = entry.saturating_add(n.u32_prop("exit-latency-us").unwrap_or(0));
            add(State {
                name: keep_name(n.name),
                kind: k,
                exit_us: exit,
                residency_us: n.u32_prop("min-residency-us").unwrap_or(exit).max(exit),
                stops_timer: n.prop("local-timer-stop").is_some(),
            });
            found += 1;
        }
        true
    });
    found
}
