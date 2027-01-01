use alloc::sync::Arc;
use alloc::vec::Vec;
use core::cell::{Cell, RefCell};
use core::ffi::{c_int, c_void};
use core::ops::Range;
use core::ptr;
use core::sync::atomic::{AtomicU32, Ordering};

use hxrt::context::{ExitPoint, leave_to, run_catching};
use hxrt::space::PAGE_SIZE;
use hxrt::thread::{Builder, DEFAULT_STACK_SIZE, JoinHandle};

use crate::errno::{EAGAIN, EDEADLK, EINVAL, ENOMEM, ESRCH};
use crate::spin::Spin;

mod cancel;
mod extras;
pub(crate) use extras::join_until;

use cancel::Cancellation;
pub use cancel::testcancel;
pub(crate) use cancel::{deliver_directed, pending as cancel_pending, prepare_wait as prepare_cancellable_wait};

pub const PTHREAD_CREATE_JOINABLE: c_int = 0;
pub const PTHREAD_CREATE_DETACHED: c_int = 1;
pub const PTHREAD_KEYS_MAX: usize = 128;
pub const PTHREAD_DESTRUCTOR_ITERATIONS: usize = 4;
pub const PTHREAD_STACK_MIN: usize = 16384;

pub type PthreadT = usize;
pub type PthreadKeyT = c_int;
pub type StartRoutine = extern "C" fn(*mut c_void) -> *mut c_void;
pub type Destructor = extern "C" fn(*mut c_void);

pub const PTHREAD_SCOPE_SYSTEM: c_int = 0x2;
pub const PTHREAD_SCOPE_PROCESS: c_int = 0;
pub const PTHREAD_INHERIT_SCHED: c_int = 0x4;
pub const PTHREAD_EXPLICIT_SCHED: c_int = 0;
pub const SCHED_FIFO: c_int = 1;
pub const SCHED_OTHER: c_int = 2;
pub const SCHED_RR: c_int = 3;
const NAME_BYTES: usize = 16;
const ONLY_PRIORITY: c_int = 0;

#[repr(C)]
pub struct PthreadAttr {
    stack_size: usize,
    detach_state: u8,
    inherit: u8,
    guard_pages: u16,
    reserved: u32,
    stack_address: usize,
}

const PTHREAD_ATTR_BYTES: usize = 24;
const _: () = assert!(size_of::<PthreadAttr>() == PTHREAD_ATTR_BYTES);

#[repr(C)]
pub struct SchedParam {
    pub sched_priority: c_int,
}

struct Thread {
    handle: Spin<Option<JoinHandle<usize>>>,
    stack: Spin<(usize, usize)>,
    name: Spin<[u8; NAME_BYTES]>,
    cancellation: Cancellation,
    done: AtomicU32,
}

static RUNNING: AtomicU32 = AtomicU32::new(0);

#[thread_local]
static EXIT_POINT: Cell<*const ExitPoint> = Cell::new(ptr::null());

static MAIN_NAME: Spin<[u8; NAME_BYTES]> = Spin::new([0; NAME_BYTES]);

static MAIN: u8 = 0;

#[thread_local]
static CURRENT: Cell<PthreadT> = Cell::new(0);

type ThreadExit = (unsafe extern "C" fn(*mut c_void), *mut c_void);

#[thread_local]
static THREAD_EXITS: RefCell<Vec<ThreadExit>> = RefCell::new(Vec::new());

#[unsafe(no_mangle)]
pub extern "C" fn __cxa_thread_atexit_impl(
    run: unsafe extern "C" fn(*mut c_void),
    object: *mut c_void,
    _dso: *mut c_void,
) -> c_int {
    let mut exits = THREAD_EXITS.borrow_mut();
    match exits.try_reserve(1) {
        Ok(()) => {
            exits.push((run, object));
            0
        }
        Err(_) => ENOMEM,
    }
}

pub fn run_thread_exits() {
    loop {
        let next = THREAD_EXITS.borrow_mut().pop();
        match next {
            Some((run, object)) => unsafe { run(object) },
            None => return,
        }
    }
}

pub(crate) fn current() -> PthreadT {
    match CURRENT.get() {
        0 => &raw const MAIN as PthreadT,
        t => t,
    }
}

fn release(thread: PthreadT) {
    drop(unsafe { Arc::from_raw(thread as *const Thread) });
}

fn take_handle(thread: PthreadT) -> Result<JoinHandle<usize>, c_int> {
    if thread == 0 || thread == &raw const MAIN as PthreadT {
        return Err(ESRCH);
    }
    if thread == current() {
        return Err(EDEADLK);
    }
    let record = unsafe { &*(thread as *const Thread) };
    record.handle.with(Option::take).ok_or(EINVAL)
}

fn thread_exit() {
    run_thread_exits();
    keys::run_destructors();
    cancellation_of(current()).forget_waker();
    crate::dynamic::release_thread();
    crate::park::release();
    if let Some(r) = record(current()) {
        r.done.store(1, Ordering::Release);
        crate::futex::wake_all(&r.done);
    }
    crate::signal::unwatch();
    crate::sync::abandon_held();
    release(CURRENT.replace(0));
}

static MAIN_CANCELLATION: Cancellation = Cancellation::new();

fn cancellation_of<'a>(thread: PthreadT) -> &'a Cancellation {
    match record(thread) {
        Some(r) => &r.cancellation,
        None => &MAIN_CANCELLATION,
    }
}

fn finished_running() {
    if RUNNING.fetch_sub(1, Ordering::AcqRel) == 1 {
        crate::futex::wake_all(&RUNNING);
    }
}

#[derive(Clone, Copy)]
enum Stack {
    Own(usize, usize),
    Given(usize, usize),
}

fn spawn(stack: Stack, start: StartRoutine, arg: usize) -> Result<PthreadT, c_int> {
    let record = Arc::new(Thread {
        handle: Spin::new(None),
        stack: Spin::new((0, 0)),
        name: Spin::new([0; NAME_BYTES]),
        cancellation: Cancellation::new(),
        done: AtomicU32::new(0),
    });
    let own = Arc::into_raw(record.clone()) as PthreadT;
    let builder = match stack {
        Stack::Own(size, guard) => Builder::new().stack_size(size).guard_size(guard),
        Stack::Given(address, size) => Builder::new().given_stack(address, size),
    };
    RUNNING.fetch_add(1, Ordering::AcqRel);
    let mask = crate::signal::calling_thread_mask();
    let spawned = builder.spawn(move || {
        CURRENT.set(own);
        crate::signal::start_thread_with_mask(mask);
        let mut point = ExitPoint::new();
        EXIT_POINT.set(&raw const point);
        let value = unsafe { run_catching(start, arg as *mut c_void, &raw mut point) };
        EXIT_POINT.set(ptr::null());
        if hxrt::signal::on_main_thread() {
            run_thread_exits();
            keys::run_destructors();
            crate::stdlib::exit(0)
        }
        thread_exit();
        finished_running();
        value
    });
    match spawned {
        Ok(handle) => {
            let stack = handle.stack();
            record.stack.with(|s| *s = (stack.start, stack.end - stack.start));
            record.handle.with(|h| *h = Some(handle));
            Ok(Arc::into_raw(record) as PthreadT)
        }
        Err(_) => {
            finished_running();
            release(own);
            Err(EAGAIN)
        }
    }
}

fn wait_until_done(thread: PthreadT) -> Result<(), c_int> {
    if thread == 0 || is_main(thread) {
        return Err(ESRCH);
    }
    if thread == current() {
        return Err(EDEADLK);
    }
    let Some(target) = record(thread) else {
        return Err(ESRCH);
    };
    if target.handle.with(|h| h.is_none()) {
        return Err(EINVAL);
    }
    while target.done.load(Ordering::Acquire) == 0 {
        if let Err(crate::errno::Errno(crate::errno::ECANCELED)) = crate::futex::wait_cancellable(&target.done, 0, None)
        {
            testcancel();
        }
    }
    Ok(())
}

fn wait_for_other_threads() {
    loop {
        let running = RUNNING.load(Ordering::Acquire);
        if running == 0 {
            return;
        }
        let _ = crate::futex::wait_until(&RUNNING, running, None);
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn pthread_exit(value: *mut c_void) -> ! {
    cancel::run_cleanups();
    let point = EXIT_POINT.get();
    if point.is_null() {
        run_thread_exits();
        keys::run_destructors();
        wait_for_other_threads();
        crate::stdlib::exit(0)
    }
    unsafe { leave_to(point, value as usize) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pthread_create(
    out: *mut PthreadT,
    attr: *const PthreadAttr,
    start: StartRoutine,
    arg: *mut c_void,
) -> c_int {
    if out.is_null() {
        return EINVAL;
    }
    let (stack, detach_state) = match unsafe { attr.as_ref() } {
        Some(a) if a.stack_address != 0 => (Stack::Given(a.stack_address, a.stack_size), c_int::from(a.detach_state)),
        Some(a) => (Stack::Own(a.stack_size, a.guard_bytes()), c_int::from(a.detach_state)),
        None => (Stack::Own(DEFAULT_STACK_SIZE, PAGE_SIZE), PTHREAD_CREATE_JOINABLE),
    };
    match spawn(stack, start, arg as usize) {
        Ok(thread) => {
            if detach_state == PTHREAD_CREATE_DETACHED {
                unsafe { pthread_detach(thread) };
            }
            unsafe { out.write(thread) };
            0
        }
        Err(e) => e,
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pthread_join(thread: PthreadT, value: *mut *mut c_void) -> c_int {
    testcancel();
    if let Err(e) = wait_until_done(thread) {
        return e;
    }
    match take_handle(thread) {
        Ok(handle) => {
            let result = handle.join();
            release(thread);
            if !value.is_null() {
                unsafe { value.write(result as *mut c_void) };
            }
            0
        }
        Err(e) => e,
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pthread_detach(thread: PthreadT) -> c_int {
    match take_handle(thread) {
        Ok(handle) => {
            drop(handle);
            release(thread);
            0
        }
        Err(EDEADLK) => EINVAL,
        Err(e) => e,
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn pthread_self() -> PthreadT {
    current()
}

#[unsafe(no_mangle)]
pub extern "C" fn pthread_equal(a: PthreadT, b: PthreadT) -> c_int {
    c_int::from(a == b)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pthread_attr_init(attr: *mut PthreadAttr) -> c_int {
    match unsafe { attr.as_mut() } {
        Some(a) => {
            *a = PthreadAttr {
                stack_size: DEFAULT_STACK_SIZE,
                detach_state: PTHREAD_CREATE_JOINABLE as u8,
                inherit: PTHREAD_INHERIT_SCHED as u8,
                guard_pages: 1,
                reserved: 0,
                stack_address: 0,
            };
            0
        }
        None => EINVAL,
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn pthread_attr_destroy(attr: *mut PthreadAttr) -> c_int {
    if attr.is_null() { EINVAL } else { 0 }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pthread_attr_setstacksize(attr: *mut PthreadAttr, size: usize) -> c_int {
    match unsafe { attr.as_mut() } {
        Some(a) if size >= PTHREAD_STACK_MIN => {
            a.stack_size = size;
            a.stack_address = 0;
            0
        }
        _ => EINVAL,
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pthread_attr_setstack(attr: *mut PthreadAttr, address: *mut c_void, size: usize) -> c_int {
    let start = address as usize;
    let usable = size >= PTHREAD_STACK_MIN && start != 0 && start.checked_add(size).is_some();
    match unsafe { attr.as_mut() } {
        Some(a) if usable => {
            a.stack_address = start;
            a.stack_size = size;
            0
        }
        _ => EINVAL,
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pthread_getattr_np(thread: PthreadT, attr: *mut PthreadAttr) -> c_int {
    match unsafe { pthread_attr_init(attr) } {
        0 => unsafe { pthread_attr_get_np(thread, attr) },
        e => e,
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pthread_attr_getstacksize(attr: *const PthreadAttr, size: *mut usize) -> c_int {
    match (unsafe { attr.as_ref() }, size.is_null()) {
        (Some(a), false) => {
            unsafe { size.write(a.stack_size) };
            0
        }
        _ => EINVAL,
    }
}

impl PthreadAttr {
    fn guard_bytes(&self) -> usize {
        usize::from(self.guard_pages) * PAGE_SIZE
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pthread_attr_setguardsize(attr: *mut PthreadAttr, size: usize) -> c_int {
    match (unsafe { attr.as_mut() }, u16::try_from(size.div_ceil(PAGE_SIZE))) {
        (Some(a), Ok(pages)) => {
            a.guard_pages = pages;
            0
        }
        _ => EINVAL,
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pthread_attr_getguardsize(attr: *const PthreadAttr, size: *mut usize) -> c_int {
    match (unsafe { attr.as_ref() }, size.is_null()) {
        (Some(a), false) => {
            unsafe { size.write(a.guard_bytes()) };
            0
        }
        _ => EINVAL,
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pthread_attr_setdetachstate(attr: *mut PthreadAttr, state: c_int) -> c_int {
    match unsafe { attr.as_mut() } {
        Some(a) if matches!(state, PTHREAD_CREATE_JOINABLE | PTHREAD_CREATE_DETACHED) => {
            a.detach_state = state as u8;
            0
        }
        _ => EINVAL,
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pthread_attr_getdetachstate(attr: *const PthreadAttr, state: *mut c_int) -> c_int {
    match (unsafe { attr.as_ref() }, state.is_null()) {
        (Some(a), false) => {
            unsafe { state.write(c_int::from(a.detach_state)) };
            0
        }
        _ => EINVAL,
    }
}

mod keys {
    use super::*;

    const LIVE: u32 = 1;

    static GENERATIONS: [AtomicU32; PTHREAD_KEYS_MAX] = [const { AtomicU32::new(0) }; PTHREAD_KEYS_MAX];
    pub(super) fn are_quiet() -> bool {
        DESTRUCTORS.is_free()
    }

    static DESTRUCTORS: Spin<[Option<Destructor>; PTHREAD_KEYS_MAX]> = Spin::new([None; PTHREAD_KEYS_MAX]);

    #[derive(Clone, Copy)]
    struct Value {
        generation: u32,
        pointer: *mut c_void,
    }

    const EMPTY: Value = Value {
        generation: 0,
        pointer: ptr::null_mut(),
    };

    #[thread_local]
    static VALUES: [Cell<Value>; PTHREAD_KEYS_MAX] = [const { Cell::new(EMPTY) }; PTHREAD_KEYS_MAX];

    fn live_generation(key: PthreadKeyT) -> Option<(usize, u32)> {
        let index = usize::try_from(key).ok().filter(|&i| i < PTHREAD_KEYS_MAX)?;
        let generation = GENERATIONS[index].load(Ordering::Acquire);
        (generation & LIVE != 0).then_some((index, generation))
    }

    pub fn create(destructor: Option<Destructor>) -> Result<PthreadKeyT, c_int> {
        DESTRUCTORS.with(|d| {
            let index = (0..PTHREAD_KEYS_MAX)
                .find(|&i| GENERATIONS[i].load(Ordering::Relaxed) & LIVE == 0)
                .ok_or(EAGAIN)?;
            d[index] = destructor;
            GENERATIONS[index].fetch_add(1, Ordering::Release);
            Ok(index as PthreadKeyT)
        })
    }

    pub fn delete(key: PthreadKeyT) -> Result<(), c_int> {
        DESTRUCTORS.with(|d| {
            let (index, _) = live_generation(key).ok_or(EINVAL)?;
            d[index] = None;
            GENERATIONS[index].fetch_add(1, Ordering::Release);
            Ok(())
        })
    }

    pub fn get(key: PthreadKeyT) -> *mut c_void {
        match live_generation(key) {
            Some((index, generation)) => {
                let value = VALUES[index].get();
                if value.generation == generation {
                    value.pointer
                } else {
                    ptr::null_mut()
                }
            }
            None => ptr::null_mut(),
        }
    }

    pub fn set(key: PthreadKeyT, pointer: *mut c_void) -> Result<(), c_int> {
        let (index, generation) = live_generation(key).ok_or(EINVAL)?;
        VALUES[index].set(Value { generation, pointer });
        Ok(())
    }

    fn take_pending(index: usize) -> Option<(Destructor, *mut c_void)> {
        let (_, generation) = live_generation(index as PthreadKeyT)?;
        let value = VALUES[index].get();
        if value.generation != generation || value.pointer.is_null() {
            return None;
        }
        let destructor = DESTRUCTORS.with(|d| d[index])?;
        VALUES[index].set(EMPTY);
        Some((destructor, value.pointer))
    }

    pub fn run_destructors() {
        for _ in 0..PTHREAD_DESTRUCTOR_ITERATIONS {
            let mut ran = false;
            for index in 0..PTHREAD_KEYS_MAX {
                if let Some((destructor, pointer)) = take_pending(index) {
                    destructor(pointer);
                    ran = true;
                }
            }
            if !ran {
                return;
            }
        }
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pthread_key_create(key: *mut PthreadKeyT, destructor: Option<Destructor>) -> c_int {
    if key.is_null() {
        return EINVAL;
    }
    match keys::create(destructor) {
        Ok(k) => {
            unsafe { key.write(k) };
            0
        }
        Err(e) => e,
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn pthread_key_delete(key: PthreadKeyT) -> c_int {
    keys::delete(key).err().unwrap_or(0)
}

#[unsafe(no_mangle)]
pub extern "C" fn pthread_getspecific(key: PthreadKeyT) -> *mut c_void {
    keys::get(key)
}

#[unsafe(no_mangle)]
pub extern "C" fn pthread_setspecific(key: PthreadKeyT, value: *const c_void) -> c_int {
    keys::set(key, value.cast_mut()).err().unwrap_or(0)
}

fn is_main(thread: PthreadT) -> bool {
    thread == &raw const MAIN as PthreadT
}

fn record<'a>(thread: PthreadT) -> Option<&'a Thread> {
    (thread != 0 && !is_main(thread)).then(|| unsafe { &*(thread as *const Thread) })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pthread_attr_get_np(thread: PthreadT, attr: *mut PthreadAttr) -> c_int {
    let Some(attr) = (unsafe { attr.as_mut() }) else {
        return EINVAL;
    };
    let Some((address, size)) = stack_of(thread) else {
        return ESRCH;
    };
    attr.stack_address = address;
    attr.stack_size = size;
    attr.detach_state = match record(thread).is_none_or(|record| record.handle.with(|h| h.is_some())) {
        true => PTHREAD_CREATE_JOINABLE as u8,
        false => PTHREAD_CREATE_DETACHED as u8,
    };
    0
}

fn stack_of(thread: PthreadT) -> Option<(usize, usize)> {
    match is_main(thread) {
        true => hxrt::start_info().map(|start| {
            let stack = hxrt::main_stack(start);
            (stack.start, stack.len())
        }),
        false => record(thread).map(|record| record.stack.with(|s| *s)),
    }
}

pub(crate) fn own_stack() -> Range<usize> {
    stack_of(current()).map_or(0..0, |(address, size)| address..address + size)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pthread_attr_getstack(
    attr: *const PthreadAttr,
    address: *mut *mut c_void,
    size: *mut usize,
) -> c_int {
    match (unsafe { attr.as_ref() }, address.is_null() || size.is_null()) {
        (Some(a), false) => {
            unsafe {
                address.write(a.stack_address as *mut c_void);
                size.write(a.stack_size);
            }
            0
        }
        _ => EINVAL,
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pthread_attr_setscope(attr: *mut PthreadAttr, scope: c_int) -> c_int {
    match (attr.is_null(), scope) {
        (true, _) => EINVAL,
        (false, PTHREAD_SCOPE_SYSTEM) => 0,
        (false, PTHREAD_SCOPE_PROCESS) => crate::errno::ENOTSUP,
        _ => EINVAL,
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pthread_attr_getscope(attr: *const PthreadAttr, scope: *mut c_int) -> c_int {
    match attr.is_null() || scope.is_null() {
        true => EINVAL,
        false => {
            unsafe { scope.write(PTHREAD_SCOPE_SYSTEM) };
            0
        }
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pthread_attr_setinheritsched(attr: *mut PthreadAttr, inherit: c_int) -> c_int {
    match unsafe { attr.as_mut() } {
        Some(a) if matches!(inherit, PTHREAD_INHERIT_SCHED | PTHREAD_EXPLICIT_SCHED) => {
            a.inherit = inherit as u8;
            0
        }
        _ => EINVAL,
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pthread_attr_getinheritsched(attr: *const PthreadAttr, inherit: *mut c_int) -> c_int {
    match (unsafe { attr.as_ref() }, inherit.is_null()) {
        (Some(a), false) => {
            unsafe { inherit.write(c_int::from(a.inherit)) };
            0
        }
        _ => EINVAL,
    }
}

fn supported(policy: c_int, param: *const SchedParam) -> c_int {
    match unsafe { param.as_ref() } {
        None => EINVAL,
        Some(p) if policy == SCHED_OTHER && p.sched_priority == ONLY_PRIORITY => 0,
        Some(_) if matches!(policy, SCHED_FIFO | SCHED_OTHER | SCHED_RR) => crate::errno::ENOTSUP,
        Some(_) => EINVAL,
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pthread_attr_setschedpolicy(attr: *mut PthreadAttr, policy: c_int) -> c_int {
    let only = SchedParam {
        sched_priority: ONLY_PRIORITY,
    };
    match attr.is_null() {
        true => EINVAL,
        false => supported(policy, &only),
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pthread_attr_getschedpolicy(attr: *const PthreadAttr, policy: *mut c_int) -> c_int {
    match attr.is_null() || policy.is_null() {
        true => EINVAL,
        false => {
            unsafe { policy.write(SCHED_OTHER) };
            0
        }
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pthread_attr_setschedparam(attr: *mut PthreadAttr, param: *const SchedParam) -> c_int {
    match attr.is_null() {
        true => EINVAL,
        false => supported(SCHED_OTHER, param),
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pthread_attr_getschedparam(attr: *const PthreadAttr, param: *mut SchedParam) -> c_int {
    match attr.is_null() || param.is_null() {
        true => EINVAL,
        false => {
            unsafe {
                param.write(SchedParam {
                    sched_priority: ONLY_PRIORITY,
                })
            };
            0
        }
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pthread_setschedparam(_thread: PthreadT, policy: c_int, param: *const SchedParam) -> c_int {
    supported(policy, param)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pthread_getschedparam(_thread: PthreadT, policy: *mut c_int, param: *mut SchedParam) -> c_int {
    if policy.is_null() || param.is_null() {
        return EINVAL;
    }
    unsafe {
        policy.write(SCHED_OTHER);
        param.write(SchedParam {
            sched_priority: ONLY_PRIORITY,
        });
    }
    0
}

#[unsafe(no_mangle)]
pub extern "C" fn sched_get_priority_min(policy: c_int) -> c_int {
    match policy {
        SCHED_FIFO | SCHED_OTHER | SCHED_RR => ONLY_PRIORITY,
        _ => crate::errno::status(Err(crate::errno::Errno(EINVAL))),
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn sched_get_priority_max(policy: c_int) -> c_int {
    sched_get_priority_min(policy)
}

fn name_slot<R>(thread: PthreadT, f: impl FnOnce(&mut [u8; NAME_BYTES]) -> R) -> Result<R, c_int> {
    match (is_main(thread), record(thread)) {
        (true, _) => Ok(MAIN_NAME.with(f)),
        (false, Some(r)) => Ok(r.name.with(f)),
        (false, None) => Err(ESRCH),
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pthread_set_name_np(thread: PthreadT, name: *const core::ffi::c_char) {
    unsafe { pthread_setname_np(thread, name) };
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pthread_setname_np(thread: PthreadT, name: *const core::ffi::c_char) -> c_int {
    if name.is_null() {
        return EINVAL;
    }
    let text = unsafe { core::ffi::CStr::from_ptr(name) }.to_bytes();
    if text.len() >= NAME_BYTES {
        return crate::errno::ERANGE;
    }
    name_slot(thread, |slot| {
        *slot = [0; NAME_BYTES];
        slot[..text.len()].copy_from_slice(text);
    })
    .map_or_else(|e| e, |()| 0)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pthread_getname_np(thread: PthreadT, out: *mut core::ffi::c_char, size: usize) -> c_int {
    if out.is_null() || size == 0 {
        return EINVAL;
    }
    let name = match name_slot(thread, |slot| *slot) {
        Ok(n) => n,
        Err(e) => return e,
    };
    let len = name.iter().position(|&b| b == 0).unwrap_or(NAME_BYTES);
    if len >= size {
        return crate::errno::ERANGE;
    }
    unsafe {
        ptr::copy_nonoverlapping(name.as_ptr(), out.cast::<u8>(), len);
        *out.add(len) = 0;
    }
    0
}

pub(crate) fn direct_to(thread: PthreadT, signals: u64) {
    crate::event::signal_caught(signals.trailing_zeros() as c_int);
    cancellation_of(thread).direct(signals);
}

pub(crate) fn directed_to(thread: PthreadT) -> u64 {
    cancellation_of(thread).directed_signals()
}

pub(crate) fn take_directed(thread: PthreadT, signal: u64) -> bool {
    cancellation_of(thread).take_directed(signal)
}

pub(crate) fn wants_interrupting(thread: PthreadT) -> bool {
    cancellation_of(thread).wants_interrupting()
}

pub(crate) fn interrupted(thread: PthreadT) {
    cancellation_of(thread).interrupted();
}

pub(crate) fn directed_signals() -> u64 {
    cancellation_of(current()).directed_signals()
}

fn direct(thread: PthreadT, number: c_int) -> c_int {
    match crate::signal::checked(number) {
        Err(crate::errno::Errno(e)) => e,
        Ok(n) if crate::signal::is_caught(n) => {
            direct_to(thread, crate::signal::bit(n));
            crate::signal::wake_signal_thread();
            crate::event::wake_signal_watchers();
            0
        }
        Ok(_) => match crate::signal::kill(crate::unistd::getpid(), number) {
            0 => 0,
            _ => crate::errno::get(),
        },
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn pthread_kill(thread: PthreadT, number: c_int) -> c_int {
    if thread != current() && !is_main(thread) && record(thread).is_none() {
        return ESRCH;
    }
    if number == 0 {
        return 0;
    }
    let sent = match (thread == current(), is_main(thread)) {
        (true, _) => crate::signal::raise(number),
        (false, true) => crate::signal::kill(crate::unistd::getpid(), number),
        (false, false) => return direct(thread, number),
    };
    match sent {
        0 => 0,
        _ => crate::errno::get(),
    }
}

pub(crate) fn is_quiet() -> bool {
    keys::are_quiet()
}

pub(crate) fn become_only() {
    RUNNING.store(0, Ordering::Release);
    EXIT_POINT.set(ptr::null());
    cancellation_of(current()).forget_waker();
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pthread_getcpuclockid(thread: PthreadT, clock: *mut crate::time::ClockId) -> c_int {
    match (thread == current(), clock.is_null()) {
        (_, true) => EINVAL,
        (true, false) => {
            unsafe { clock.write(crate::time::CLOCK_THREAD_CPUTIME_ID) };
            0
        }
        (false, false) => crate::errno::ENOTSUP,
    }
}
