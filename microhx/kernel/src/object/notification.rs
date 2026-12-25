use core::ptr::null_mut;

use super::sched_context::{self, SchedContext};
use super::tcb::{State, Tcb, cancel_ipc};
use crate::ipc;
use crate::sched;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum NtfnState {
    Idle,
    Waiting,
    Active,
}

#[repr(C)]
pub struct Notification {
    pub state: NtfnState,
    pub irqs: u32,
    pub word: usize,
    pub head: *mut Tcb,
    pub tail: *mut Tcb,
    pub bound: *mut Tcb,
    pub sc: *mut SchedContext,
}

impl Notification {
    pub fn init(&mut self) {
        self.state = NtfnState::Idle;
        self.irqs = 0;
        self.word = 0;
        self.head = null_mut();
        self.tail = null_mut();
        self.bound = null_mut();
        self.sc = null_mut();
    }
}

fn enqueue(n: &mut Notification, t: &mut Tcb) {
    t.ep_next = null_mut();
    t.ep_prev = n.tail;
    if n.tail.is_null() {
        n.head = t;
    } else {
        unsafe { (*n.tail).ep_next = t };
    }
    n.tail = t;
}

pub fn dequeue(n: &mut Notification, t: &mut Tcb) {
    if t.ep_prev.is_null() {
        n.head = t.ep_next;
    } else {
        unsafe { (*t.ep_prev).ep_next = t.ep_next };
    }
    if t.ep_next.is_null() {
        n.tail = t.ep_prev;
    } else {
        unsafe { (*t.ep_next).ep_prev = t.ep_prev };
    }
    t.ep_next = null_mut();
    t.ep_prev = null_mut();
    if n.head.is_null() && n.state == NtfnState::Waiting {
        n.state = NtfnState::Idle;
    }
}

pub fn signal(n: &mut Notification, badge: usize) {
    match n.state {
        NtfnState::Idle => {
            if !n.bound.is_null() {
                let t = unsafe { &mut *n.bound };
                if matches!(t.state, State::BlockedOnRecv { .. }) {
                    cancel_ipc(t);
                    ipc::set_signal(t, badge);
                    sched_context::lend_from_notification(n, t);
                    sched::make_runnable(t);
                    return;
                }
            }
            n.word = badge;
            n.state = NtfnState::Active;
        }
        NtfnState::Waiting => {
            let t = unsafe { &mut *n.head };
            dequeue(n, t);
            ipc::set_signal(t, badge);
            sched_context::lend_from_notification(n, t);
            sched::make_runnable(t);
        }
        NtfnState::Active => n.word |= badge,
    }
}

pub fn wait(n: &mut Notification, t: &mut Tcb, blocking: bool) {
    match n.state {
        NtfnState::Active => {
            ipc::set_signal(t, n.word);
            n.word = 0;
            n.state = NtfnState::Idle;
        }
        _ if blocking => {
            sched::dequeue(t);
            sched_context::return_to_notification(t, n);
            t.state = State::BlockedOnNotification { ntfn: n };
            n.state = NtfnState::Waiting;
            enqueue(n, t);
        }
        _ => ipc::set_signal(t, 0),
    }
}

pub fn poll_bound(t: &mut Tcb) -> bool {
    let n = unsafe { &mut *t.bound_ntfn };
    if n.state == NtfnState::Active {
        ipc::set_signal(t, n.word);
        n.word = 0;
        n.state = NtfnState::Idle;
        return true;
    }
    false
}

pub fn bind(n: &mut Notification, t: &mut Tcb) {
    n.bound = t;
    t.bound_ntfn = n;
}

pub fn unbind(n: &mut Notification) {
    if !n.bound.is_null() {
        unsafe { (*n.bound).bound_ntfn = null_mut() };
        n.bound = null_mut();
    }
}

pub fn finalise(n: &mut Notification) {
    unbind(n);
    if let Some(sc) = unsafe { n.sc.as_mut() } {
        sched_context::unbind_notification(sc);
    }
    while !n.head.is_null() {
        let t = unsafe { &mut *n.head };
        dequeue(n, t);
        ipc::set_error(t, microhx_abi::Error::InvalidCapability);
        sched::make_runnable(t);
    }
    n.state = NtfnState::Idle;
    if n.irqs != 0 {
        crate::object::irq::forget_notification(n);
    }
}
