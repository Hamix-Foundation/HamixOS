use core::ptr::null_mut;

use microhx_abi::object::TCB_BITS;

use super::endpoint::{self, Endpoint};
use super::notification::{self, Notification};
use super::reply::{self, Reply};
use super::sched_context::{self, SchedContext};
use crate::arch::UserContext;
use crate::arch::fpu::{self, FpuState};
use crate::cap::{Cte, cte};
use crate::sched;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum State {
    Inactive,
    Running,
    BlockedOnSend {
        ep: *mut Endpoint,
        badge: usize,
        grant: bool,
        grant_reply: bool,
        call: bool,
    },
    BlockedOnRecv {
        ep: *mut Endpoint,
        reply: *mut Reply,
    },
    BlockedOnReply {
        reply: *mut Reply,
        accepts_caps: bool,
    },
    BlockedOnNotification {
        ntfn: *mut Notification,
    },
}

#[repr(C)]
pub struct Tcb {
    pub ctx: UserContext,
    pub cspace: Cte,
    pub vspace: Cte,
    pub ipc_frame: Cte,
    pub ipc_buffer: usize,
    pub state: State,
    pub priority: usize,
    pub domain: usize,
    pub affinity: usize,
    pub ran_on: u8,
    pub fpu_cpu: usize,
    pub fpu_dirty: bool,
    pub fpu_streak: u8,
    pub vector: Cte,
    pub vector_on: bool,
    pub mcp: usize,
    pub sc: *mut SchedContext,
    pub timeout_ep: usize,
    pub sched_next: *mut Tcb,
    pub sched_prev: *mut Tcb,
    pub queued: bool,
    pub movable: bool,
    pub ep_next: *mut Tcb,
    pub ep_prev: *mut Tcb,
    pub bound_ntfn: *mut Notification,
    pub fault_ep: usize,
    pub in_fault: bool,
    pub held: bool,
    pub fault_label: usize,
    pub fault_len: usize,
    pub fault_msg: [usize; 6],
    pub name: [u8; 16],
    pub tid: u32,
    pub fpu: FpuState,
}

static NEXT_TID: crate::sync::Global<u32> = crate::sync::Global::new(1);

const _: () = assert!(core::mem::size_of::<Tcb>() <= 1 << TCB_BITS);

impl Tcb {
    pub fn init(&mut self) {
        unsafe { core::ptr::write_bytes(self as *mut Tcb as *mut u8, 0, 1 << TCB_BITS) };
        self.state = State::Inactive;
        self.sc = null_mut();
        self.sched_next = null_mut();
        self.sched_prev = null_mut();
        self.ep_next = null_mut();
        self.ep_prev = null_mut();
        self.bound_ntfn = null_mut();
        fpu::reset(&mut self.fpu);
        self.fpu_cpu = crate::fpu::NO_CPU;
        let next = NEXT_TID.get();
        self.tid = *next;
        *next = next.wrapping_add(1).max(1);
    }

    pub fn is_runnable(&self) -> bool {
        self.state == State::Running && !self.held
    }

    pub fn set_name(&mut self, name: &str) {
        let n = name.len().min(15);
        self.name = [0; 16];
        self.name[..n].copy_from_slice(&name.as_bytes()[..n]);
    }

    pub fn name(&self) -> &str {
        let len = self.name.iter().position(|&b| b == 0).unwrap_or(16);
        core::str::from_utf8(&self.name[..len]).unwrap_or("?")
    }

    pub fn set_tls_base(&mut self, base: usize) {
        self.ctx.set_tls(base);
        self.ctx.sanitise();
    }

    pub fn ipc_buffer_ptr(&self) -> Option<*mut microhx_abi::IpcBuffer> {
        let cap = self.ipc_frame.cap;
        if cap.is_null() || self.ipc_buffer == 0 {
            return None;
        }
        let off = self.ipc_buffer & ((1 << cap.frame_size().bits()) - 1);
        Some(crate::mem::phys_ptr(cap.ptr() + off))
    }
}

pub fn cancel_ipc(t: &mut Tcb) {
    match t.state {
        State::BlockedOnSend { ep, .. } | State::BlockedOnRecv { ep, .. } => endpoint::dequeue(unsafe { &mut *ep }, t),
        State::BlockedOnNotification { ntfn } => notification::dequeue(unsafe { &mut *ntfn }, t),
        State::BlockedOnReply { reply, .. } => reply::cancel_caller(unsafe { &mut *reply }),
        _ => {}
    }
    if let State::BlockedOnRecv { reply, .. } = t.state
        && !reply.is_null()
    {
        unsafe { (*reply).receiver = null_mut() };
    }
}

pub fn interruption(t: &Tcb) -> usize {
    use microhx_abi::object::redirect::{FAULT, INTERRUPTED};
    match t.state {
        _ if t.in_fault => FAULT,
        State::Inactive | State::Running => 0,
        _ => INTERRUPTED,
    }
}

pub fn suspend(t: &mut Tcb) {
    crate::smp::stall(t);
    cancel_ipc(t);
    t.state = State::Inactive;
    t.in_fault = false;
    sched::dequeue(t);
}

pub fn set_held(t: &mut Tcb, held: bool) {
    if t.held == held {
        return;
    }
    if held {
        crate::smp::stall(t);
        t.held = true;
        sched::dequeue(t);
    } else {
        t.held = false;
        sched::admit(t);
    }
}

pub fn resume(t: &mut Tcb) {
    if t.state == State::Inactive {
        cancel_ipc(t);
        sched::make_runnable(t);
    }
}

pub fn finalise(t: &mut Tcb) {
    suspend(t);
    if let Some(sc) = unsafe { t.sc.as_mut() } {
        sched_context::unbind_tcb(sc);
    }
    if !t.bound_ntfn.is_null() {
        notification::unbind(unsafe { &mut *t.bound_ntfn });
    }
    cte::delete(&mut t.cspace);
    cte::delete(&mut t.vspace);
    cte::delete(&mut t.ipc_frame);
    crate::fpu::drop_vector(t);
    sched::forget(t);
    crate::fpu::forget(t);
}
