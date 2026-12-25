use core::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use crate::boot::BootParams;
use crate::cluster::{self, MAX_CLUSTERS};
use crate::object::tcb::Tcb;
use crate::sync::Global;
use crate::{arch, fpu, sched};

pub const MAX_CPUS: usize = 16;

const REQ_STALL: usize = 1;
const REQ_TLB: usize = 2;
const REQ_FPU: usize = 4;
const START_TIMEOUT: usize = 200_000_000;

struct TicketLock {
    next: AtomicUsize,
    serving: AtomicUsize,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Held {
    None,
    Local(usize),
    All(usize),
}

static LOCKS: [TicketLock; MAX_CLUSTERS] = [const {
    TicketLock {
        next: AtomicUsize::new(0),
        serving: AtomicUsize::new(0),
    }
}; MAX_CLUSTERS];
static HELD: Global<[Held; MAX_CPUS]> = Global::new([Held::None; MAX_CPUS]);
static GLOBAL_ENTRIES: AtomicUsize = AtomicUsize::new(0);
static MAILBOX: [AtomicUsize; MAX_CPUS] = [const { AtomicUsize::new(0) }; MAX_CPUS];
static ONLINE: [AtomicBool; MAX_CPUS] = [const { AtomicBool::new(false) }; MAX_CPUS];
static ALIVE: AtomicBool = AtomicBool::new(false);
static COUNT: AtomicUsize = AtomicUsize::new(1);
static SHOOTDOWNS: AtomicUsize = AtomicUsize::new(0);
static GUEST_CPU: AtomicUsize = AtomicUsize::new(usize::MAX);
static STALLED: Global<[bool; MAX_CPUS]> = Global::new([false; MAX_CPUS]);
static HW_IDS: Global<[usize; MAX_CPUS]> = Global::new([0; MAX_CPUS]);

pub fn cpu_id() -> usize {
    arch::smp::cpu_id()
}

pub fn count() -> usize {
    COUNT.load(Ordering::Acquire)
}

pub fn hw_id(cpu: usize) -> usize {
    HW_IDS.get()[cpu]
}

pub fn is_online(cpu: usize) -> bool {
    cpu < MAX_CPUS && ONLINE[cpu].load(Ordering::Acquire)
}

fn service() {
    let me = cpu_id();
    let req = MAILBOX[me].load(Ordering::Acquire);
    if req == 0 {
        return;
    }
    if req & REQ_FPU != 0 {
        fpu::release_local();
    }
    if req & REQ_TLB != 0 {
        crate::object::vspace::reset_local();
    }
    if req & REQ_STALL != 0 {
        STALLED.get()[me] = true;
    }
    MAILBOX[me].fetch_and(!req, Ordering::AcqRel);
}

fn held() -> &'static mut Held {
    &mut HELD.get()[cpu_id()]
}

fn acquire(lock: &TicketLock) {
    let ticket = lock.next.fetch_add(1, Ordering::Relaxed);
    let mut kicked = usize::MAX;
    while lock.serving.load(Ordering::Acquire) != ticket {
        service();
        let guest = GUEST_CPU.load(Ordering::Acquire);
        if guest != usize::MAX && guest != kicked {
            arch::smp::send_ipi(guest);
            kicked = guest;
        }
        core::hint::spin_loop();
    }
}

fn release(lock: &TicketLock) {
    let s = lock.serving.load(Ordering::Relaxed);
    lock.serving.store(s + 1, Ordering::Release);
}

fn acquire_all(n: usize) {
    LOCKS[..n].iter().for_each(acquire);
    *held() = Held::All(n);
}

pub fn enter() {
    service();
    loop {
        let c = cluster::mine();
        acquire(&LOCKS[c]);
        if cluster::mine() == c {
            *held() = if cluster::count() == 1 {
                Held::All(1)
            } else {
                Held::Local(c)
            };
            return;
        }
        release(&LOCKS[c]);
    }
}

pub fn upgrade() -> bool {
    let Held::Local(c) = *held() else {
        return false;
    };
    release(&LOCKS[c]);
    GLOBAL_ENTRIES.fetch_add(1, Ordering::Relaxed);
    acquire_all(cluster::count());
    true
}

pub fn global() -> bool {
    matches!(*held(), Held::All(_))
}

pub fn global_entries() -> usize {
    GLOBAL_ENTRIES.load(Ordering::Relaxed)
}

pub fn guest_enter() {
    GUEST_CPU.store(cpu_id(), Ordering::Release);
    let contended = match *held() {
        Held::None => false,
        Held::Local(c) => contended(&LOCKS[c]),
        Held::All(n) => LOCKS[..n].iter().any(contended),
    };
    if contended {
        arch::smp::send_ipi(cpu_id());
    }
}

fn contended(lock: &TicketLock) -> bool {
    lock.next.load(Ordering::Acquire) != lock.serving.load(Ordering::Acquire) + 1
}

pub fn guest_exit() {
    GUEST_CPU.store(usize::MAX, Ordering::Release);
}

pub fn leave() {
    match core::mem::replace(held(), Held::None) {
        Held::None => {}
        Held::Local(c) => release(&LOCKS[c]),
        Held::All(n) => LOCKS[..n].iter().rev().for_each(release),
    }
}

pub fn take_stalled() -> bool {
    core::mem::replace(&mut STALLED.get()[cpu_id()], false)
}

fn post(cpu: usize, bits: usize) {
    MAILBOX[cpu].fetch_or(bits, Ordering::AcqRel);
    arch::smp::send_ipi(cpu);
}

fn wait(cpu: usize, bits: usize) {
    while MAILBOX[cpu].load(Ordering::Acquire) & bits != 0 {
        core::hint::spin_loop();
    }
}

fn others() -> impl Iterator<Item = usize> {
    let me = cpu_id();
    (0..MAX_CPUS).filter(move |&c| c != me && is_online(c))
}

pub fn request(cpu: usize, bits: usize) {
    if cpu == cpu_id() || !is_online(cpu) {
        return;
    }
    post(cpu, bits);
    wait(cpu, bits);
}

pub fn release_fpu(cpu: usize) {
    request(cpu, REQ_FPU);
}

pub fn shootdown() {
    shootdown_where(|_| true);
}

pub fn shootdown_where(target: impl Fn(usize) -> bool) {
    let mut sent = 0u32;
    for c in others().filter(|&c| target(c)) {
        post(c, REQ_TLB);
        sent |= 1 << c;
    }
    others().filter(|&c| sent & 1 << c != 0).for_each(|c| wait(c, REQ_TLB));
    SHOOTDOWNS.fetch_add(sent.count_ones() as usize, Ordering::Relaxed);
}

pub fn shootdowns() -> usize {
    SHOOTDOWNS.load(Ordering::Relaxed)
}

pub fn stall(t: &Tcb) {
    if let Some(cpu) = sched::running_on(t) {
        request(cpu, REQ_STALL);
    }
}

pub fn kick(cpu: usize) {
    if cpu != cpu_id() && is_online(cpu) {
        arch::smp::send_ipi(cpu);
    }
}

pub fn init_boot(params: &BootParams) {
    HW_IDS.get()[0] = params.boot_cpu;
    ONLINE[0].store(true, Ordering::Release);
    service();
    acquire_all(MAX_CLUSTERS);
}

pub fn start_secondaries(params: &BootParams) {
    let mut index = 1;
    for &hw in params.cpus() {
        if hw == params.boot_cpu {
            continue;
        }
        if index == MAX_CPUS {
            crate::kwarn!("smp: more than {MAX_CPUS} cpus, the rest stay offline");
            break;
        }
        HW_IDS.get()[index] = hw;
        ALIVE.store(false, Ordering::Release);
        if !arch::smp::start(index, hw) {
            crate::kwarn!("smp: cpu {hw:#x} refused to start");
            continue;
        }
        let mut spins = 0;
        while !ALIVE.load(Ordering::Acquire) && spins < START_TIMEOUT {
            core::hint::spin_loop();
            spins += 1;
        }
        if !ALIVE.load(Ordering::Acquire) {
            crate::kwarn!("smp: cpu {hw:#x} did not come up");
            index += 1;
            continue;
        }
        ONLINE[index].store(true, Ordering::Release);
        COUNT.store(index + 1, Ordering::Release);
        index += 1;
    }
    crate::kprintln!("smp: {} cpu(s) online", count());
}

pub fn secondary_main() -> ! {
    crate::object::vspace::reset_local();
    ALIVE.store(true, Ordering::Release);
    enter();
    sched::exit_kernel()
}
