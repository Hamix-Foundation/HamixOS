use alloc::vec::Vec;
use core::cell::Cell;
use core::ffi::{c_char, c_int, c_uint, c_void};
use core::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};

use hxproto::Cap;
use hxproto::proc::Error as ProcError;
use hxproto::proc::signal::{self as numbers, Default, SIGABRT, SIGALRM, SIGCHLD, SIGCONT, SIGKILL, SIGPIPE, SIGSTOP};
use hxproto::proc::{RUNNING_AGAIN, ReceivedSignal};
use hxrt::ipc::{Notification, Reply};
use hxrt::signal::{begin_interrupt, defer, end_interrupt, main_tcb, on_main_thread};
use hxrt::sys::abi::object::redirect::SP_BELOW;
use hxrt::sys::abi::{CPtr, Error, MessageInfo, ObjectType, Syscall};
use hxrt::sys::invoke::{
    MAX_FRAME_REGS, Redirected, tcb_bind_notification, tcb_read_registers, tcb_redirect, tcb_resume, tcb_suspend,
    tcb_write_registers, timer_arm, timer_cancel, timer_read, timer_set_notification,
};
use hxrt::thread::Held;
use hxrt::{space, thread, time};

use crate::errno::{self, EINTR, EINVAL, ENOMEM, ENOTSUP, ESRCH, Errno};
use crate::spin::Spin;
use crate::state;
use origin::Origin;

mod altstack;
mod faults;
mod itimer;
mod origin;
pub(crate) mod sets;
pub mod signalfd;
mod trampoline;
mod waiting;

pub(crate) use faults::unwatch;

pub(crate) use altstack::alternate_stack;
pub use altstack::{MINSIGSTKSZ, SIGSTKSZ, SS_DISABLE, SS_ONSTACK, StackT, sigaltstack};
pub use itimer::{ITIMER_PROF, ITIMER_REAL, ITIMER_VIRTUAL, Itimerval, getitimer, setitimer};

pub const SIG_DFL: usize = 0;
pub const SIG_IGN: usize = 1;
pub const SIG_ERR: usize = usize::MAX;
pub const SIG_BLOCK: c_int = 1;
pub const SIG_UNBLOCK: c_int = 2;
pub const SIG_SETMASK: c_int = 3;
pub const SA_ONSTACK: c_int = 0x1;
pub const SA_RESTART: c_int = 0x2;
pub const SA_RESETHAND: c_int = 0x4;
pub const SA_NOCLDSTOP: c_int = 0x8;
pub const SA_NODEFER: c_int = 0x10;
pub const SA_NOCLDWAIT: c_int = 0x20;
pub const SA_SIGINFO: c_int = 0x40;
pub const SI_NOINFO: c_int = 0;
pub const SI_USER: c_int = 0x10001;
pub const SI_QUEUE: c_int = 0x10002;
pub const SI_KERNEL: c_int = 0x10006;
pub const SI_TIMER: c_int = 0x10003;
pub const NSIG: usize = numbers::LAST as usize + 1;

const KNOWN_FLAGS: c_int =
    SA_ONSTACK | SA_RESTART | SA_RESETHAND | SA_NOCLDSTOP | SA_NOCLDWAIT | SA_NODEFER | SA_SIGINFO;
const ALL: u64 = ((1 << NSIG) - 1) & !1;
const UNBLOCKABLE: u64 = 1 << SIGKILL | 1 << SIGSTOP;
const SIGRETURN: usize = 64;
const PROC_BADGE: usize = 1;
const ALARM_BADGE: usize = 2;
const RED_ZONE: usize = 128;
const STACK_REGISTER: usize = 1;
const STACK_ALIGN: usize = 16;
const IDLE: usize = 0;
const STARTING: usize = 1;
const READY: usize = 2;

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct SigSet {
    bits: [u32; 4],
}

impl SigSet {
    pub(crate) fn mask(self) -> u64 {
        (u64::from(self.bits[0]) << 1) & ALL
    }

    pub(crate) fn from_low_word(word: u32) -> Self {
        Self { bits: [word, 0, 0, 0] }
    }

    pub(crate) fn low_word(self) -> u32 {
        self.bits[0]
    }

    fn of(mask: u64) -> Self {
        Self {
            bits: [(mask >> 1) as u32, 0, 0, 0],
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct SigInfo {
    pub si_signo: c_int,
    pub si_errno: c_int,
    pub si_code: c_int,
    pub si_pid: c_int,
    pub si_uid: c_uint,
    pub si_status: c_int,
    pub si_addr: *mut c_void,
    pub si_value: usize,
    reason: [u64; 5],
}

impl SigInfo {
    pub(crate) fn empty() -> Self {
        Self::new(0, Origin::UNKNOWN)
    }

    pub(crate) fn of_child(number: u8, report: &hxproto::proc::ChildReport) -> Self {
        let received = hxproto::proc::ReceivedSignal {
            number,
            how: report.how,
            pid: report.pid,
            uid: report.uid,
            code: report.code,
            more: false,
        };
        Self::new(number, Origin::received(&received))
    }

    fn new(number: u8, origin: Origin) -> Self {
        Self {
            si_signo: c_int::from(number),
            si_errno: 0,
            si_code: origin.code,
            si_pid: origin.pid,
            si_uid: origin.uid,
            si_status: origin.status,
            si_addr: core::ptr::null_mut(),
            si_value: origin.value,
            reason: [0; 5],
        }
    }
}

#[repr(C)]
pub struct SigAction {
    pub sa_handler: usize,
    pub sa_flags: c_int,
    pub sa_mask: SigSet,
}

#[derive(Clone, Copy)]
struct Action {
    handler: usize,
    flags: c_int,
    mask: u64,
}

const DEFAULT_ACTION: Action = Action {
    handler: SIG_DFL,
    flags: 0,
    mask: 0,
};

struct Actions(Spin<[Action; NSIG]>);

impl Actions {
    fn with<R>(&self, f: impl FnOnce(&mut [Action; NSIG]) -> R) -> R {
        self.0.with(f)
    }

    fn get(&self, number: u8) -> Action {
        self.with(|t| t[usize::from(number)])
    }
}

#[repr(C, align(16))]
pub struct Frame {
    fp: [u8; trampoline::FP_BYTES],
    call_number: usize,
    endpoint: CPtr,
    info: usize,
    regs: [usize; MAX_FRAME_REGS],
    count: usize,
    number: u8,
    flags: c_int,
    handler: usize,
    saved_mask: u64,
    siginfo: SigInfo,
}

const FRAME_SPACE: usize = (size_of::<Frame>() + RED_ZONE).next_multiple_of(STACK_ALIGN);

struct Runtime {
    suspend: CPtr,
    timer: CPtr,
}

static ACTIONS: Actions = Actions(Spin::new([DEFAULT_ACTION; NSIG]));
static MASK: AtomicU64 = AtomicU64::new(0);

#[thread_local]
static THREAD_MASK: AtomicU64 = AtomicU64::new(0);

fn own_mask() -> &'static AtomicU64 {
    let own = &raw const THREAD_MASK;
    match on_main_thread() {
        true => &MASK,
        false => unsafe { &*own },
    }
}

pub fn calling_thread_mask() -> u64 {
    own_mask().load(Ordering::Acquire)
}

pub fn start_thread_with_mask(mask: u64) {
    let own = own_mask();
    own.store(mask & ALL & !UNBLOCKABLE, Ordering::Release);
    faults::watch(own, altstack::of_caller(), ENDPOINT.load(Ordering::Acquire));
}

fn changed(old: u64, how: c_int, wanted: u64) -> u64 {
    match how {
        SIG_BLOCK => old | wanted,
        SIG_UNBLOCK => old & !wanted,
        _ => wanted,
    }
}
static COLLECTING: AtomicUsize = AtomicUsize::new(0);
static PENDING: AtomicU64 = AtomicU64::new(0);
static DELIVERIES: AtomicU64 = AtomicU64::new(0);
static CATCHES: AtomicBool = AtomicBool::new(false);
#[thread_local]
static RESTART: Cell<bool> = Cell::new(false);
static SERVING: AtomicBool = AtomicBool::new(false);
static STAGE: AtomicUsize = AtomicUsize::new(IDLE);
static SUSPEND: AtomicUsize = AtomicUsize::new(0);
static TIMER: AtomicUsize = AtomicUsize::new(0);
static BOUND: AtomicUsize = AtomicUsize::new(0);
static FROM_TIMER: AtomicU64 = AtomicU64::new(0);
static TIMER_VALUES: [AtomicUsize; NSIG] = [const { AtomicUsize::new(0) }; NSIG];
static SERVICE: AtomicUsize = AtomicUsize::new(0);
static QUIET_STOPS: AtomicBool = AtomicBool::new(false);
static DISCARDS_CHILDREN: AtomicBool = AtomicBool::new(false);
static STOPS: AtomicU64 = AtomicU64::new(0);
static REFUSED_STOPS: AtomicU64 = AtomicU64::new(0);
static ENDPOINT: AtomicUsize = AtomicUsize::new(0);
static FRAMES: Spin<Vec<(CPtr, usize)>> = Spin::new(Vec::new());

pub(crate) fn bit(number: u8) -> u64 {
    numbers::bit(number)
}

pub(crate) fn checked(number: c_int) -> Result<u8, Errno> {
    u8::try_from(number)
        .ok()
        .filter(|&n| numbers::is_valid(n))
        .ok_or(Errno(EINVAL))
}

fn status(r: Result<(), Errno>) -> c_int {
    errno::status(r.map(|()| 0))
}

fn ignored_signals() -> u64 {
    ACTIONS.with(|t| {
        (1..NSIG)
            .filter(|&n| t[n].handler == SIG_IGN)
            .fold(0, |set, n| set | bit(n as u8))
    })
}

pub fn for_child(reset_to_default: u64, mask: Option<u64>) -> (u64, u64) {
    let blocked = mask.unwrap_or_else(|| MASK.load(Ordering::Acquire));
    (ignored_signals() & !reset_to_default, blocked & ALL & !UNBLOCKABLE)
}

fn inherit(ignored: u64, blocked: u64) {
    ACTIONS.with(|t| {
        for (n, action) in t.iter_mut().enumerate().skip(1) {
            if ignored & !UNBLOCKABLE & bit(n as u8) != 0 {
                action.handler = SIG_IGN;
            }
        }
    });
    MASK.store(blocked & ALL & !UNBLOCKABLE, Ordering::Release);
}

pub fn init() {
    if let Some(start) = hxrt::start_info() {
        let inherited = start.inheritance();
        inherit(inherited.ignored_signals, inherited.blocked_signals);
    }
    hxrt::signal::set_deferred_handler(deliver_pending);
    let _ = ensure_running();
}

fn report_child_stops(report: bool) -> Result<(), Errno> {
    let quiet = !report;
    if QUIET_STOPS.load(Ordering::Acquire) == quiet {
        return Ok(());
    }
    state::proc_client(proc_service()?)
        .report_child_stops(report)
        .map_err(Errno::from)?;
    QUIET_STOPS.store(quiet, Ordering::Release);
    Ok(())
}

fn discard_children(discard: bool) -> Result<(), Errno> {
    if DISCARDS_CHILDREN.load(Ordering::Acquire) == discard {
        return Ok(());
    }
    state::proc_client(proc_service()?)
        .discard_children(discard)
        .map_err(Errno::from)?;
    DISCARDS_CHILDREN.store(discard, Ordering::Release);
    Ok(())
}

fn proc_service() -> Result<CPtr, Errno> {
    match SERVICE.load(Ordering::Acquire) {
        0 => Ok(state::lock()?.processes()?.service),
        service => Ok(service),
    }
}

fn running() -> Option<Runtime> {
    (STAGE.load(Ordering::Acquire) == READY).then(|| Runtime {
        suspend: SUSPEND.load(Ordering::Relaxed),
        timer: TIMER.load(Ordering::Relaxed),
    })
}

fn ensure_running() -> Result<Runtime, Errno> {
    loop {
        if let Some(runtime) = running() {
            return Ok(runtime);
        }
        if STAGE
            .compare_exchange(IDLE, STARTING, Ordering::AcqRel, Ordering::Acquire)
            .is_ok()
        {
            let started = start();
            STAGE.store(if started.is_ok() { READY } else { IDLE }, Ordering::Release);
            started?;
        } else {
            hxrt::sys::yield_now();
        }
    }
}

struct Created(Vec<CPtr>);

impl Created {
    fn object(&mut self, kind: ObjectType) -> Result<CPtr, Errno> {
        let cap = space::create(kind, 0).map_err(|_| Errno(ENOMEM))?;
        self.0.push(cap);
        Ok(cap)
    }

    fn minted(&mut self, signal: Notification, badge: usize) -> Result<CPtr, Errno> {
        let cap = signal.mint(badge).map_err(|_| Errno(ENOMEM))?.0;
        self.0.push(cap);
        Ok(cap)
    }

    fn release(self) {
        self.0.into_iter().rev().for_each(|cap| {
            let _ = space::destroy(cap);
        });
    }
}

fn start() -> Result<(), Errno> {
    let service = proc_service()?;
    let mut created = Created(Vec::new());
    let built = build(&mut created, service);
    match built {
        Ok(()) => {
            SERVICE.store(service, Ordering::Relaxed);
            Ok(())
        }
        Err(e) => {
            created.release();
            Err(e)
        }
    }
}

fn build(created: &mut Created, service: CPtr) -> Result<(), Errno> {
    let endpoint = match ENDPOINT.load(Ordering::Acquire) {
        0 => created.object(ObjectType::Endpoint)?,
        kept => kept,
    };
    let bound = Notification(created.object(ObjectType::Notification)?);
    let suspend = created.object(ObjectType::Notification)?;
    let timer = created.object(ObjectType::Timer)?;
    let alarm = created.minted(bound, ALARM_BADGE)?;
    timer_set_notification(timer, alarm).map_err(|_| Errno(ENOMEM))?;
    let for_proc = created.minted(bound, PROC_BADGE)?;
    state::proc_client(service).receive_signals(Cap::Slot(for_proc))?;
    let ready = Notification::new().map_err(|_| Errno(ENOMEM))?;
    let bound_cap = bound.0;
    let spawned = thread::spawn(move || {
        let bound = tcb_bind_notification(thread::current_tcb(), bound_cap).is_ok();
        SERVING.store(bound, Ordering::Release);
        ready.signal();
        if bound {
            serve(endpoint, service);
        }
    });
    if spawned.is_ok() {
        ready.wait();
    }
    let _ = ready.destroy();
    drop(spawned.map_err(|_| Errno(ENOMEM))?);
    if !SERVING.load(Ordering::Acquire) {
        return Err(Errno(ENOMEM));
    }
    SUSPEND.store(suspend, Ordering::Relaxed);
    TIMER.store(timer, Ordering::Relaxed);
    ENDPOINT.store(endpoint, Ordering::Release);
    BOUND.store(bound_cap, Ordering::Release);
    match faults::is_catching() {
        true => faults::catch_all(endpoint, &MASK, altstack::of_main()),
        false => Ok(()),
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Collected {
    Signals,
    SignalsAndNiceness,
}

fn collect(service: CPtr) -> Collected {
    let client = state::proc_client(service);
    COLLECTING.fetch_add(1, Ordering::AcqRel);
    let mut collected = Collected::SignalsAndNiceness;
    while let Ok(Some(signal)) = client.take_signal() {
        receive(&signal);
        if !signal.more {
            collected = Collected::Signals;
            break;
        }
    }
    COLLECTING.fetch_sub(1, Ordering::AcqRel);
    collected
}

fn receive(signal: &ReceivedSignal) {
    if numbers::is_valid(signal.number) {
        post(signal.number, Origin::received(signal));
    }
}

fn post(number: u8, origin: Origin) {
    crate::event::signal_caught(c_int::from(number));
    if PENDING.load(Ordering::Acquire) & bit(number) == 0 {
        origin::record(number, origin);
        PENDING.fetch_or(bit(number), Ordering::AcqRel);
    }
}

fn serve(endpoint: CPtr, service: CPtr) {
    let Ok(reply) = Reply::new() else {
        return;
    };
    let mut stopped: Option<Held> = None;
    let mut has_new_niceness = false;
    let mut expired = 0;
    loop {
        let msg = hxrt::sys::recv(endpoint, reply.0);
        if msg.label() == SIGRETURN {
            if let Some(tcb) = take_frame(msg.mr[0]) {
                restore(tcb, msg.mr[0]);
            }
        } else if let Some(fault) = hxrt::fault::of_message(&msg) {
            faults::caught(msg.badge, fault);
        } else {
            if msg.badge & PROC_BADGE != 0 {
                has_new_niceness |= collect(service) == Collected::SignalsAndNiceness;
            }
            if msg.badge & ALARM_BADGE != 0 {
                post(SIGALRM, Origin::UNKNOWN);
            }
            expired |= msg.badge & crate::timer::BADGES;
            if PENDING.load(Ordering::Acquire) & bit(SIGCONT) != 0 {
                continue_process(service, &mut stopped);
            }
            if stopped.is_none() {
                if core::mem::take(&mut has_new_niceness) {
                    crate::priority::adopt_niceness(&state::proc_client(service));
                }
                if expired != 0 {
                    crate::timer::fired(core::mem::take(&mut expired));
                }
                signalfd::divert();
                crate::event::wake_signal_watchers();
                waiting::wake_all();
            }
        }
        deliver_async(service, &mut stopped);
        if stopped.is_none() {
            deliver_elsewhere();
            interrupt_threads();
        }
    }
}

fn take_frame(frame: usize) -> Option<CPtr> {
    FRAMES.with(|frames| {
        let at = frames.iter().rposition(|&(_, f)| f == frame)?;
        Some(frames.remove(at).0)
    })
}

fn restore(tcb: CPtr, frame: usize) {
    let frame = unsafe { &*(frame as *const Frame) };
    if tcb_suspend(tcb).is_ok() {
        let _ = tcb_write_registers(tcb, true, &frame.regs[..frame.count.min(MAX_FRAME_REGS)]);
    }
}

fn lowest(set: u64) -> Option<u8> {
    (set != 0).then(|| set.trailing_zeros() as u8)
}

fn deliverable() -> u64 {
    PENDING.load(Ordering::Acquire) & !MASK.load(Ordering::Acquire)
}

fn continue_process(service: CPtr, stopped: &mut Option<Held>) {
    if let Some(held) = stopped.take() {
        held.release();
        let _ = state::proc_client(service).report_stop(RUNNING_AGAIN);
    }
}

fn stop_process(service: CPtr, number: u8) -> Option<Held> {
    let held = hxrt::thread::hold_others();
    match state::proc_client(service).report_stop(number) {
        Ok(()) => Some(held),
        Err(_) => {
            held.release();
            None
        }
    }
}

fn stops(number: u8) -> bool {
    numbers::default_action(number) == Default::Stop
}

pub(crate) fn raise_from_timer(number: u8, value: usize) -> bool {
    crate::event::signal_caught(c_int::from(number));
    if PENDING.load(Ordering::Acquire) & bit(number) != 0 {
        return true;
    }
    TIMER_VALUES[usize::from(number)].store(value, Ordering::Relaxed);
    FROM_TIMER.fetch_or(bit(number), Ordering::AcqRel);
    PENDING.fetch_or(bit(number), Ordering::AcqRel);
    false
}

pub(crate) fn bound_notification() -> Result<Notification, Errno> {
    ensure_running()?;
    Ok(Notification(BOUND.load(Ordering::Acquire)))
}

fn info_if_wanted(number: u8, flags: c_int) -> SigInfo {
    match flags & SA_SIGINFO {
        0 => SigInfo::new(number, Origin::UNKNOWN),
        _ => info_for(number),
    }
}

fn info_for(number: u8) -> SigInfo {
    match FROM_TIMER.fetch_and(!bit(number), Ordering::AcqRel) & bit(number) {
        0 => SigInfo::new(number, origin::take(number).identified()),
        _ => SigInfo {
            si_value: TIMER_VALUES[usize::from(number)].load(Ordering::Relaxed),
            ..SigInfo::new(number, Origin::local(SI_TIMER))
        },
    }
}

fn consume(number: u8) {
    PENDING.fetch_and(!bit(number), Ordering::AcqRel);
    FROM_TIMER.fetch_and(!bit(number), Ordering::AcqRel);
    origin::take(number);
    if stops(number) {
        STOPS.fetch_add(1, Ordering::AcqRel);
    }
}

fn deliver_async(service: CPtr, stopped: &mut Option<Held>) {
    while let Some(number) = lowest(deliverable()).filter(|_| stopped.is_none()) {
        let action = ACTIONS.get(number);
        match (action.handler, numbers::default_action(number)) {
            (SIG_DFL, Default::Terminate) => terminate(number),
            (SIG_DFL, Default::Stop) => {
                PENDING.fetch_and(!bit(number), Ordering::AcqRel);
                *stopped = stop_process(service, number);
                if stopped.is_none() {
                    REFUSED_STOPS.fetch_add(1, Ordering::AcqRel);
                }
                STOPS.fetch_add(1, Ordering::AcqRel);
                continue;
            }
            (SIG_DFL | SIG_IGN, _) => {
                consume(number);
                continue;
            }
            _ => {}
        }
        let deferral = hxrt::signal::main_state();
        if !begin_interrupt(deferral) {
            return;
        }
        if deliverable() & bit(number) == 0 {
            end_interrupt(deferral);
            continue;
        }
        let delivered = redirect_main(number);
        end_interrupt(deferral);
        if delivered.is_ok() {
            let _ = tcb_resume(main_tcb());
        }
        return;
    }
}

fn each(mut set: u64) -> impl Iterator<Item = u8> {
    core::iter::from_fn(move || {
        let number = lowest(set)?;
        set &= !bit(number);
        Some(number)
    })
}

fn deliver_elsewhere() {
    let refused_by_main = PENDING.load(Ordering::Acquire) & MASK.load(Ordering::Acquire);
    for number in each(refused_by_main) {
        match (ACTIONS.get(number).handler, numbers::default_action(number)) {
            (SIG_DFL, Default::Terminate) if faults::is_accepted_elsewhere(number) => terminate(number),
            (SIG_DFL | SIG_IGN, _) => {}
            _ => {
                if faults::hand_over(number) {
                    PENDING.fetch_and(!bit(number), Ordering::AcqRel);
                }
            }
        }
    }
}

fn accept_own() {
    if on_main_thread() {
        return;
    }
    crate::pthread::deliver_directed();
    let refused_by_main = PENDING.load(Ordering::Acquire) & MASK.load(Ordering::Acquire);
    let accepted = refused_by_main & !calling_thread_mask() & !stopping_by_default();
    for number in each(accepted) {
        if take_pending(bit(number)).is_some() {
            dispatch_now(number);
        }
    }
}

fn claim(number: u8, mask: &AtomicU64) -> (Action, u64) {
    consume(number);
    claim_action(number, mask)
}

fn claim_action(number: u8, mask: &AtomicU64) -> (Action, u64) {
    let action = ACTIONS.with(|t| {
        let action = t[usize::from(number)];
        if action.flags & SA_RESETHAND != 0 {
            t[usize::from(number)] = DEFAULT_ACTION;
        }
        action
    });
    let blocked = action.mask | if action.flags & SA_NODEFER != 0 { 0 } else { bit(number) };
    let saved = mask.fetch_or(blocked & !UNBLOCKABLE, Ordering::AcqRel);
    (action, saved)
}

struct Claimed {
    number: u8,
    action: Action,
    saved_mask: u64,
    siginfo: SigInfo,
}

fn redirect_main(number: u8) -> Result<(), Error> {
    let flags = ACTIONS.get(number).flags;
    redirect(main_tcb(), altstack::of_main(), flags, || {
        let siginfo = info_if_wanted(number, flags);
        let (action, saved_mask) = claim(number, &MASK);
        Some(Claimed {
            number,
            action,
            saved_mask,
            siginfo,
        })
    })
}

fn redirect(
    tcb: CPtr,
    alternate: &altstack::Region,
    flags: c_int,
    claimed: impl FnOnce() -> Option<Claimed>,
) -> Result<(), Error> {
    let saved = tcb_redirect(tcb, SP_BELOW, trampoline::entry(), FRAME_SPACE, 0)?;
    let placed = match alternate.handler_stack(saved.regs[STACK_REGISTER], flags) {
        Some(alternate) => tcb_write_registers(tcb, false, &[trampoline::entry(), alternate]).map(|()| alternate),
        None => tcb_read_registers(tcb, 2).map(|regs| regs.mr[STACK_REGISTER]),
    };
    let claimed = placed.and_then(|sp| Ok((sp, claimed().ok_or(Error::IllegalOperation)?)));
    let (sp, claimed) = match claimed {
        Ok(ready) => ready,
        Err(e) => {
            let _ = tcb_write_registers(tcb, true, saved.regs());
            return Err(e);
        }
    };
    let placement = Placement {
        tcb,
        sp,
        number: claimed.number,
        action: claimed.action,
        saved_mask: claimed.saved_mask,
        siginfo: claimed.siginfo,
    };
    place_frame(placement, &saved);
    Ok(())
}

extern "C" fn act_on_cancellation(_: c_int) {
    crate::pthread::testcancel();
}

fn interrupt_threads() {
    faults::for_each_thread(|target| {
        let cancel = crate::pthread::wants_interrupting(target.thread);
        let directed = crate::pthread::directed_to(target.thread) & !target.mask.load(Ordering::Acquire);
        if !cancel && directed == 0 {
            return;
        }
        if !begin_interrupt(target.deferral) {
            return;
        }
        let delivered = match (cancel, lowest(directed)) {
            (true, _) => redirect(target.tcb, target.alternate, 0, || {
                crate::pthread::interrupted(target.thread);
                Some(Claimed {
                    number: 0,
                    action: Action {
                        handler: act_on_cancellation as *const () as usize,
                        ..DEFAULT_ACTION
                    },
                    saved_mask: target.mask.load(Ordering::Acquire),
                    siginfo: SigInfo::empty(),
                })
            }),
            (false, Some(number)) => {
                let flags = ACTIONS.get(number).flags;
                redirect(target.tcb, target.alternate, flags, || {
                    let action = ACTIONS.get(number);
                    let handled = !matches!(action.handler, SIG_DFL | SIG_IGN);
                    if !crate::pthread::take_directed(target.thread, bit(number)) || !handled {
                        return None;
                    }
                    let siginfo = info_if_wanted(number, flags);
                    let (action, saved_mask) = claim_action(number, target.mask);
                    Some(Claimed {
                        number,
                        action,
                        saved_mask,
                        siginfo,
                    })
                })
            }
            (false, None) => Err(Error::IllegalOperation),
        };
        end_interrupt(target.deferral);
        if delivered.is_ok() {
            let _ = tcb_resume(target.tcb);
        }
    });
}

pub(crate) fn wake_signal_thread() {
    if let Ok(signals) = bound_notification() {
        signals.signal();
    }
}

struct Placement {
    tcb: CPtr,
    sp: usize,
    number: u8,
    action: Action,
    saved_mask: u64,
    siginfo: SigInfo,
}

fn place_frame(at: Placement, saved: &Redirected) {
    let frame = Frame {
        fp: [0; trampoline::FP_BYTES],
        call_number: Syscall::Call as usize,
        endpoint: ENDPOINT.load(Ordering::Acquire),
        info: MessageInfo::new(SIGRETURN, 0, 0, 1).0,
        regs: saved.regs,
        count: saved.count,
        number: at.number,
        flags: at.action.flags,
        handler: at.action.handler,
        saved_mask: at.saved_mask,
        siginfo: at.siginfo,
    };
    unsafe { (at.sp as *mut Frame).write(frame) };
    FRAMES.with(|frames| {
        frames.retain(|&(_, f)| f != at.sp);
        frames.push((at.tcb, at.sp));
    });
}

fn invoke(handler: usize, flags: c_int, info: &mut SigInfo, context: *mut c_void) {
    let number = info.si_signo;
    if flags & SA_SIGINFO != 0 {
        let handler: extern "C" fn(c_int, *mut SigInfo, *mut c_void) = unsafe { core::mem::transmute(handler) };
        handler(number, info, context);
    } else {
        let handler: extern "C" fn(c_int) = unsafe { core::mem::transmute(handler) };
        handler(number);
    }
}

fn finished(saved_mask: u64) {
    if !on_main_thread() {
        own_mask().store(saved_mask, Ordering::Release);
        crate::pthread::deliver_directed();
        return;
    }
    {
        let _deferral = defer();
        MASK.store(saved_mask, Ordering::Release);
    }
    if let Some(runtime) = running() {
        Notification(runtime.suspend).signal();
    }
}

#[unsafe(no_mangle)]
extern "C" fn hxlibc_signal_dispatch(frame: *mut Frame) {
    let frame = unsafe { &mut *frame };
    let saved_errno = errno::get();
    DELIVERIES.fetch_add(1, Ordering::AcqRel);
    RESTART.set(frame.flags & SA_RESTART != 0);
    let context = (frame as *mut Frame).cast::<c_void>();
    invoke(frame.handler, frame.flags, &mut frame.siginfo, context);
    finished(frame.saved_mask);
    crate::interrupt::signal_caught();
    errno::set(Errno(saved_errno));
}

fn request_stop(number: u8) {
    let Some(service) = running().and(proc_service().ok()) else {
        return;
    };
    let client = state::proc_client(service);
    let _ = stop_by(|| client.getpid().and_then(|pid| client.signal(pid, number)));
}

fn stop_by(send: impl FnOnce() -> Result<(), ProcError>) -> Result<bool, ProcError> {
    let before = STOPS.load(Ordering::Acquire);
    let refused = REFUSED_STOPS.load(Ordering::Acquire);
    send()?;
    while STOPS.load(Ordering::Acquire) == before {
        hxrt::sys::yield_now();
    }
    Ok(REFUSED_STOPS.load(Ordering::Acquire) == refused)
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Disposition {
    Shielded,
    Caught,
    Default,
}

pub(crate) fn disposition(number: u8) -> Disposition {
    let handler = ACTIONS.get(number).handler;
    let blocked = MASK.load(Ordering::Acquire) & bit(number) != 0;
    match handler {
        _ if blocked => Disposition::Shielded,
        SIG_IGN => Disposition::Shielded,
        SIG_DFL => Disposition::Default,
        _ => Disposition::Caught,
    }
}

pub(crate) fn stop_group(group: u64, number: u8) -> Result<bool, Errno> {
    if running().is_none() {
        return Ok(false);
    }
    let client = state::proc_client(proc_service()?);
    stop_by(|| {
        client.signal_group(group, number)?;
        client.signal(client.getpid()?, number)
    })
    .map_err(Errno::from)
}

fn dispatch_now(number: u8) {
    let action = ACTIONS.get(number);
    let mut info = info_if_wanted(number, action.flags);
    match (action.handler, numbers::default_action(number)) {
        (SIG_DFL, Default::Terminate) => terminate(number),
        (SIG_DFL, Default::Stop) => request_stop(number),
        (SIG_DFL | SIG_IGN, _) => {}
        _ => {
            let (action, saved_mask) = claim(number, own_mask());
            DELIVERIES.fetch_add(1, Ordering::AcqRel);
            RESTART.set(action.flags & SA_RESTART != 0);
            altstack::run_on_handler_stack(action.flags, || {
                invoke(action.handler, action.flags, &mut info, core::ptr::null_mut());
            });
            crate::interrupt::signal_caught();
            finished(saved_mask);
        }
    }
}

fn deliver_pending() {
    if !on_main_thread() {
        crate::pthread::deliver_directed();
        return;
    }
    while let Some(number) = lowest(deliverable() & !stopping_by_default()) {
        PENDING.fetch_and(!bit(number), Ordering::AcqRel);
        dispatch_now(number);
    }
}

fn stopping_by_default() -> u64 {
    ACTIONS.with(|t| {
        (1..=numbers::LAST)
            .filter(|&n| stops(n) && t[usize::from(n)].handler == SIG_DFL)
            .fold(0, |set, n| set | bit(n))
    })
}

fn terminate(number: u8) -> ! {
    if let Ok(service) = proc_service() {
        let _ = state::proc_client(service).terminate(number);
    }
    hxrt::abort()
}

pub fn raise_signal(number: u8, code: c_int) {
    raise_from(number, Origin::local(code));
}

fn raise_from(number: u8, origin: Origin) {
    if !on_main_thread() {
        match calling_thread_mask() & bit(number) {
            0 => {
                crate::event::signal_caught(c_int::from(number));
                origin::record(number, origin);
                dispatch_now(number);
            }
            _ => crate::pthread::direct_to(crate::pthread::current(), bit(number)),
        }
        return crate::event::wake_signal_watchers();
    }
    post(number, origin);
    while let Some(next) = lowest(deliverable()) {
        PENDING.fetch_and(!bit(next), Ordering::AcqRel);
        dispatch_now(next);
    }
    signalfd::divert();
    crate::event::wake_signal_watchers();
}

pub(crate) fn signal_own_process(number: u8, code: c_int) {
    send_to_own_process(number, Origin::local(code));
}

fn send_to_own_process(number: u8, origin: Origin) {
    if calling_thread_mask() & bit(number) == 0 {
        return raise_from(number, origin);
    }
    post(number, origin);
    signalfd::divert();
    if let Ok(signals) = bound_notification() {
        signals.signal();
    }
}

pub fn broken_pipe() {
    raise_signal(SIGPIPE, SI_KERNEL);
}

pub enum Interrupted {
    Restart,
    Fail,
}

pub fn after_interruption() -> Interrupted {
    match RESTART.get() {
        true => Interrupted::Restart,
        false => Interrupted::Fail,
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn raise(number: c_int) -> c_int {
    status(checked(number).map(|n| raise_signal(n, SI_USER)))
}

pub fn number_or_probe(number: c_int) -> Result<u8, Errno> {
    u8::try_from(number)
        .ok()
        .filter(|&n| n == 0 || numbers::is_valid(n))
        .ok_or(Errno(EINVAL))
}

fn send(pid: c_int, number: c_int) -> Result<(), Errno> {
    let number = number_or_probe(number)?;
    match pid {
        0 => return crate::job::signal_group(hxproto::proc::SELF, number),
        -1 => return Ok(state::proc_client(proc_service()?).signal_all(number)?),
        p if p < 0 => return crate::job::signal_group(crate::job::wire_pid(p.saturating_neg())?, number),
        _ => {}
    }
    let service = proc_service()?;
    let client = state::proc_client(service);
    if pid == crate::unistd::getpid() {
        if number != 0 {
            signal_own_process(number, SI_USER);
        }
        return Ok(());
    }
    let target = u64::try_from(pid).map_err(|_| Errno(ESRCH))?;
    client.signal(target, number).map_err(|e| match e {
        ProcError::NoChild => Errno(ESRCH),
        ProcError::Unsupported => Errno(ENOTSUP),
        other => Errno::from(other),
    })
}

fn queue(pid: c_int, number: c_int, value: usize) -> Result<(), Errno> {
    let number = number_or_probe(number)?;
    let target = u64::try_from(pid).ok().filter(|&p| p != 0).ok_or(Errno(ESRCH))?;
    if pid == crate::unistd::getpid() {
        if number != 0 {
            let origin = Origin {
                value,
                ..Origin::local(SI_QUEUE)
            };
            send_to_own_process(number, origin);
        }
        return Ok(());
    }
    let client = state::proc_client(proc_service()?);
    client.queue_signal(target, number, value as i64).map_err(|e| match e {
        ProcError::NoChild => Errno(ESRCH),
        other => Errno::from(other),
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn sigqueue(pid: c_int, number: c_int, value: usize) -> c_int {
    status(queue(pid, number, value))
}

#[unsafe(no_mangle)]
pub extern "C" fn kill(pid: c_int, number: c_int) -> c_int {
    status(send(pid, number))
}

fn forget_unheard(number: u8) -> Result<(), Errno> {
    let unheard = match ACTIONS.get(number).handler {
        SIG_IGN => true,
        SIG_DFL => numbers::default_action(number) == Default::Ignore,
        _ => false,
    };
    if !unheard || calling_thread_mask() & bit(number) != 0 {
        return Ok(());
    }
    let listening = running().is_some();
    if listening {
        collect(proc_service()?);
        while COLLECTING.load(Ordering::Acquire) != 0 {
            hxrt::sys::yield_now();
        }
    }
    PENDING.fetch_and(!bit(number), Ordering::AcqRel);
    if listening {
        bound_notification()?.signal();
    }
    Ok(())
}

fn set_action(number: c_int, new: Option<&SigAction>) -> Result<Action, Errno> {
    let number = checked(number)?;
    let Some(new) = new else {
        return Ok(ACTIONS.get(number));
    };
    if number == SIGKILL || number == SIGSTOP {
        return Err(Errno(EINVAL));
    }
    if new.sa_flags & !KNOWN_FLAGS != 0 {
        return Err(Errno(EINVAL));
    }
    if new.sa_handler != SIG_DFL {
        ensure_running()?;
    }
    if number == SIGCHLD {
        report_child_stops(new.sa_flags & SA_NOCLDSTOP == 0)?;
        discard_children(new.sa_handler == SIG_IGN || new.sa_flags & SA_NOCLDWAIT != 0)?;
    }
    if faults::is_synchronous(number) && !matches!(new.sa_handler, SIG_DFL | SIG_IGN) {
        faults::catch_all(ENDPOINT.load(Ordering::Acquire), &MASK, altstack::of_main())?;
    }
    forget_unheard(number)?;
    let action = Action {
        handler: new.sa_handler,
        flags: new.sa_flags,
        mask: new.sa_mask.mask() & !UNBLOCKABLE,
    };
    if !matches!(action.handler, SIG_DFL | SIG_IGN) {
        trampoline::prepare();
        CATCHES.store(true, Ordering::Release);
    }
    let old = ACTIONS.with(|t| core::mem::replace(&mut t[usize::from(number)], action));
    if action.handler == SIG_IGN {
        PENDING.fetch_and(!bit(number), Ordering::AcqRel);
    }
    Ok(old)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn sigaction(number: c_int, new: *const SigAction, old: *mut SigAction) -> c_int {
    let replaced = set_action(number, unsafe { new.as_ref() });
    status(replaced.map(|a| {
        if !old.is_null() {
            unsafe {
                old.write(SigAction {
                    sa_handler: a.handler,
                    sa_flags: a.flags,
                    sa_mask: SigSet::of(a.mask),
                })
            }
        }
    }))
}

#[unsafe(no_mangle)]
pub extern "C" fn signal(number: c_int, handler: usize) -> usize {
    let new = SigAction {
        sa_handler: handler,
        sa_flags: SA_RESTART,
        sa_mask: SigSet::default(),
    };
    match set_action(number, Some(&new)) {
        Ok(old) => old.handler,
        Err(e) => {
            errno::set(e);
            SIG_ERR
        }
    }
}

fn change_mask(how: c_int, set: Option<SigSet>) -> Result<u64, Errno> {
    let Some(set) = set else {
        return Ok(calling_thread_mask());
    };
    let wanted = set.mask() & !UNBLOCKABLE;
    if !matches!(how, SIG_BLOCK | SIG_UNBLOCK | SIG_SETMASK) {
        return Err(Errno(EINVAL));
    }
    if !on_main_thread() {
        let own = own_mask();
        let old = own.load(Ordering::Acquire);
        own.store(changed(old, how, wanted), Ordering::Release);
        accept_own();
        return Ok(old);
    }
    if wanted != 0 && how != SIG_UNBLOCK {
        ensure_running()?;
    }
    let old = {
        let _deferral = defer();
        let old = MASK.load(Ordering::Acquire);
        MASK.store(changed(old, how, wanted), Ordering::Release);
        old
    };
    deliver_pending();
    Ok(old)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn sigprocmask(how: c_int, set: *const SigSet, old: *mut SigSet) -> c_int {
    let changed = change_mask(how, unsafe { set.as_ref() }.copied());
    status(changed.map(|mask| {
        if !old.is_null() {
            unsafe { old.write(SigSet::of(mask)) }
        }
    }))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pthread_sigmask(how: c_int, set: *const SigSet, old: *mut SigSet) -> c_int {
    match change_mask(how, unsafe { set.as_ref() }.copied()) {
        Ok(mask) => {
            if !old.is_null() {
                unsafe { old.write(SigSet::of(mask)) }
            }
            0
        }
        Err(Errno(e)) => e,
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn sigpending(out: *mut SigSet) -> c_int {
    let directed = match on_main_thread() {
        true => 0,
        false => crate::pthread::directed_signals(),
    };
    let pending = (PENDING.load(Ordering::Acquire) | directed) & calling_thread_mask();
    unsafe { out.write(SigSet::of(pending)) };
    0
}

fn exchange_own_mask(mask: u64) -> u64 {
    let _deferral = defer();
    own_mask().swap(mask & !UNBLOCKABLE, Ordering::AcqRel)
}

fn accept_unmasked() {
    match on_main_thread() {
        true => deliver_pending(),
        false => accept_own(),
    }
}

fn suspend_worker(mask: u64) -> Result<(), Errno> {
    let old = exchange_own_mask(mask);
    let before = crate::interrupt::caught();
    let slept = (|| {
        accept_own();
        while crate::interrupt::caught() == before {
            let parker = crate::park::current()?;
            crate::pthread::prepare_cancellable_wait();
            let _attention = crate::interrupt::Attention::on(parker.signal);
            accept_own();
            if crate::interrupt::caught() == before {
                parker.sleep(None)?;
            }
        }
        Err(Errno(EINTR))
    })();
    exchange_own_mask(old);
    accept_own();
    slept
}

fn suspend_with(mask: u64) -> Result<(), Errno> {
    let runtime = ensure_running()?;
    if !on_main_thread() {
        return suspend_worker(mask);
    }
    let before = DELIVERIES.load(Ordering::Acquire);
    let old = {
        let _deferral = defer();
        MASK.swap(mask & !UNBLOCKABLE, Ordering::AcqRel)
    };
    deliver_pending();
    while DELIVERIES.load(Ordering::Acquire) == before {
        let _ = hxrt::sys::wait_interruptible(runtime.suspend);
    }
    {
        let _deferral = defer();
        MASK.store(old, Ordering::Release);
    }
    deliver_pending();
    Err(Errno(EINTR))
}

pub(crate) fn catches_any() -> bool {
    CATCHES.load(Ordering::Acquire)
}

pub(crate) fn is_caught(number: u8) -> bool {
    !matches!(ACTIONS.get(number).handler, SIG_DFL | SIG_IGN)
}

pub(crate) fn deliver_directed(pending: &AtomicU64) {
    while let Some(number) = lowest(pending.load(Ordering::Acquire) & !calling_thread_mask()) {
        if pending.fetch_and(!bit(number), Ordering::AcqRel) & bit(number) != 0 {
            dispatch_now(number);
        }
    }
}

pub(crate) fn with_mask<T>(
    mask: Option<&SigSet>,
    body: impl FnOnce(Option<u64>) -> Result<T, Errno>,
) -> Result<T, Errno> {
    let Some(mask) = mask else {
        return body(None);
    };
    ensure_running()?;
    let before = crate::interrupt::caught();
    let old = exchange_own_mask(mask.mask());
    accept_unmasked();
    let outcome = match crate::interrupt::caught() == before {
        true => body(Some(before)),
        false => Err(Errno(EINTR)),
    };
    exchange_own_mask(old);
    accept_unmasked();
    outcome
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn sigsuspend(mask: *const SigSet) -> c_int {
    crate::pthread::testcancel();
    let mask = unsafe { mask.read() }.mask();
    status(suspend_with(mask))
}

#[unsafe(no_mangle)]
pub extern "C" fn pause() -> c_int {
    crate::pthread::testcancel();
    status(suspend_with(MASK.load(Ordering::Acquire)))
}

fn alarm_in(seconds: c_uint) -> Result<c_uint, Errno> {
    let runtime = ensure_running()?;
    itimer::forget_interval();
    let state = timer_read(runtime.timer).map_err(|_| Errno(EINVAL))?;
    let now = time::ticks();
    let frequency = time::frequency();
    let left = match state.armed {
        true => c_uint::try_from(state.deadline.saturating_sub(now).div_ceil(frequency).max(1)).unwrap_or(c_uint::MAX),
        false => 0,
    };
    match seconds {
        0 => timer_cancel(runtime.timer).map(drop),
        s => timer_arm(runtime.timer, now.saturating_add(u64::from(s) * frequency), 0),
    }
    .map_err(|_| Errno(EINVAL))?;
    Ok(left)
}

#[unsafe(no_mangle)]
pub extern "C" fn alarm(seconds: c_uint) -> c_uint {
    alarm_in(seconds).unwrap_or_else(|e| {
        errno::set(e);
        0
    })
}

fn edit(set: *mut SigSet, f: impl FnOnce(u64) -> u64) -> c_int {
    if set.is_null() {
        return status(Err(Errno(EINVAL)));
    }
    let current = unsafe { set.read() }.mask();
    unsafe { set.write(SigSet::of(f(current))) };
    0
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn sigemptyset(set: *mut SigSet) -> c_int {
    edit(set, |_| 0)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn sigfillset(set: *mut SigSet) -> c_int {
    edit(set, |_| ALL)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn sigaddset(set: *mut SigSet, number: c_int) -> c_int {
    match checked(number) {
        Ok(n) => edit(set, |m| m | bit(n)),
        Err(e) => status(Err(e)),
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn sigdelset(set: *mut SigSet, number: c_int) -> c_int {
    match checked(number) {
        Ok(n) => edit(set, |m| m & !bit(n)),
        Err(e) => status(Err(e)),
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn sigismember(set: *const SigSet, number: c_int) -> c_int {
    match checked(number) {
        Ok(n) if !set.is_null() => c_int::from(unsafe { set.read() }.mask() & bit(n) != 0),
        Ok(_) => status(Err(Errno(EINVAL))),
        Err(e) => status(Err(e)),
    }
}

const NAMES: [&core::ffi::CStr; NSIG] = [
    c"Unknown signal",
    c"Hangup",
    c"Interrupt",
    c"Quit",
    c"Illegal instruction",
    c"Trace/BPT trap",
    c"Abort trap",
    c"EMT trap",
    c"Floating point exception",
    c"Killed",
    c"Bus error",
    c"Segmentation fault",
    c"Bad system call",
    c"Broken pipe",
    c"Alarm clock",
    c"Terminated",
    c"Urgent I/O condition",
    c"Suspended (signal)",
    c"Suspended",
    c"Continued",
    c"Child exited",
    c"Stopped (tty input)",
    c"Stopped (tty output)",
    c"I/O possible",
    c"Cputime limit exceeded",
    c"Filesize limit exceeded",
    c"Virtual timer expired",
    c"Profiling timer expired",
    c"Window size changes",
    c"Information request",
    c"User defined signal 1",
    c"User defined signal 2",
];

#[repr(transparent)]
pub struct NameTable([*const c_char; NSIG]);

unsafe impl Sync for NameTable {}

#[unsafe(no_mangle)]
pub static sys_siglist: NameTable = {
    let mut table = [core::ptr::null(); NSIG];
    let mut number = 0;
    while number < NSIG {
        table[number] = NAMES[number].as_ptr();
        number += 1;
    }
    NameTable(table)
};

#[unsafe(no_mangle)]
pub static sys_signame: NameTable = {
    let mut table = [core::ptr::null(); NSIG];
    let mut number = 0;
    while number < NSIG {
        table[number] = sets::TERMINATED_NAMES[number].as_ptr().cast();
        number += 1;
    }
    NameTable(table)
};

#[unsafe(no_mangle)]
pub extern "C" fn strsignal(number: c_int) -> *const c_char {
    let index = usize::try_from(number).ok().filter(|&n| n < NSIG).unwrap_or(0);
    NAMES[index].as_ptr()
}

pub fn abort_process() -> ! {
    let _ = change_mask(SIG_UNBLOCK, Some(SigSet::of(bit(SIGABRT))));
    raise_signal(SIGABRT, SI_USER);
    ACTIONS.with(|t| t[usize::from(SIGABRT)] = DEFAULT_ACTION);
    raise_signal(SIGABRT, SI_USER);
    terminate(SIGABRT)
}

#[unsafe(no_mangle)]
pub extern "C" fn siginterrupt(number: c_int, interrupt: c_int) -> c_int {
    let changed = checked(number).and_then(|n| {
        let mut action = ACTIONS.get(n);
        action.flags = match interrupt {
            0 => action.flags | SA_RESTART,
            _ => action.flags & !SA_RESTART,
        };
        let new = SigAction {
            sa_handler: action.handler,
            sa_flags: action.flags,
            sa_mask: SigSet::of(action.mask),
        };
        set_action(number, Some(&new)).map(drop)
    });
    status(changed)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn psignal(number: c_int, prefix: *const c_char) {
    let name = unsafe { core::ffi::CStr::from_ptr(strsignal(number)) }.to_bytes();
    let prefix = match prefix.is_null() {
        true => &[][..],
        false => unsafe { core::ffi::CStr::from_ptr(prefix) }.to_bytes(),
    };
    if !prefix.is_empty() {
        crate::stdio::write_stderr(prefix);
        crate::stdio::write_stderr(b": ");
    }
    crate::stdio::write_stderr(name);
    crate::stdio::write_stderr(b"\n");
}

fn take_pending(set: u64) -> Option<u8> {
    let mut current = PENDING.load(Ordering::Acquire);
    loop {
        let number = lowest(current & set)?;
        match PENDING.compare_exchange(current, current & !bit(number), Ordering::AcqRel, Ordering::Acquire) {
            Ok(_) => return Some(number),
            Err(now) => current = now,
        }
    }
}

fn wait_for(set: *const SigSet, timeout: Option<&crate::time::Timespec>) -> Result<u8, Errno> {
    let set = unsafe { set.as_ref() }.ok_or(Errno(EINVAL))?.mask() & ALL;
    ensure_running()?;
    let deadline = match timeout {
        None => None,
        Some(t) if t.tv_sec < 0 || !(0..1_000_000_000).contains(&t.tv_nsec) => return Err(Errno(EINVAL)),
        Some(t) => {
            let ns = (t.tv_sec as u64)
                .saturating_mul(1_000_000_000)
                .saturating_add(t.tv_nsec as u64);
            Some(crate::park::deadline_after_ns(ns))
        }
    };
    waiting::wait(|| take_pending(set), deadline)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn sigwait(set: *const SigSet, number: *mut c_int) -> c_int {
    crate::pthread::testcancel();
    match wait_for(set, None) {
        Ok(n) => {
            let _ = info_for(n);
            if !number.is_null() {
                unsafe { number.write(c_int::from(n)) };
            }
            0
        }
        Err(Errno(e)) => e,
    }
}

fn report(result: Result<u8, Errno>, info: *mut SigInfo) -> c_int {
    match result {
        Ok(n) => {
            if !info.is_null() {
                unsafe { info.write(info_for(n)) };
            }
            c_int::from(n)
        }
        Err(e) => status(Err(e)),
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn sigwaitinfo(set: *const SigSet, info: *mut SigInfo) -> c_int {
    crate::pthread::testcancel();
    report(wait_for(set, None), info)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn sigtimedwait(
    set: *const SigSet,
    info: *mut SigInfo,
    timeout: *const crate::time::Timespec,
) -> c_int {
    crate::pthread::testcancel();
    report(wait_for(set, unsafe { timeout.as_ref() }), info)
}

pub(crate) fn is_quiet() -> bool {
    ACTIONS.0.is_free()
        && FRAMES.is_free()
        && waiting::is_quiet()
        && signalfd::is_quiet()
        && faults::is_quiet()
        && STAGE.load(Ordering::Acquire) != STARTING
}

pub(crate) struct Survivor {
    mask: u64,
    main: bool,
}

impl Survivor {
    pub(crate) fn calling_thread() -> Self {
        Self {
            mask: calling_thread_mask(),
            main: on_main_thread(),
        }
    }

    pub(crate) fn take_over(&self) {
        waiting::forget_all();
        signalfd::forget_all();
        faults::forget_all();
        itimer::forget_interval();
        PENDING.store(0, Ordering::Release);
        COLLECTING.store(0, Ordering::Release);
        FROM_TIMER.store(0, Ordering::Release);
        MASK.store(self.mask, Ordering::Release);
        FRAMES.with(|frames| match self.main {
            true => frames.iter_mut().for_each(|(tcb, _)| *tcb = main_tcb()),
            false => frames.clear(),
        });
        for object in [&SUSPEND, &TIMER, &BOUND] {
            match object.swap(0, Ordering::AcqRel) {
                0 => {}
                cap => drop(space::destroy(cap)),
            }
        }
        SERVICE.store(0, Ordering::Release);
        SERVING.store(false, Ordering::Release);
        STAGE.store(IDLE, Ordering::Release);
    }
}

pub(crate) fn route_faults_through_pager() -> Result<(), hxrt::sys::abi::Error> {
    faults::route_through_pager()
}

pub(crate) fn resume() {
    let _ = ensure_running();
}
