use core::ptr::null_mut;

use microhx_abi::syscall::{MSG_REGS_IN_CPU, REG_CPTR, REG_INFO, REG_MR0, REG_REPLY};
use microhx_abi::{MessageInfo, Rights};

use crate::cap::lookup::lookup_cap;
use crate::cap::{Cap, CapType};
use crate::object::endpoint::{self, Endpoint, EpState};
use crate::object::notification::NtfnState;
use crate::object::obj;
use crate::object::reply::Reply;
use crate::object::sched_context::{self, SchedContext};
use crate::object::tcb::{State, Tcb};
use crate::{sched, smp};

fn short_message(t: &Tcb) -> Option<MessageInfo> {
    let info = MessageInfo(t.ctx.reg(REG_INFO));
    (info.extra_caps() == 0 && info.length() <= MSG_REGS_IN_CPU && !t.in_fault).then_some(info)
}

fn copy(from: &Tcb, to: &mut Tcb, info: MessageInfo, badge: usize) {
    for i in 0..info.length() {
        to.ctx.set_reg(REG_MR0 + i, from.ctx.reg(REG_MR0 + i));
    }
    to.ctx.set_reg(REG_CPTR, badge);
    to.ctx
        .set_reg(REG_INFO, MessageInfo::new(info.label(), 0, 0, info.length()).0);
}

fn endpoint_cap(t: &Tcb, cptr: usize, right: Rights) -> Option<(&'static mut Endpoint, Cap)> {
    let (_, cap) = lookup_cap(t.cspace.cap, cptr).ok()?;
    (cap.cap_type() == CapType::Endpoint && cap.rights().contains(right) && crate::cluster::local_pa(cap.ptr()))
        .then(|| (obj(cap.ptr()), cap))
}

fn switchable(to: &Tcb, from: &Tcb, sc: &SchedContext) -> bool {
    sc.cpu == smp::cpu_id() && to.domain == from.domain && sc.runnable()
}

pub fn call(t: &mut Tcb) {
    let Some(info) = short_message(t) else { return };
    let Some((ep, cap)) = endpoint_cap(t, t.ctx.reg(REG_CPTR), Rights::WRITE) else {
        return;
    };
    if ep.state != EpState::Recv {
        return;
    }
    let receiver = unsafe { &mut *ep.head };
    let State::BlockedOnRecv { reply, .. } = receiver.state else {
        return;
    };
    let Some(r) = (unsafe { reply.as_mut() }) else {
        return;
    };
    if !r.caller.is_null() {
        return;
    }
    let donate = receiver.sc.is_null();
    let Some(sc) = (unsafe { (if donate { t.sc } else { receiver.sc }).as_mut() }) else {
        return;
    };
    if !donate {
        sched::draw_near(sc, receiver);
    }
    if !switchable(receiver, t, sc) {
        return;
    }
    endpoint::dequeue(ep, receiver);
    copy(t, receiver, info, cap.badge());
    r.receiver = null_mut();
    r.caller = t;
    sched::dequeue(t);
    let accepts_caps = cap.rights().contains(Rights::GRANT) || cap.rights().contains(Rights::GRANT_REPLY);
    t.state = State::BlockedOnReply { reply, accepts_caps };
    if donate {
        sched_context::push_reply(sc, r);
        sched_context::donate(sc, receiver);
    }
    crate::trace::record_as(crate::trace::Kind::Fastpath, t.tid, 0);
    sched::switch_to(receiver)
}

fn bound_notification_pending(t: &Tcb) -> bool {
    let Some(n) = (unsafe { t.bound_ntfn.as_ref() }) else {
        return false;
    };
    let lent = unsafe { t.sc.as_ref() }.is_some_and(|sc| core::ptr::eq(sc.ntfn, n));
    n.state == NtfnState::Active || lent
}

pub fn reply_recv(t: &mut Tcb) {
    let Some(info) = short_message(t) else { return };
    if bound_notification_pending(t) {
        return;
    }
    let Ok((_, rcap)) = lookup_cap(t.cspace.cap, t.ctx.reg(REG_REPLY)) else {
        return;
    };
    if rcap.cap_type() != CapType::Reply || !crate::cluster::local_pa(rcap.ptr()) {
        return;
    }
    let r = obj::<Reply>(rcap.ptr());
    let Some(caller) = (unsafe { r.caller.as_mut() }) else {
        return;
    };
    if caller.in_fault {
        return;
    }
    let returning = !r.sc.is_null();
    let Some(sc) = (unsafe { (if returning { r.sc } else { caller.sc }).as_mut() }) else {
        return;
    };
    if !returning {
        sched::draw_near(sc, caller);
    }
    if !switchable(caller, t, sc) {
        return;
    }
    let Some((ep, _)) = endpoint_cap(t, t.ctx.reg(REG_CPTR), Rights::READ) else {
        return;
    };
    if ep.state == EpState::Send {
        return;
    }
    r.caller = null_mut();
    copy(t, caller, info, 0);
    if returning {
        sched_context::pop_reply(r);
        sched_context::donate(sc, caller);
    }
    sched::dequeue(t);
    t.state = State::BlockedOnRecv { ep, reply: r };
    r.receiver = t;
    ep.state = EpState::Recv;
    endpoint::enqueue(ep, t);
    crate::trace::record_as(crate::trace::Kind::Fastpath, t.tid, 1);
    sched::switch_to(caller)
}
