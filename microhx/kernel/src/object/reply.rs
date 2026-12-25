use core::ptr::null_mut;

use super::sched_context::{self, SchedContext};
use super::tcb::{State, Tcb};
use crate::ipc;
use crate::sched;

#[repr(C)]
pub struct Reply {
    pub caller: *mut Tcb,
    pub receiver: *mut Tcb,
    pub sc: *mut SchedContext,
    pub next: *mut Reply,
}

const _: () = assert!(core::mem::size_of::<Reply>() <= 1 << microhx_abi::object::REPLY_BITS);

impl Reply {
    pub fn init(&mut self) {
        self.caller = null_mut();
        self.receiver = null_mut();
        self.sc = null_mut();
        self.next = null_mut();
    }

    pub fn is_awaited(&self) -> bool {
        !self.caller.is_null()
    }
}

fn return_sc(r: &mut Reply, caller: &mut Tcb) {
    if let Some(sc) = sched_context::pop_reply(r) {
        sched_context::donate(sc, caller);
    }
}

fn take_caller(r: &mut Reply) -> Option<&'static mut Tcb> {
    let caller = unsafe { r.caller.as_mut() }?;
    r.caller = null_mut();
    return_sc(r, caller);
    Some(caller)
}

fn finish_fault(caller: &mut Tcb, resume: bool) {
    caller.in_fault = false;
    if resume {
        sched::make_runnable(caller);
    } else {
        caller.state = State::Inactive;
    }
}

pub fn reply(r: &mut Reply, replier: &mut Tcb, grant: bool) {
    let Some(caller) = take_caller(r) else {
        return;
    };
    let accepts_caps = matches!(caller.state, State::BlockedOnReply { accepts_caps: true, .. });
    if caller.in_fault {
        let resume = crate::fault::handle_reply(replier, caller);
        finish_fault(caller, resume);
        return;
    }
    ipc::transfer(replier, caller, 0, grant && accepts_caps, 0);
    sched::make_runnable(caller);
}

pub fn faulted_caller(r: &mut Reply) -> Option<&mut Tcb> {
    unsafe { r.caller.as_mut() }.filter(|c| c.in_fault)
}

pub fn resume_fault(r: &mut Reply) {
    if let Some(caller) = take_caller(r) {
        finish_fault(caller, true);
    }
}

pub fn cancel_caller(r: &mut Reply) {
    if let Some(caller) = unsafe { r.caller.as_mut() } {
        r.caller = null_mut();
        return_sc(r, caller);
    }
}

pub fn finalise(r: &mut Reply) {
    if let Some(caller) = unsafe { r.caller.as_mut() } {
        cancel_caller(r);
        caller.state = State::Inactive;
    }
    if !r.receiver.is_null() {
        let t = unsafe { &mut *r.receiver };
        if let State::BlockedOnRecv { reply, ep } = t.state
            && core::ptr::eq(reply, r)
        {
            t.state = State::BlockedOnRecv { reply: null_mut(), ep };
        }
        r.receiver = null_mut();
    }
}
