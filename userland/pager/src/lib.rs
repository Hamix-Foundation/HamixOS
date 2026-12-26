#![no_std]

extern crate alloc;

mod table;
mod worker;

use alloc::boxed::Box;
use core::ops::Range;
use core::ptr::null_mut;
use core::sync::atomic::{AtomicBool, AtomicPtr, AtomicU8, AtomicUsize, Ordering};

use hxproto::proc::msg::lend_memory;
use hxproto::transport::Bulk;
use hxproto::{Cap, REPLY, Request, proc, swap};
use hxrt::ipc::{Endpoint, Notification, Reply};
use hxrt::paging::{self, Pager};
use hxrt::space::{self, LARGE_PAGE_SIZE, Unlocked};
use hxrt::sys::abi::{CPtr, Error, Rights};
use hxrt::sys::invoke::tcb_bind_notification;
use hxrt::thread::{self, Builder};
use hxrt::time::Timer;

use table::{Lease, RESIDENT, Table};
use worker::{Tools, Worker};

const LEASE_BITS: u8 = LARGE_PAGE_SIZE.trailing_zeros() as u8;
const FALLBACK_SHIFT: u32 = 32;
const TCB_MASK: usize = (1 << FALLBACK_SHIFT) - 1;
const TICK: usize = 1;
const POKE: usize = 2;
const PAUSE: usize = 4;
const DONE_EVICTED: u8 = 0;
const DONE_WAITED: u8 = 1;
const DONE_FULL: u8 = 2;
const ATTEMPTS: usize = 100;
const ATTEMPTS_WHEN_FULL: usize = 4;
const STACK_BYTES: usize = 32 * 1024;
const FIRST_LEASE: u64 = 1;
const TRIAL_LEASE: u64 = 0;

struct Connection {
    session: CPtr,
    bulk: Bulk,
}

struct Shared {
    table: Table,
    endpoint: AtomicUsize,
    service: AtomicUsize,
    poke: AtomicUsize,
    pause: AtomicUsize,
    done: AtomicUsize,
    paused: AtomicUsize,
    outcome: AtomicU8,
    is_whole: AtomicBool,
    is_open: AtomicBool,
    pins_new: AtomicBool,
    holds: AtomicUsize,
    connection: AtomicPtr<Connection>,
}

static SHARED: Shared = Shared {
    table: Table::new(),
    endpoint: AtomicUsize::new(0),
    service: AtomicUsize::new(0),
    poke: AtomicUsize::new(0),
    pause: AtomicUsize::new(0),
    done: AtomicUsize::new(0),
    paused: AtomicUsize::new(0),
    outcome: AtomicU8::new(DONE_WAITED),
    is_whole: AtomicBool::new(false),
    is_open: AtomicBool::new(false),
    pins_new: AtomicBool::new(false),
    holds: AtomicUsize::new(0),
    connection: AtomicPtr::new(null_mut()),
};

static PAGER: Pager = Pager { extend, route };

impl Shared {
    fn answer_poke(&self, outcome: u8) {
        self.outcome.store(outcome, Ordering::Release);
    }

    fn answer_pause(&self, is_whole: bool) {
        self.is_whole.store(is_whole, Ordering::Release);
    }

    fn is_running(&self) -> bool {
        self.is_open.load(Ordering::Acquire)
    }
}

fn is_paused() -> bool {
    SHARED.holds.load(Ordering::Acquire) != 0
}

fn lend(service: CPtr, cnode: CPtr, slot: CPtr, id: u64, urgent: bool) -> bool {
    let words = [usize::from(LEASE_BITS), id as usize, usize::from(urgent)];
    space::receive_lease(service, cnode, slot, lend_memory::ORDINAL, words) == Some(REPLY)
}

fn route(tcb: CPtr, handler: CPtr) -> Result<CPtr, Error> {
    let badge = handler << FALLBACK_SHIFT | tcb;
    Endpoint(SHARED.endpoint.load(Ordering::Acquire))
        .mint(Rights::ALL, badge)
        .map(|route| route.0)
}

fn ask_for_room() -> u8 {
    Notification(SHARED.poke.load(Ordering::Acquire)).signal();
    Notification(SHARED.done.load(Ordering::Acquire)).wait();
    SHARED.outcome.load(Ordering::Acquire)
}

fn borrow(slot: CPtr, id: u64) -> Result<(), Error> {
    let (service, cnode) = (SHARED.service.load(Ordering::Acquire), space::cnode());
    let mut refusals = 0;
    for _ in 0..ATTEMPTS {
        if lend(service, cnode, slot, id, false) {
            return Ok(());
        }
        refusals += usize::from(ask_for_room() == DONE_FULL);
        if refusals == ATTEMPTS_WHEN_FULL {
            break;
        }
    }
    Err(Error::NotEnoughMemory)
}

fn map_leased(lease: Lease, va: usize) -> Result<(), Error> {
    borrow(lease.untyped, lease.id)?;
    space::map_leased_page(lease.untyped, lease.frame, va).inspect_err(|_| {
        let service = proc::Client::adopt(Endpoint(SHARED.service.load(Ordering::Acquire)));
        let _ = service.reclaim_memory(lease.id);
    })
}

fn new_lease(id: u64) -> Result<Lease, Error> {
    let untyped = space::alloc_slot()?;
    match space::alloc_slot() {
        Ok(frame) => Ok(Lease { untyped, frame, id }),
        Err(e) => {
            space::free_slot(untyped);
            Err(e)
        }
    }
}

fn forget_lease(lease: Lease) {
    space::free_slot(lease.untyped);
    space::free_slot(lease.frame);
}

fn extend(va: usize) -> Result<(), Error> {
    if !SHARED.is_running() {
        return space::map_new_large_page(va).map(drop);
    }
    hxrt::ipc::keeping_message(|| {
        let index = SHARED.table.place(va)?;
        let page = SHARED.table.entry(index).ok_or(Error::RangeError)?;
        let lease = new_lease(index as u64 + FIRST_LEASE)?;
        map_leased(lease, va).inspect_err(|_| forget_lease(lease))?;
        page.set_lease(lease);
        page.set_pinned(SHARED.pins_new.load(Ordering::Relaxed));
        page.set_state(RESIDENT);
        SHARED.table.publish(index);
        Ok(())
    })
}

fn window() -> Result<usize, Error> {
    let start = space::reserve(2 * LARGE_PAGE_SIZE)?.next_multiple_of(LARGE_PAGE_SIZE);
    let lease = new_lease(TRIAL_LEASE)?;
    let (service, cnode) = (SHARED.service.load(Ordering::Acquire), space::cnode());
    let is_lent = lend(service, cnode, lease.untyped, lease.id, false);
    let tried = match is_lent {
        true => space::map_leased_page(lease.untyped, lease.frame, start),
        false => Err(Error::NotEnoughMemory),
    };
    if is_lent {
        let _ = proc::Client::adopt(Endpoint(service)).reclaim_memory(lease.id);
    }
    forget_lease(lease);
    tried.map(|()| start)
}

fn connect() -> Option<(swap::Client, Connection)> {
    let service = swap::Client::connect(Endpoint(hxrt::lookup(swap::SERVICE)?)).ok()?;
    let Ok(Cap::Slot(session)) = service.session() else {
        return None;
    };
    let client = swap::Client::adopt(Endpoint(session));
    match Bulk::receive_shared(|index| client.window_page(index)) {
        Ok(bulk) => Some((client, Connection { session, bulk })),
        Err(_) => {
            let _ = space::destroy(session);
            None
        }
    }
}

fn launch(service: CPtr) -> Result<(), Error> {
    SHARED.service.store(service, Ordering::Release);
    let (swap, connection) = connect().ok_or(Error::IllegalOperation)?;
    let connection = Box::into_raw(Box::new(connection));
    SHARED.connection.store(connection, Ordering::Release);
    SHARED.table.reserve()?;
    let bound = Notification::new()?;
    let endpoint = Endpoint::new()?;
    let nap = Notification::new()?;
    let (done, paused) = (Notification::new()?, Notification::new()?);
    let tools = Tools {
        endpoint,
        reply: Reply::new()?,
        timer: Timer::new(bound.mint(TICK)?)?,
        nap,
        nap_timer: Timer::new(nap)?,
        done,
        paused,
        unlocked: Unlocked::new().ok_or(Error::IllegalOperation)?,
        swap,
        proc: proc::Client::adopt(Endpoint(service)),
        window: window()?,
        handler: space::fault_endpoint(),
    };
    SHARED.endpoint.store(endpoint.0, Ordering::Release);
    SHARED.poke.store(bound.mint(POKE)?.0, Ordering::Release);
    SHARED.pause.store(bound.mint(PAUSE)?.0, Ordering::Release);
    SHARED.done.store(done.0, Ordering::Release);
    SHARED.paused.store(paused.0, Ordering::Release);
    let bulk = unsafe { &mut (*connection).bulk };
    let worker = Worker::new(tools, bulk);
    Builder::new()
        .stack_size(STACK_BYTES)
        .fault_endpoint(space::fault_endpoint())
        .never_held()
        .spawn(move || {
            if tcb_bind_notification(thread::current_tcb(), bound.0).is_ok() {
                worker.run()
            }
        })
        .map(drop)
}

pub fn start(service: CPtr, reroute: impl FnOnce() -> Result<(), Error>) -> bool {
    if hxrt::lookup(swap::SERVICE).is_none() || launch(service).is_err() {
        return false;
    }
    paging::install(&PAGER);
    let is_routed = reroute().is_ok();
    SHARED.is_open.store(is_routed, Ordering::Release);
    is_routed
}

pub struct Hold(());

pub fn hold() -> Option<Hold> {
    SHARED.holds.fetch_add(1, Ordering::AcqRel);
    let hold = Hold(());
    if !SHARED.is_running() {
        return Some(hold);
    }
    Notification(SHARED.pause.load(Ordering::Acquire)).signal();
    Notification(SHARED.paused.load(Ordering::Acquire)).wait();
    SHARED.is_whole.load(Ordering::Acquire).then_some(hold)
}

impl Drop for Hold {
    fn drop(&mut self) {
        SHARED.holds.fetch_sub(1, Ordering::AcqRel);
    }
}

pub fn become_child() {
    paging::uninstall();
    SHARED.is_open.store(false, Ordering::Release);
    SHARED.table.clear();
    SHARED.pins_new.store(false, Ordering::Release);
    hxrt::heap::forget_growth();
    let connection = SHARED.connection.swap(null_mut(), Ordering::AcqRel);
    if !connection.is_null() {
        let connection = unsafe { Box::from_raw(connection) };
        let _ = space::destroy(connection.session);
    }
}

pub fn manages(address: usize) -> bool {
    let page = SHARED
        .table
        .index_of(address)
        .and_then(|index| SHARED.table.entry(index));
    page.is_some_and(|page| page.state() != 0)
}

pub fn set_pinned(bytes: Range<usize>, pinned: bool) {
    for index in SHARED.table.indices(bytes) {
        let Some(page) = SHARED.table.entry(index) else {
            continue;
        };
        page.set_pinned(pinned);
        if pinned {
            unsafe { core::ptr::read_volatile(SHARED.table.address(index) as *const u8) };
        }
    }
}

pub fn pin_all(now: bool, later: bool) {
    SHARED.pins_new.store(later, Ordering::Release);
    if now {
        set_pinned(0..usize::MAX, true);
    }
}

pub fn unpin_all() {
    SHARED.pins_new.store(false, Ordering::Release);
    set_pinned(0..usize::MAX, false);
}
