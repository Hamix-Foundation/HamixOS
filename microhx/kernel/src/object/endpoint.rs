use core::ptr::null_mut;

use super::reply::{self, Reply};
use super::sched_context;
use super::tcb::{State, Tcb};
use crate::ipc;
use crate::sched;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum EpState {
    Idle,
    Send,
    Recv,
}

#[repr(C)]
pub struct Endpoint {
    pub state: EpState,
    pub head: *mut Tcb,
    pub tail: *mut Tcb,
}

impl Endpoint {
    pub fn init(&mut self) {
        self.state = EpState::Idle;
        self.head = null_mut();
        self.tail = null_mut();
    }
}

pub fn enqueue(ep: &mut Endpoint, t: &mut Tcb) {
    t.ep_next = null_mut();
    t.ep_prev = ep.tail;
    if ep.tail.is_null() {
        ep.head = t;
    } else {
        unsafe { (*ep.tail).ep_next = t };
    }
    ep.tail = t;
}

pub fn dequeue(ep: &mut Endpoint, t: &mut Tcb) {
    if t.ep_prev.is_null() {
        ep.head = t.ep_next;
    } else {
        unsafe { (*t.ep_prev).ep_next = t.ep_next };
    }
    if t.ep_next.is_null() {
        ep.tail = t.ep_prev;
    } else {
        unsafe { (*t.ep_next).ep_prev = t.ep_prev };
    }
    t.ep_next = null_mut();
    t.ep_prev = null_mut();
    if ep.head.is_null() {
        ep.state = EpState::Idle;
    }
}

fn pop(ep: &mut Endpoint) -> &'static mut Tcb {
    let t = unsafe { &mut *ep.head };
    dequeue(ep, t);
    t
}

pub struct SendArgs {
    pub badge: usize,
    pub grant: bool,
    pub grant_reply: bool,
    pub call: bool,
    pub blocking: bool,
}

pub fn send(ep: &mut Endpoint, sender: &mut Tcb, a: SendArgs) {
    match ep.state {
        EpState::Idle | EpState::Send => {
            if a.blocking {
                sched::dequeue(sender);
                sender.state = State::BlockedOnSend {
                    ep,
                    badge: a.badge,
                    grant: a.grant,
                    grant_reply: a.grant_reply,
                    call: a.call || sender.in_fault,
                };
                ep.state = EpState::Send;
                enqueue(ep, sender);
            }
        }
        EpState::Recv => {
            let receiver = pop(ep);
            let State::BlockedOnRecv { reply, .. } = receiver.state else {
                unreachable!()
            };
            ipc::transfer(
                sender,
                receiver,
                a.badge,
                a.grant,
                crate::mem::virt_to_phys(ep as *mut Endpoint as usize),
            );
            let call = a.call || sender.in_fault;
            if call {
                link_reply(sender, reply, a.grant || a.grant_reply);
                donate_on_call(sender, receiver, reply);
            }
            if !reply.is_null() {
                unsafe { (*reply).receiver = null_mut() };
            }
            sched::make_runnable(receiver);
        }
    }
}

fn link_reply(caller: &mut Tcb, reply: *mut Reply, accepts_caps: bool) {
    sched::dequeue(caller);
    if reply.is_null() {
        caller.state = State::Inactive;
        return;
    }
    let r = unsafe { &mut *reply };
    if let Some(old) = unsafe { r.caller.as_mut() } {
        reply::cancel_caller(r);
        old.state = State::Inactive;
    }
    r.caller = caller;
    caller.state = State::BlockedOnReply { reply, accepts_caps };
}

fn donate_on_call(caller: &mut Tcb, receiver: &mut Tcb, reply: *mut Reply) {
    let Some(r) = (unsafe { reply.as_mut() }) else {
        return;
    };
    if !receiver.sc.is_null() || crate::fault::is_timeout(caller) {
        return;
    }
    if let Some(sc) = unsafe { caller.sc.as_mut() } {
        sched_context::push_reply(sc, r);
        sched_context::donate(sc, receiver);
    }
}

pub fn receive(ep: &mut Endpoint, receiver: &mut Tcb, reply: *mut Reply, blocking: bool) {
    if !receiver.bound_ntfn.is_null() && super::notification::poll_bound(receiver) {
        return;
    }
    match ep.state {
        EpState::Idle | EpState::Recv => {
            if blocking {
                sched::dequeue(receiver);
                sched_context::return_to_notification(receiver, receiver.bound_ntfn);
                receiver.state = State::BlockedOnRecv { ep, reply };
                if !reply.is_null() {
                    unsafe { (*reply).receiver = receiver };
                }
                ep.state = EpState::Recv;
                enqueue(ep, receiver);
            } else {
                ipc::set_nothing(receiver);
            }
        }
        EpState::Send => {
            let sender = pop(ep);
            let State::BlockedOnSend {
                badge,
                grant,
                grant_reply,
                call,
                ..
            } = sender.state
            else {
                unreachable!()
            };
            ipc::transfer(
                sender,
                receiver,
                badge,
                grant,
                crate::mem::virt_to_phys(ep as *mut Endpoint as usize),
            );
            if call {
                link_reply(sender, reply, grant || grant_reply);
                donate_on_call(sender, receiver, reply);
                sched::admit(receiver);
            } else {
                sched::make_runnable(sender);
            }
        }
    }
}

fn abandon(t: &mut Tcb) {
    if t.in_fault {
        t.in_fault = false;
        t.state = State::Inactive;
        return;
    }
    ipc::set_error(t, microhx_abi::Error::InvalidCapability);
    sched::make_runnable(t);
}

pub fn cancel_all(ep: &mut Endpoint) {
    while !ep.head.is_null() {
        abandon(pop(ep));
    }
    ep.state = EpState::Idle;
}

pub fn cancel_badged(ep: &mut Endpoint, badge: usize) {
    let mut cur = ep.head;
    while !cur.is_null() {
        let t = unsafe { &mut *cur };
        cur = t.ep_next;
        if let State::BlockedOnSend { badge: b, .. } = t.state
            && b == badge
        {
            dequeue(ep, t);
            abandon(t);
        }
    }
}
