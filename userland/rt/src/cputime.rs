use alloc::vec::Vec;
use core::cell::Cell;
use core::sync::atomic::{AtomicU64, AtomicUsize, Ordering};

use microhx_sys::abi::{CPtr, Error};
use microhx_sys::invoke::{sched_context_consumed, sched_context_set_account, sched_control_configure_on};

use crate::sync::Mutex;
use crate::thread::SLICE_US;

struct Account {
    sched: CPtr,
    us: u64,
    cpus: usize,
}

impl Account {
    fn configure(&mut self, cpus: usize) -> Result<(), Error> {
        let control = crate::space::sched_control(cpus.trailing_zeros() as usize).ok_or(Error::RangeError)?;
        let slice = slice_us();
        self.sample();
        sched_control_configure_on(control, self.sched, slice, slice, 0, 0, cpus)
    }

    fn sample(&mut self) -> u64 {
        if let Ok(us) = sched_context_consumed(self.sched) {
            self.us = self.us.saturating_add(us as u64);
        }
        self.us
    }
}

#[thread_local]
static OWN: Cell<CPtr> = Cell::new(0);

static ACCOUNTS: Mutex<Vec<Account>> = Mutex::unattached(Vec::new());
static FINISHED_US: AtomicU64 = AtomicU64::new(0);
static SLICE: AtomicUsize = AtomicUsize::new(SLICE_US);
static PROCESS: AtomicUsize = AtomicUsize::new(0);

pub(crate) fn init() -> Result<(), microhx_sys::abi::Error> {
    ACCOUNTS.attach(crate::space::create(microhx_sys::abi::ObjectType::Notification, 0)?);
    Ok(())
}

pub(crate) fn register(sched: CPtr, allowed: usize) {
    if sched == 0 {
        return;
    }
    let mut accounts = ACCOUNTS.lock();
    if let Some(account) = accounts.iter_mut().find(|a| a.sched == sched) {
        account.sample();
        account.us = 0;
        account.cpus = allowed;
        return;
    }
    let _ = sched_context_consumed(sched);
    accounts.push(Account {
        sched,
        us: 0,
        cpus: allowed,
    });
}

pub(crate) fn lead(sched: CPtr) {
    PROCESS.store(sched, Ordering::Relaxed);
}

pub(crate) fn join_process(sched: CPtr) {
    let process = PROCESS.load(Ordering::Relaxed);
    if process != 0 && process != sched {
        let _ = sched_context_set_account(sched, process);
    }
}

pub(crate) fn own(sched: CPtr) {
    OWN.set(sched);
}

pub(crate) fn retire(sched: CPtr) {
    let mut accounts = ACCOUNTS.lock();
    if let Some(at) = accounts.iter().position(|a| a.sched == sched) {
        let mut account = accounts.swap_remove(at);
        FINISHED_US.fetch_add(account.sample(), Ordering::Relaxed);
    }
}

pub fn current() -> CPtr {
    OWN.get()
}

pub fn first() -> CPtr {
    PROCESS.load(Ordering::Relaxed)
}

pub fn allowed_cpus(sched: CPtr) -> Option<usize> {
    let accounts = ACCOUNTS.lock();
    accounts.iter().find(|a| a.sched == sched).map(|a| a.cpus)
}

pub fn allow_cpus(sched: CPtr, cpus: usize) -> Result<(), Error> {
    if cpus == 0 || cpus & !every_cpu() != 0 {
        return Err(Error::InvalidArgument);
    }
    let mut accounts = ACCOUNTS.lock();
    let account = accounts
        .iter_mut()
        .find(|a| a.sched == sched)
        .ok_or(Error::InvalidArgument)?;
    account.configure(cpus)?;
    account.cpus = cpus;
    Ok(())
}

pub(crate) fn slice_us() -> usize {
    SLICE.load(Ordering::Relaxed)
}

pub fn scale_slices(numerator: usize, denominator: usize) -> Result<(), Error> {
    let mut accounts = ACCOUNTS.lock();
    SLICE.store(SLICE_US * numerator / denominator, Ordering::Relaxed);
    accounts
        .iter_mut()
        .try_for_each(|account| account.configure(account.cpus))
}

pub fn every_cpu() -> usize {
    match crate::space::cpus() as u32 {
        usize::BITS.. => usize::MAX,
        cpus => (1 << cpus) - 1,
    }
}

pub fn thread_us() -> Option<u64> {
    let own = OWN.get();
    let mut accounts = ACCOUNTS.lock();
    accounts.iter_mut().find(|a| a.sched == own).map(Account::sample)
}

pub fn process_us() -> u64 {
    let mut accounts = ACCOUNTS.lock();
    let live: u64 = accounts.iter_mut().map(Account::sample).sum();
    FINISHED_US.load(Ordering::Relaxed).saturating_add(live)
}

pub(crate) fn locks_are_free() -> bool {
    ACCOUNTS.is_free()
}

pub(crate) fn start_over(sched: CPtr) {
    ACCOUNTS.lock().clear();
    FINISHED_US.store(0, Ordering::Relaxed);
    lead(sched);
    own(sched);
    register(sched, every_cpu());
}
