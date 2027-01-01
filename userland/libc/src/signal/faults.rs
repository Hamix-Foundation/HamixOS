use alloc::vec::Vec;
use core::ffi::{c_int, c_void};
use core::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};

use hxproto::proc::signal::{SIGBUS, SIGFPE, SIGILL, SIGSEGV, SIGSYS, SIGTRAP, of_fault};
use hxrt::fault::{Fault, Kind};
use hxrt::ipc::Endpoint;
use hxrt::signal::main_tcb;
use hxrt::sys::abi::object::redirect::SP_BELOW;
use hxrt::sys::abi::{CPtr, Error, Rights};
use hxrt::sys::invoke::{tcb_redirect, tcb_resume, tcb_suspend, tcb_write_registers};
use hxrt::{space, thread};

use crate::errno::{ENOMEM, Errno};
use crate::pthread::PthreadT;
use crate::spin::Spin;

use super::altstack::Region;
use super::origin::Origin;
use super::{
    ACTIONS, FRAME_SPACE, Placement, SIG_DFL, SIG_IGN, STACK_REGISTER, SigInfo, bit, claim, place_frame, trampoline,
};

const ILL_ILLOPC: c_int = 1;
const BUS_ADRALN: c_int = 1;
const SEGV_MAPERR: c_int = 1;
const FPE_INTDIV: c_int = 2;
const TRAP_BRKPT: c_int = 1;
const SYNCHRONOUS: u64 = 1 << SIGSEGV | 1 << SIGBUS | 1 << SIGFPE | 1 << SIGILL | 1 << SIGTRAP | 1 << SIGSYS;

#[derive(Clone, Copy)]
struct Watched {
    thread: PthreadT,
    tcb: CPtr,
    route: CPtr,
    paged: Option<CPtr>,
    mask: &'static AtomicU64,
    alternate: &'static Region,
    deferral: &'static AtomicUsize,
}

static THREADS: Spin<Vec<Watched>> = Spin::new(Vec::new());
static CATCHING: AtomicBool = AtomicBool::new(false);

pub(super) const fn is_synchronous(number: u8) -> bool {
    SYNCHRONOUS & 1 << number != 0
}

pub(super) fn is_quiet() -> bool {
    THREADS.is_free()
}

impl Watched {
    fn accepts(&self, number: u8) -> bool {
        self.thread != 0 && self.mask.load(Ordering::Acquire) & bit(number) == 0
    }

    fn arm(&mut self, endpoint: CPtr) -> Result<(), Errno> {
        if self.route != 0 {
            return Ok(());
        }
        let route = Endpoint(endpoint)
            .mint(Rights::ALL, self.tcb)
            .map_err(|_| Errno(ENOMEM))?
            .0;
        if space::route_faults(self.tcb, route).is_err() {
            let _ = space::destroy(route);
            return Err(Errno(ENOMEM));
        }
        self.route = route;
        self.route_through_pager();
        Ok(())
    }

    fn route_through_pager(&mut self) {
        if self.route == 0 {
            return;
        }
        if self.paged.is_none() {
            self.paged = hxrt::paging::route(self.tcb, self.route);
        }
        if let Some(paged) = self.paged {
            let _ = space::route_faults(self.tcb, paged);
        }
    }

    fn disarm(&mut self) {
        if self.route != 0 {
            let _ = space::route_faults(self.tcb, thread::default_route(self.tcb));
            let _ = space::destroy(core::mem::take(&mut self.route));
            if let Some(paged) = self.paged.take() {
                let _ = space::destroy(paged);
            }
        }
    }
}

pub(crate) fn route_through_pager() -> Result<(), Error> {
    THREADS.with(|threads| {
        threads.iter_mut().for_each(Watched::route_through_pager);
        thread::route_all_through_pager(|tcb| threads.iter().any(|t| t.tcb == tcb && t.route != 0))
    })
}

pub(super) fn watch(mask: &'static AtomicU64, alternate: &'static Region, endpoint: CPtr) {
    let mut watched = Watched {
        thread: crate::pthread::current(),
        tcb: thread::current_tcb(),
        route: 0,
        paged: None,
        mask,
        alternate,
        deferral: hxrt::signal::calling_thread_state(),
    };
    THREADS.with(|threads| {
        if CATCHING.load(Ordering::Acquire) {
            let _ = watched.arm(endpoint);
        }
        threads.push(watched);
    });
}

pub(super) fn is_accepted_elsewhere(number: u8) -> bool {
    THREADS.with(|threads| threads.iter().any(|t| t.accepts(number)))
}

pub(super) fn hand_over(number: u8) -> bool {
    THREADS.with(|threads| match threads.iter().find(|t| t.accepts(number)) {
        Some(found) => {
            crate::pthread::direct_to(found.thread, bit(number));
            true
        }
        None => false,
    })
}

pub(super) struct Target {
    pub thread: PthreadT,
    pub tcb: CPtr,
    pub mask: &'static AtomicU64,
    pub alternate: &'static Region,
    pub deferral: &'static AtomicUsize,
}

pub(super) fn for_each_thread(mut visit: impl FnMut(Target)) {
    let main = main_tcb();
    THREADS.with(|threads| {
        for watched in threads.iter().filter(|t| t.tcb != main && t.thread != 0) {
            visit(Target {
                thread: watched.thread,
                tcb: watched.tcb,
                mask: watched.mask,
                alternate: watched.alternate,
                deferral: watched.deferral,
            });
        }
    });
}

pub(crate) fn unwatch() {
    let tcb = thread::current_tcb();
    THREADS.with(|threads| {
        if let Some(at) = threads.iter().position(|t| t.tcb == tcb) {
            threads.swap_remove(at).disarm();
        }
    });
}

pub(super) fn catch_all(endpoint: CPtr, mask: &'static AtomicU64, alternate: &'static Region) -> Result<(), Errno> {
    let main = main_tcb();
    THREADS.with(|threads| {
        CATCHING.store(true, Ordering::Release);
        if !threads.iter().any(|t| t.tcb == main) {
            threads.push(Watched {
                thread: 0,
                tcb: main,
                route: 0,
                paged: None,
                mask,
                alternate,
                deferral: hxrt::signal::calling_thread_state(),
            });
        }
        threads.iter_mut().try_for_each(|t| t.arm(endpoint))
    })
}

pub(super) fn is_catching() -> bool {
    CATCHING.load(Ordering::Acquire)
}

pub(super) fn forget_all() {
    for watched in THREADS.with(core::mem::take) {
        if watched.route != 0 {
            let _ = space::destroy(watched.route);
        }
        if let Some(paged) = watched.paged {
            let _ = space::destroy(paged);
        }
    }
}

fn code_of(kind: Kind) -> c_int {
    match kind {
        Kind::Memory => SEGV_MAPERR,
        Kind::Alignment => BUS_ADRALN,
        Kind::Arithmetic => FPE_INTDIV,
        Kind::Instruction => ILL_ILLOPC,
        Kind::Breakpoint => TRAP_BRKPT,
        Kind::SystemCall => super::SI_KERNEL,
    }
}

fn fault_again(watched: &Watched, reroute: fn(&mut Watched)) {
    THREADS.with(|threads| {
        if let Some(t) = threads.iter_mut().find(|t| t.tcb == watched.tcb) {
            reroute(t);
        }
    });
    if tcb_suspend(watched.tcb).is_ok() {
        let _ = tcb_resume(watched.tcb);
    }
}

pub(super) fn caught(tcb: CPtr, fault: Fault) {
    let Some(watched) = THREADS.with(|threads| threads.iter().find(|t| t.tcb == tcb).copied()) else {
        return;
    };
    if crate::swapping::is_worth_a_retry(tcb, &fault) {
        return fault_again(&watched, Watched::route_through_pager);
    }
    let number = of_fault(fault.kind);
    let handler = ACTIONS.get(number).handler;
    let blocked = watched.mask.load(Ordering::Acquire) & bit(number) != 0;
    if blocked || matches!(handler, SIG_DFL | SIG_IGN) || deliver(&watched, number, fault).is_none() {
        fault_again(&watched, Watched::disarm);
    }
}

fn deliver(watched: &Watched, number: u8, fault: Fault) -> Option<()> {
    let saved = tcb_redirect(watched.tcb, SP_BELOW, trampoline::entry(), FRAME_SPACE, 0).ok()?;
    let flags = ACTIONS.get(number).flags;
    let below = saved.regs[STACK_REGISTER].checked_sub(FRAME_SPACE)? & !(super::STACK_ALIGN - 1);
    let sp = watched
        .alternate
        .handler_stack(saved.regs[STACK_REGISTER], flags)
        .unwrap_or(below);
    if tcb_write_registers(watched.tcb, false, &[trampoline::entry(), sp]).is_err() {
        let _ = tcb_write_registers(watched.tcb, false, saved.regs());
        return None;
    }
    let mut info = SigInfo::new(number, Origin::local(code_of(fault.kind)));
    info.si_addr = fault.address as *mut c_void;
    let (action, saved_mask) = claim(number, watched.mask);
    let placement = Placement {
        tcb: watched.tcb,
        sp,
        number,
        action,
        saved_mask,
        siginfo: info,
    };
    place_frame(placement, &saved);
    tcb_resume(watched.tcb).ok()
}
