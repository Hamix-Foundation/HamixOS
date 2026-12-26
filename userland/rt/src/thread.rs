use alloc::boxed::Box;
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::cell::{Cell, UnsafeCell};
use core::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use microhx_sys::abi::object::CLUSTER_CPUS;
use microhx_sys::abi::{CPtr, Error, ObjectType};
use microhx_sys::invoke::{
    sched_control_configure_on, tcb_configure, tcb_set_held, tcb_set_sched_params, tcb_set_tls_base, tcb_suspend,
    tcb_write_registers,
};

use crate::space::{self, PAGE_SIZE};
use crate::sync::Mutex;
use crate::tls;

pub const DEFAULT_STACK_SIZE: usize = 64 * 1024;
pub(crate) const SLICE_US: usize = 10_000;

const STACK_ALIGN: usize = 16;

#[cfg(target_arch = "x86_64")]
const ENTRY_STACK_OFFSET: usize = 8;
#[cfg(not(target_arch = "x86_64"))]
const ENTRY_STACK_OFFSET: usize = 0;

#[thread_local]
static CURRENT: Cell<CPtr> = Cell::new(0);

static NEXT_CPU: AtomicUsize = AtomicUsize::new(0);
static IDLE: Mutex<Vec<Parts>> = Mutex::unattached(Vec::new());
static DETACHED: Mutex<Vec<Running>> = Mutex::unattached(Vec::new());
static LIVE: Mutex<Vec<CPtr>> = Mutex::unattached(Vec::new());
static ROUTES: Mutex<Vec<(CPtr, CPtr)>> = Mutex::unattached(Vec::new());

pub fn current_tcb() -> CPtr {
    CURRENT.get()
}

pub(crate) fn set_current(tcb: CPtr) {
    CURRENT.set(tcb);
}

pub(crate) fn init() -> Result<(), Error> {
    IDLE.attach(space::create(ObjectType::Notification, 0)?);
    DETACHED.attach(space::create(ObjectType::Notification, 0)?);
    LIVE.attach(space::create(ObjectType::Notification, 0)?);
    ROUTES.attach(space::create(ObjectType::Notification, 0)?);
    Ok(())
}

struct Parts {
    tcb: CPtr,
    sched: CPtr,
    exit: CPtr,
    ipc_buffer: usize,
    ipc_frame: CPtr,
    stack: usize,
    stack_size: usize,
    guard: usize,
}

const NO_STACK: usize = 0;

impl Parts {
    fn create(stack_size: usize, guard: usize) -> Result<Self, Error> {
        let mut caps = [0; 3];
        for (slot, ty) in caps
            .iter_mut()
            .zip([ObjectType::Tcb, ObjectType::SchedContext, ObjectType::Notification])
        {
            match space::create(ty, 0) {
                Ok(cap) => *slot = cap,
                Err(e) => {
                    caps.iter().filter(|&&c| c != 0).for_each(|&c| {
                        let _ = space::destroy(c);
                    });
                    return Err(e);
                }
            }
        }
        let [tcb, sched, exit] = caps;
        let memory = || -> Result<(usize, CPtr, usize), Error> {
            let ipc_buffer = space::reserve(PAGE_SIZE)?;
            let ipc_frame = space::map_new_page(ipc_buffer)?;
            if stack_size == NO_STACK {
                return Ok((ipc_buffer, ipc_frame, 0));
            }
            let stack = guard + space::reserve(stack_size.checked_add(guard).ok_or(Error::RangeError)?)?;
            space::map_new_pages(stack, stack_size)?;
            Ok((ipc_buffer, ipc_frame, stack))
        };
        match memory() {
            Ok((ipc_buffer, ipc_frame, stack)) => Ok(Self {
                tcb,
                sched,
                exit,
                ipc_buffer,
                ipc_frame,
                stack,
                stack_size,
                guard,
            }),
            Err(e) => {
                caps.iter().for_each(|&c| {
                    let _ = space::destroy(c);
                });
                Err(e)
            }
        }
    }

    fn take(stack_size: usize, guard: usize) -> Result<Self, Error> {
        reap_detached();
        let cached = {
            let mut idle = IDLE.lock();
            idle.iter()
                .position(|p| (p.stack_size, p.guard) == (stack_size, guard))
                .map(|i| idle.swap_remove(i))
        };
        match cached {
            Some(parts) => Ok(parts),
            None => Self::create(stack_size, guard),
        }
    }

    fn retire(self) {
        IDLE.lock().push(self);
    }
}

struct Running {
    parts: Parts,
    stack: core::ops::Range<usize>,
    _tls: tls::Block,
    finished: Arc<AtomicBool>,
}

fn forget_live(tcb: CPtr) {
    let mut live = LIVE.lock();
    if let Some(at) = live.iter().position(|&t| t == tcb) {
        live.swap_remove(at);
    }
}

pub fn default_route(tcb: CPtr) -> CPtr {
    let handler = space::fault_endpoint();
    let mut routes = ROUTES.lock();
    if let Some(&(_, route)) = routes.iter().find(|&&(routed, _)| routed == tcb) {
        return route;
    }
    match crate::paging::route(tcb, handler) {
        Some(route) => {
            routes.push((tcb, route));
            route
        }
        None => handler,
    }
}

pub fn route_all_through_pager(is_watched: impl Fn(CPtr) -> bool) -> Result<(), Error> {
    let live = LIVE.lock();
    live.iter()
        .copied()
        .chain([crate::signal::main_tcb()])
        .filter(|&tcb| !is_watched(tcb))
        .try_for_each(|tcb| space::route_faults(tcb, default_route(tcb)))
}

pub struct Held(Vec<CPtr>);

impl Held {
    pub fn release(self) {
        for &tcb in &self.0 {
            let _ = tcb_set_held(tcb, false);
        }
    }
}

pub fn hold_others() -> Held {
    let me = current_tcb();
    let live = LIVE.lock();
    let main = crate::signal::main_tcb();
    let mut held: Vec<CPtr> = live
        .iter()
        .copied()
        .chain(core::iter::once(main))
        .filter(|&tcb| tcb != me && tcb != 0)
        .collect();
    held.retain(|&tcb| tcb_set_held(tcb, true).is_ok());
    drop(live);
    Held(held)
}

impl Running {
    fn stop(self) {
        forget_live(self.parts.tcb);
        while tcb_suspend(self.parts.tcb).is_err() {}
        crate::cputime::retire(self.parts.sched);
        self.parts.retire();
    }
}

fn reap_detached() {
    let finished: Vec<Running> = {
        let mut detached = DETACHED.lock();
        let mut done = Vec::new();
        let mut i = 0;
        while i < detached.len() {
            if detached[i].finished.load(Ordering::Acquire) {
                done.push(detached.swap_remove(i));
            } else {
                i += 1;
            }
        }
        done
    };
    for r in finished {
        microhx_sys::wait(r.parts.exit);
        r.stop();
    }
}

struct Start {
    body: Box<dyn FnOnce() + Send>,
    tcb: CPtr,
    sched: CPtr,
    exit: CPtr,
    ipc_buffer: usize,
    finished: *const AtomicBool,
}

extern "C" fn thread_entry(start: usize) -> ! {
    let start = unsafe { Box::from_raw(start as *mut Start) };
    let Start {
        body,
        tcb,
        sched,
        exit,
        ipc_buffer,
        finished,
    } = *start;
    microhx_sys::set_ipc_buffer(ipc_buffer);
    CURRENT.set(tcb);
    crate::cputime::own(sched);
    body();
    crate::heap::retire_cache();
    unsafe { (*finished).store(true, Ordering::Release) };
    microhx_sys::signal(exit);
    loop {
        let _ = tcb_suspend(tcb);
    }
}

struct Packet<T> {
    result: UnsafeCell<Option<T>>,
}

unsafe impl<T: Send> Sync for Packet<T> {}
unsafe impl<T: Send> Send for Packet<T> {}

pub struct JoinHandle<T> {
    running: Option<Running>,
    packet: Arc<Packet<T>>,
}

impl<T> JoinHandle<T> {
    pub fn tcb(&self) -> CPtr {
        self.running.as_ref().map_or(0, |r| r.parts.tcb)
    }

    pub fn sched(&self) -> CPtr {
        self.running.as_ref().map_or(0, |r| r.parts.sched)
    }

    pub fn stack(&self) -> core::ops::Range<usize> {
        self.running.as_ref().map_or(0..0, |r| r.stack.clone())
    }

    pub fn join(mut self) -> T {
        let Some(running) = self.running.take() else {
            crate::abort()
        };
        microhx_sys::wait(running.parts.exit);
        running.stop();
        match unsafe { (*self.packet.result.get()).take() } {
            Some(value) => value,
            None => crate::abort(),
        }
    }
}

impl<T> Drop for JoinHandle<T> {
    fn drop(&mut self) {
        if let Some(running) = self.running.take() {
            DETACHED.lock().push(running);
        }
    }
}

#[derive(Clone, Copy)]
pub struct Builder {
    extra_guard: usize,
    stack_size: usize,
    given_stack: Option<(usize, usize)>,
    cpu: Option<usize>,
    priority: Option<usize>,
    fault_endpoint: Option<CPtr>,
    never_held: bool,
}

impl Default for Builder {
    fn default() -> Self {
        Self::new()
    }
}

impl Builder {
    pub const fn new() -> Self {
        Self {
            stack_size: DEFAULT_STACK_SIZE,
            extra_guard: 0,
            given_stack: None,
            cpu: None,
            priority: None,
            fault_endpoint: None,
            never_held: false,
        }
    }

    pub const fn given_stack(mut self, address: usize, bytes: usize) -> Self {
        self.given_stack = Some((address, bytes));
        self
    }

    pub const fn stack_size(mut self, bytes: usize) -> Self {
        self.stack_size = bytes;
        self
    }

    pub const fn guard_size(mut self, bytes: usize) -> Self {
        self.extra_guard = bytes.saturating_sub(PAGE_SIZE);
        self
    }

    pub const fn cpu(mut self, cpu: usize) -> Self {
        self.cpu = Some(cpu);
        self
    }

    pub const fn priority(mut self, priority: usize) -> Self {
        self.priority = Some(priority);
        self
    }

    pub const fn fault_endpoint(mut self, endpoint: CPtr) -> Self {
        self.fault_endpoint = Some(endpoint);
        self
    }

    pub const fn never_held(mut self) -> Self {
        self.never_held = true;
        self
    }

    pub fn spawn<F, T>(self, f: F) -> Result<JoinHandle<T>, Error>
    where
        F: FnOnce() -> T + Send + 'static,
        T: Send + 'static,
    {
        let stack_size = self
            .stack_size
            .max(PAGE_SIZE)
            .checked_next_multiple_of(PAGE_SIZE)
            .ok_or(Error::RangeError)?;
        let guard = self
            .extra_guard
            .checked_next_multiple_of(PAGE_SIZE)
            .ok_or(Error::RangeError)?;
        let everywhere = crate::cputime::every_cpu();
        let allowed = crate::cputime::allowed_cpus(crate::cputime::current()).unwrap_or(everywhere);
        let (cpu, cpus) = match self.cpu {
            Some(cpu) => (cpu, CLUSTER_CPUS),
            None if allowed == everywhere => (NEXT_CPU.fetch_add(1, Ordering::Relaxed) % space::cpus(), CLUSTER_CPUS),
            None => (allowed.trailing_zeros() as usize, allowed),
        };
        let control = space::sched_control(cpu).ok_or(Error::RangeError)?;
        let slice = crate::cputime::slice_us();
        let priority = self.priority.unwrap_or_else(space::priority);
        let tls = tls::Block::new()?;
        let (parts, stack) = match self.given_stack {
            Some((address, bytes)) => {
                let end = address.checked_add(bytes).ok_or(Error::RangeError)?;
                (Parts::take(NO_STACK, 0)?, address..end)
            }
            None => {
                let parts = Parts::take(stack_size, guard)?;
                let start = parts.stack;
                (parts, start..start + stack_size)
            }
        };
        let packet = Arc::new(Packet {
            result: UnsafeCell::new(None),
        });
        let finished = Arc::new(AtomicBool::new(false));
        let result = packet.clone();
        let start = Box::new(Start {
            body: Box::new(move || {
                let value = f();
                unsafe { *result.result.get() = Some(value) };
            }),
            tcb: parts.tcb,
            sched: parts.sched,
            exit: parts.exit,
            ipc_buffer: parts.ipc_buffer,
            finished: Arc::as_ptr(&finished),
        });
        let configured = tcb_configure(
            parts.tcb,
            self.fault_endpoint.unwrap_or_else(space::fault_endpoint),
            space::cnode(),
            space::vspace(),
            parts.ipc_buffer,
            parts.ipc_frame,
        )
        .and_then(|()| sched_control_configure_on(control, parts.sched, slice, slice, 0, 0, cpus))
        .and_then(|()| tcb_set_sched_params(parts.tcb, priority, priority, parts.sched))
        .and_then(|()| tcb_set_tls_base(parts.tcb, tls.pointer()));
        if let Err(e) = configured {
            parts.retire();
            return Err(e);
        }
        let start = Box::into_raw(start);
        let stack_top = (stack.end & !(STACK_ALIGN - 1)) - ENTRY_STACK_OFFSET;
        let entry = thread_entry as extern "C" fn(usize) -> ! as usize;
        if !self.never_held {
            LIVE.lock().push(parts.tcb);
        }
        if self.fault_endpoint.is_none() && crate::paging::pager().is_some() {
            let _ = space::route_faults(parts.tcb, default_route(parts.tcb));
        }
        crate::cputime::join_process(parts.sched);
        crate::cputime::register(parts.sched, if cpus == CLUSTER_CPUS { everywhere } else { cpus });
        if let Err(e) = tcb_write_registers(parts.tcb, true, &[entry, stack_top, start as usize]) {
            forget_live(parts.tcb);
            crate::cputime::retire(parts.sched);
            drop(unsafe { Box::from_raw(start) });
            parts.retire();
            return Err(e);
        }
        Ok(JoinHandle {
            running: Some(Running {
                parts,
                stack,
                _tls: tls,
                finished,
            }),
            packet,
        })
    }
}

pub fn spawn<F, T>(f: F) -> Result<JoinHandle<T>, Error>
where
    F: FnOnce() -> T + Send + 'static,
    T: Send + 'static,
{
    Builder::new().spawn(f)
}

pub(crate) fn locks_are_free() -> bool {
    IDLE.is_free() && DETACHED.is_free() && LIVE.is_free() && ROUTES.is_free()
}

pub(crate) fn become_only(tcb: CPtr) {
    CURRENT.set(tcb);
    core::mem::forget(core::mem::take(&mut *IDLE.lock()));
    core::mem::forget(core::mem::take(&mut *DETACHED.lock()));
    LIVE.lock().clear();
    ROUTES.lock().clear();
}
