use core::ptr::null_mut;

use crate::object::sched_context::SchedContext;
use crate::object::tcb::{State, Tcb};
use crate::smp::{self, MAX_CPUS};
use crate::sync::Global;

pub const PRIORITIES: usize = crate::config::PRIORITIES;
const BITMAP_WORDS: usize = PRIORITIES.div_ceil(64);
const DOMAINS: usize = crate::domain::DOMAINS;
pub const TIME_SLICE_US: u64 = 20_000;

struct Queue {
    head: *mut Tcb,
    tail: *mut Tcb,
}

struct Scheduler {
    queues: [[Queue; PRIORITIES]; DOMAINS],
    bitmap: [[u64; BITMAP_WORDS]; DOMAINS],
    waiting: [usize; DOMAINS],
    movable: [usize; DOMAINS],
    pulling: bool,
    domain: usize,
    boundary: Option<u64>,
    boundary_armed: bool,
    current: *mut Tcb,
    cur_sc: *mut SchedContext,
    release: *mut SchedContext,
    started: u64,
    metering: bool,
    armed: bool,
}

static SCHED: Global<[Scheduler; MAX_CPUS]> = Global::new(
    [const {
        Scheduler {
            queues: [const {
                [const {
                    Queue {
                        head: null_mut(),
                        tail: null_mut(),
                    }
                }; PRIORITIES]
            }; DOMAINS],
            bitmap: [[0; BITMAP_WORDS]; DOMAINS],
            waiting: [0; DOMAINS],
            movable: [0; DOMAINS],
            pulling: false,
            domain: 0,
            boundary: None,
            boundary_armed: false,
            current: null_mut(),
            cur_sc: null_mut(),
            release: null_mut(),
            started: 0,
            metering: false,
            armed: false,
        }
    }; MAX_CPUS],
);

fn local() -> &'static mut Scheduler {
    &mut SCHED.get()[smp::cpu_id()]
}

fn insert(t: &mut Tcb, front: bool) {
    if t.queued || t.held || t.sc.is_null() {
        return;
    }
    let s = &mut SCHED.get()[t.affinity];
    let q = &mut s.queues[t.domain][t.priority];
    let alone = !q.head.is_null() && q.head == q.tail;
    if front {
        t.sched_prev = null_mut();
        t.sched_next = q.head;
        if q.head.is_null() {
            q.tail = t;
        } else {
            unsafe { (*q.head).sched_prev = t };
        }
        q.head = t;
    } else {
        t.sched_next = null_mut();
        t.sched_prev = q.tail;
        if q.tail.is_null() {
            q.head = t;
        } else {
            unsafe { (*q.tail).sched_next = t };
        }
        q.tail = t;
    }
    t.queued = true;
    t.movable = unsafe { (*t.sc).movable() };
    s.bitmap[t.domain][t.priority / 64] |= 1 << (t.priority % 64);
    s.waiting[t.domain] += 1;
    if t.movable {
        s.movable[t.domain] += 1;
    }
    if t.domain != s.domain {
        if !s.boundary_armed && crate::domain::active() {
            smp::kick(t.affinity);
        }
        return;
    }
    let preempts = unsafe { s.current.as_ref() }
        .is_none_or(|c| t.priority > c.priority || (t.priority == c.priority && (alone || front)));
    if preempts {
        smp::kick(t.affinity);
    }
}

pub fn others_runnable(cpu: usize) -> usize {
    let s = &SCHED.get()[crate::nospec::index(cpu, MAX_CPUS)];
    let running = cpu != smp::cpu_id() && !s.current.is_null();
    s.waiting.iter().sum::<usize>() + usize::from(running)
}

pub fn dequeue(t: &mut Tcb) {
    if !t.queued {
        return;
    }
    let s = &mut SCHED.get()[t.affinity];
    let q = &mut s.queues[t.domain][t.priority];
    if t.sched_prev.is_null() {
        q.head = t.sched_next;
    } else {
        unsafe { (*t.sched_prev).sched_next = t.sched_next };
    }
    if t.sched_next.is_null() {
        q.tail = t.sched_prev;
    } else {
        unsafe { (*t.sched_next).sched_prev = t.sched_prev };
    }
    t.sched_next = null_mut();
    t.sched_prev = null_mut();
    t.queued = false;
    s.waiting[t.domain] -= 1;
    if t.movable {
        s.movable[t.domain] -= 1;
        t.movable = false;
    }
    if q.head.is_null() {
        s.bitmap[t.domain][t.priority / 64] &= !(1 << (t.priority % 64));
    }
}

pub fn release_insert(sc: &mut SchedContext) {
    if sc.in_release {
        return;
    }
    let s = &mut SCHED.get()[sc.cpu];
    let when = sc.head().time;
    let mut link: *mut *mut SchedContext = &mut s.release;
    unsafe {
        while let Some(n) = (*link).as_mut()
            && n.head().time <= when
        {
            link = &mut n.release_next;
        }
        sc.release_next = *link;
        *link = sc;
    }
    sc.in_release = true;
    if core::ptr::eq(s.release, sc) {
        smp::kick(sc.cpu);
    }
}

pub fn release_remove(sc: &mut SchedContext) {
    if !sc.in_release {
        return;
    }
    let s = &mut SCHED.get()[sc.cpu];
    let mut link: *mut *mut SchedContext = &mut s.release;
    unsafe {
        while !(*link).is_null() {
            if core::ptr::eq(*link, sc) {
                *link = sc.release_next;
                break;
            }
            link = &mut (**link).release_next;
        }
    }
    sc.release_next = null_mut();
    sc.in_release = false;
}

fn woken_by_peer(t: &Tcb) -> bool {
    t.affinity == smp::cpu_id() && current().is_some_and(|waker| waker.priority == t.priority)
}

pub fn admit(t: &mut Tcb) {
    if t.queued || !t.is_runnable() {
        return;
    }
    let Some(sc) = (unsafe { t.sc.as_mut() }) else {
        return;
    };
    if !sc.configured() {
        return;
    }
    if sc.movable() && !sc.in_release {
        sc.cpu = place(sc, t);
    }
    t.affinity = sc.cpu;
    if sc.round_robin() {
        let resumes = sc.resumes_turn() && !woken_by_peer(t);
        sc.begin_turn();
        insert(t, resumes);
        return;
    }
    let now = crate::time::now();
    sc.unblock_check(now);
    if sc.exhausted(now) {
        release_insert(sc);
    } else {
        insert(t, false);
    }
}

fn idle_cpu(c: usize, domain: usize) -> bool {
    let o = &SCHED.get()[c];
    smp::is_online(c) && o.current.is_null() && o.waiting[domain] == 0
}

fn load(c: usize, domain: usize) -> usize {
    let o = &SCHED.get()[c];
    o.waiting[domain] + usize::from(!o.current.is_null())
}

fn leaving(c: usize) -> bool {
    unsafe { SCHED.get()[c].current.as_ref() }.is_some_and(|t| !t.is_runnable())
}

fn place(sc: &SchedContext, t: &Tcb) -> usize {
    let me = smp::cpu_id();
    if sc.allows(me) && leaving(me) && SCHED.get()[me].waiting[t.domain] == 0 {
        return me;
    }
    let home = sc.cpu;
    let h = &SCHED.get()[home];
    let preempts = unsafe { h.current.as_ref() }.is_none_or(|c| t.priority > c.priority);
    if smp::is_online(home) && (idle_cpu(home, t.domain) || (preempts && h.waiting[t.domain] == 0)) {
        return home;
    }
    let allowed = (0..MAX_CPUS).filter(|&c| c != home && sc.allows(c) && smp::is_online(c));
    if let Some(idle) = allowed.clone().find(|&c| idle_cpu(c, t.domain)) {
        return idle;
    }
    let lightest = allowed.min_by_key(|&c| load(c, t.domain));
    match lightest {
        Some(c) if !smp::is_online(home) || load(c, t.domain) + 1 < load(home, t.domain) => c,
        _ => home,
    }
}

pub fn draw_near(sc: &mut SchedContext, t: &mut Tcb) {
    let me = smp::cpu_id();
    if sc.cpu != me && !sc.in_release && !t.queued && sc.allows(me) && running_on(t).is_none() {
        sc.cpu = me;
        t.affinity = me;
    }
}

fn steal(me: usize, domain: usize) -> Option<&'static mut Tcb> {
    let mut best: Option<&'static mut Tcb> = None;
    let cluster = crate::cluster::of_cpu(me);
    for c in (0..MAX_CPUS).filter(|&c| c != me && smp::is_online(c) && crate::cluster::of_cpu(c) == cluster) {
        let o = &SCHED.get()[c];
        if o.movable[domain] == 0 {
            continue;
        }
        'cpu: for (w, word) in o.bitmap[domain].iter().enumerate().rev() {
            let mut bits = *word;
            while bits != 0 {
                let prio = w * 64 + 63 - bits.leading_zeros() as usize;
                bits &= !(1 << (prio % 64));
                if best.as_ref().is_some_and(|b| b.priority >= prio) {
                    break 'cpu;
                }
                let mut p = o.queues[domain][prio].head;
                while let Some(t) = unsafe { p.as_mut() } {
                    p = t.sched_next;
                    let ok = !core::ptr::eq(o.current, t)
                        && unsafe { t.sc.as_ref() }.is_some_and(|sc| sc.allows(me) && !sc.in_release);
                    if ok {
                        best = Some(t);
                        break 'cpu;
                    }
                }
            }
        }
    }
    let t = best?;
    dequeue(t);
    let sc = unsafe { &mut *t.sc };
    sc.cpu = me;
    t.affinity = me;
    insert(t, false);
    Some(t)
}

fn nudge(s: &Scheduler, running: &Tcb) {
    let domain = running.domain;
    if s.movable[domain] == 0 || s.waiting[domain] < 2 {
        return;
    }
    let me = smp::cpu_id();
    let reachable = crate::cluster::cpus_of(crate::cluster::of_cpu(me));
    let idle = (0..MAX_CPUS)
        .filter(|&c| c != me && reachable & 1 << c != 0 && idle_cpu(c, domain) && !SCHED.get()[c].pulling)
        .fold(0usize, |found, c| found | 1 << c);
    if idle == 0 {
        return;
    }
    if let Some(c) = first_wanted(s, running, idle) {
        SCHED.get()[c].pulling = true;
        smp::kick(c);
    }
}

fn first_wanted(s: &Scheduler, running: &Tcb, idle: usize) -> Option<usize> {
    let domain = running.domain;
    for (w, word) in s.bitmap[domain].iter().enumerate() {
        let mut bits = *word;
        while bits != 0 {
            let prio = w * 64 + bits.trailing_zeros() as usize;
            bits &= bits - 1;
            let mut p = s.queues[domain][prio].head;
            while let Some(t) = unsafe { p.as_ref() } {
                p = t.sched_next;
                if t.movable && !core::ptr::eq(t, running) {
                    let wanted = unsafe { (*t.sc).cpus } & idle;
                    if wanted != 0 {
                        return Some(wanted.trailing_zeros() as usize);
                    }
                }
            }
        }
    }
    None
}

pub fn make_runnable(t: &mut Tcb) {
    t.state = State::Running;
    admit(t);
}

pub fn set_priority(t: &mut Tcb, prio: usize) {
    let queued = t.queued;
    dequeue(t);
    t.priority = prio;
    if queued {
        insert(t, false);
    }
}

pub fn set_domain(t: &mut Tcb, domain: usize) {
    smp::stall(t);
    let queued = t.queued;
    dequeue(t);
    t.domain = domain;
    if queued {
        insert(t, false);
    }
}

pub fn rotate(t: &mut Tcb) {
    if let Some(sc) = unsafe { t.sc.as_mut() }
        && sc.round_robin()
    {
        sc.refill_round_robin();
        sc.begin_turn();
    }
    if t.queued {
        dequeue(t);
        insert(t, false);
    }
}

pub fn forget(t: &mut Tcb) {
    dequeue(t);
    for s in SCHED.get().iter_mut() {
        if core::ptr::eq(s.current, t) {
            s.current = null_mut();
        }
    }
}

pub fn forget_sc(sc: &mut SchedContext) {
    release_remove(sc);
    for s in SCHED.get().iter_mut() {
        if core::ptr::eq(s.cur_sc, sc) {
            s.cur_sc = null_mut();
        }
    }
}

pub fn running_on(t: &Tcb) -> Option<usize> {
    let me = smp::cpu_id();
    SCHED
        .get()
        .iter()
        .position(|s| core::ptr::eq(s.current, t))
        .filter(|&c| c != me)
}

pub fn current() -> Option<&'static mut Tcb> {
    unsafe { local().current.as_mut() }
}

fn highest(s: &Scheduler) -> Option<*mut Tcb> {
    for (i, word) in s.bitmap[s.domain].iter().enumerate().rev() {
        if *word != 0 {
            let prio = i * 64 + 63 - word.leading_zeros() as usize;
            return Some(s.queues[s.domain][prio].head);
        }
    }
    None
}

fn refresh(s: &mut Scheduler) {
    if DOMAINS > 1 {
        (s.domain, s.boundary) = crate::domain::current();
    }
}

fn boundary(s: &Scheduler) -> Option<u64> {
    let others = (0..DOMAINS).any(|d| d != s.domain && s.waiting[d] != 0);
    s.boundary.filter(|_| others)
}

fn earliest(a: Option<u64>, b: Option<u64>) -> Option<u64> {
    match (a, b) {
        (Some(a), Some(b)) => Some(a.min(b)),
        (a, b) => a.or(b),
    }
}

fn arm(s: &mut Scheduler, deadline: Option<u64>, boundary: Option<u64>) {
    let deadline = earliest(deadline, boundary);
    crate::time::program(deadline);
    s.armed = deadline.is_some();
    s.boundary_armed = boundary.is_some();
}

fn exhaust(sc: &mut SchedContext) {
    let holder = unsafe { sc.tcb.as_mut() };
    if sc.round_robin() {
        sc.refill_round_robin();
        if let Some(t) = holder
            && t.queued
        {
            sc.begin_turn();
            dequeue(t);
            insert(t, false);
        }
        return;
    }
    let Some(t) = holder else { return };
    dequeue(t);
    if !t.is_runnable() {
        return;
    }
    if !crate::fault::raise_timeout(t, sc) {
        release_insert(sc);
    }
}

fn charge(s: &mut Scheduler) -> Option<(&'static mut SchedContext, u64)> {
    let now = crate::time::now();
    let used = now.saturating_sub(s.started);
    s.started = now;
    let sc = unsafe { s.cur_sc.as_mut() }?;
    crate::object::sched_context::charge_total(sc, used);
    if s.metering {
        sc.charge(used, now);
    } else {
        sc.consumed += used;
    }
    Some((sc, now))
}

fn account(s: &mut Scheduler) {
    if let Some((sc, now)) = charge(s)
        && s.metering
        && sc.exhausted(now)
    {
        exhaust(sc);
    }
}

pub fn sync_consumed() {
    let cluster = crate::cluster::of_cpu(smp::cpu_id());
    let schedulers = SCHED.get().iter_mut().enumerate();
    for (cpu, scheduler) in schedulers.filter(|(cpu, _)| smp::is_online(*cpu)) {
        if crate::cluster::of_cpu(cpu) == cluster {
            charge(scheduler);
        }
    }
}

pub fn yield_to(t: &mut Tcb) {
    if t.queued {
        dequeue(t);
        insert(t, true);
    }
}

fn release_due(s: &mut Scheduler) {
    let now = crate::time::now();
    while let Some(sc) = unsafe { s.release.as_mut() }
        && sc.head().time <= now
    {
        s.release = sc.release_next;
        sc.release_next = null_mut();
        sc.in_release = false;
        if let Some(t) = unsafe { sc.tcb.as_mut() } {
            admit(t);
        }
    }
}

pub fn tick() {
    crate::time::expired();
    let s = local();
    s.armed = false;
    s.boundary_armed = false;
    account(s);
    release_due(s);
    crate::object::timer::expire(crate::time::now());
}

fn next_release(s: &Scheduler) -> Option<u64> {
    earliest(
        unsafe { s.release.as_ref() }.map(|sc| sc.head().time),
        crate::object::timer::next(),
    )
}

fn run(s: &mut Scheduler, t: &mut Tcb) -> ! {
    nudge(s, t);
    let sc = unsafe { &mut *t.sc };
    let q = &s.queues[t.domain][t.priority];
    let contended = q.head != q.tail;
    let meter = contended || !sc.round_robin();
    s.metering = meter;
    if !core::ptr::eq(s.current, t) {
        let from = unsafe { s.current.as_ref() }.map_or(0, |c| c.tid);
        crate::trace::record_as(crate::trace::Kind::Switch, from, t.tid as usize);
    }
    s.current = t;
    s.cur_sc = sc;
    let edge = boundary(s);
    if meter || s.armed || !s.release.is_null() || edge.is_some() || crate::object::timer::next().is_some() {
        let budget = meter.then(|| sc.budget_end(s.started));
        arm(s, earliest(budget, next_release(s)), edge);
    }
    let here = smp::cpu_id() as u8 + 1;
    if t.ran_on != here {
        t.ran_on = here;
        crate::arch::adopt_instructions();
    }
    crate::object::vspace::activate_for(&t.vspace.cap);
    crate::fpu::prepare(t);
    smp::leave();
    crate::arch::return_to_user(t)
}

fn choose(s: &mut Scheduler) -> ! {
    s.pulling = false;
    if let Some(next) = highest(s) {
        run(s, unsafe { &mut *next })
    }
    match steal(smp::cpu_id(), s.domain) {
        Some(next) => run(s, next),
        None => {
            crate::trace::idle();
            s.current = null_mut();
            s.cur_sc = null_mut();
            s.metering = false;
            let edge = boundary(s);
            arm(s, next_release(s), edge);
            smp::leave();
            crate::arch::idle()
        }
    }
}

pub fn switch_to(t: &mut Tcb) -> ! {
    t.state = State::Running;
    insert(t, true);
    let s = local();
    account(s);
    refresh(s);
    if t.queued && highest(s).is_some_and(|h| core::ptr::eq(h, t)) {
        run(s, t)
    }
    choose(s)
}

pub fn exit_kernel() -> ! {
    let s = local();
    account(s);
    refresh(s);
    choose(s)
}
