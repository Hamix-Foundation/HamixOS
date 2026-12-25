use crate::arch::timer;
use crate::smp::{self, MAX_CPUS};
use crate::sync::Global;

struct Local {
    armed: Option<u64>,
    irqs: usize,
}

static LOCAL: Global<[Local; MAX_CPUS]> = Global::new([const { Local { armed: None, irqs: 0 } }; MAX_CPUS]);
static LEGACY: Global<bool> = Global::new(false);

pub fn configure(cmdline: &str) {
    for arg in cmdline.split_ascii_whitespace() {
        match arg.split_once('=') {
            Some(("clock", "legacy")) => *LEGACY.get() = true,
            Some(("clock", "auto")) => *LEGACY.get() = false,
            Some(("clock", v)) => crate::kwarn!("cmdline: unknown clock '{v}'"),
            _ => {}
        }
    }
}

pub fn legacy() -> bool {
    *LEGACY.get()
}

fn local() -> &'static mut Local {
    &mut LOCAL.get()[smp::cpu_id()]
}

pub fn now() -> u64 {
    timer::now()
}

pub fn frequency() -> u64 {
    timer::frequency()
}

pub fn from_us(us: u64) -> u64 {
    (us as u128 * frequency() as u128 / 1_000_000) as u64
}

pub fn to_us(ticks: u64) -> u64 {
    (ticks as u128 * 1_000_000 / frequency().max(1) as u128) as u64
}

pub fn program(deadline: Option<u64>) {
    let l = local();
    if l.armed != deadline {
        timer::set(deadline);
        l.armed = deadline;
    }
}

pub fn expired() {
    let l = local();
    l.irqs += 1;
    l.armed = None;
    timer::set(None);
}

pub fn armed() -> Option<u64> {
    local().armed
}

pub fn irqs() -> usize {
    local().irqs
}
