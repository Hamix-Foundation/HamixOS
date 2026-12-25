use core::ptr::null_mut;

use microhx_abi::Error;
use microhx_abi::object::{MAX_REFILLS, MIN_BUDGET_US, SCHED_CONTEXT_BITS};

use super::notification::Notification;
use super::reply::Reply;
use super::tcb::Tcb;
use crate::{sched, smp, time};

#[derive(Clone, Copy, Default)]
pub struct Refill {
    pub time: u64,
    pub amount: u64,
}

#[repr(C)]
pub struct SchedContext {
    pub period: u64,
    pub budget: u64,
    pub consumed: u64,
    pub total: u64,
    pub badge: usize,
    pub cpu: usize,
    pub cpus: usize,
    pub tcb: *mut Tcb,
    pub ntfn: *mut Notification,
    pub reply: *mut Reply,
    pub release_next: *mut SchedContext,
    account: *mut SchedContext,
    accounted: *mut SchedContext,
    account_next: *mut SchedContext,
    pub in_release: bool,
    in_turn: bool,
    head: u8,
    count: u8,
    max: u8,
    refills: [Refill; MAX_REFILLS],
}

const _: () = assert!(core::mem::size_of::<SchedContext>() <= 1 << SCHED_CONTEXT_BITS);

pub fn min_budget() -> u64 {
    time::from_us(MIN_BUDGET_US as u64)
}

impl SchedContext {
    pub fn init(&mut self) {
        unsafe { core::ptr::write_bytes(self as *mut Self as *mut u8, 0, 1 << SCHED_CONTEXT_BITS) };
        self.tcb = null_mut();
        self.ntfn = null_mut();
        self.reply = null_mut();
        self.release_next = null_mut();
        self.account = null_mut();
        self.accounted = null_mut();
        self.account_next = null_mut();
    }

    pub fn configured(&self) -> bool {
        self.budget != 0 && self.count != 0
    }

    pub fn movable(&self) -> bool {
        self.cpus & !(1 << self.cpu) != 0
    }

    pub fn allows(&self, cpu: usize) -> bool {
        cpu < usize::BITS as usize && self.cpus & 1 << cpu != 0
    }

    pub fn round_robin(&self) -> bool {
        self.budget == self.period
    }

    fn first(&self) -> usize {
        usize::from(self.head)
    }

    fn at(&self, i: usize) -> usize {
        (self.first() + i) % usize::from(self.max)
    }

    pub fn head(&self) -> Refill {
        self.refills[self.first()]
    }

    fn pop_head(&mut self) -> Refill {
        let r = self.refills[self.first()];
        self.head = self.at(1) as u8;
        self.count -= 1;
        r
    }

    fn push_tail(&mut self, r: Refill) {
        let i = self.at(usize::from(self.count));
        self.refills[i] = r;
        self.count += 1;
    }

    pub fn configure(&mut self, budget: u64, period: u64, refills: usize, badge: usize, cpu: usize, cpus: usize) {
        self.budget = budget;
        self.period = period;
        self.badge = badge;
        self.cpu = cpu;
        self.cpus = cpus | 1 << cpu;
        self.max = if budget == period {
            1
        } else {
            refills.clamp(2, MAX_REFILLS) as u8
        };
        self.in_turn = false;
        self.head = 0;
        self.count = 1;
        self.refills[0] = Refill {
            time: time::now(),
            amount: budget,
        };
    }

    pub fn ready(&self, now: u64) -> bool {
        self.count != 0 && (self.round_robin() || self.head().time <= now)
    }

    pub fn sufficient(&self) -> bool {
        self.count != 0 && self.head().amount >= min_budget()
    }

    pub fn runnable(&self) -> bool {
        self.configured() && (self.round_robin() || self.ready(time::now())) && self.sufficient()
    }

    pub fn refill_round_robin(&mut self) {
        self.refills[self.first()].amount = self.budget;
        self.in_turn = false;
    }

    pub fn begin_turn(&mut self) {
        self.in_turn = true;
    }

    pub fn resumes_turn(&self) -> bool {
        self.in_turn && self.sufficient()
    }

    fn schedule_used(&mut self, r: Refill) {
        if self.count == 0 {
            self.push_tail(r);
            return;
        }
        let last = self.at(usize::from(self.count - 1));
        let tail = &mut self.refills[last];
        if r.time <= tail.time + tail.amount {
            tail.amount += r.amount;
        } else if self.count == self.max {
            tail.time = r.time;
            tail.amount += r.amount;
        } else {
            self.push_tail(r);
        }
    }

    fn merge_short_head(&mut self) {
        let min = min_budget();
        while self.count > 1 && self.head().amount < min {
            let h = self.pop_head();
            self.refills[self.first()].amount += h.amount;
        }
    }

    pub fn charge(&mut self, used: u64, now: u64) {
        self.consumed += used;
        if self.count == 0 {
            return;
        }
        if self.round_robin() {
            let h = &mut self.refills[self.first()];
            h.amount = h.amount.saturating_sub(used);
            return;
        }
        let mut left = used;
        while left > 0 && self.count > 0 && self.head().time <= now {
            let h = self.head();
            let take = left.min(h.amount);
            left -= take;
            if take == h.amount {
                self.pop_head();
            } else {
                let hm = &mut self.refills[self.first()];
                hm.amount -= take;
                hm.time += take;
            }
            self.schedule_used(Refill {
                time: h.time + self.period,
                amount: take,
            });
        }
        self.merge_short_head();
    }

    pub fn unblock_check(&mut self, now: u64) {
        if self.round_robin() || self.count == 0 || self.head().time > now {
            return;
        }
        self.refills[self.first()].time = now;
        while self.count > 1 {
            let h = self.head();
            let next = self.refills[self.at(1)];
            if next.time > h.time + h.amount {
                break;
            }
            self.pop_head();
            self.refills[self.first()] = Refill {
                time: h.time,
                amount: h.amount + next.amount,
            };
        }
    }

    pub fn exhausted(&self, now: u64) -> bool {
        !(self.ready(now) && self.sufficient())
    }

    pub fn budget_end(&self, started: u64) -> u64 {
        started + self.head().amount
    }
}

pub fn holder(sc: *mut SchedContext) -> Option<&'static mut Tcb> {
    unsafe { sc.as_mut().and_then(|s| s.tcb.as_mut()) }
}

pub fn bind_tcb(sc: &mut SchedContext, t: &mut Tcb) {
    sc.tcb = t;
    t.sc = sc;
    sched::admit(t);
}

pub fn unbind_tcb(sc: &mut SchedContext) {
    if let Some(t) = unsafe { sc.tcb.as_mut() } {
        smp::stall(t);
        sched::dequeue(t);
        t.sc = null_mut();
    }
    sc.tcb = null_mut();
    sched::release_remove(sc);
}

pub fn donate(sc: &mut SchedContext, to: &mut Tcb) {
    if let Some(from) = unsafe { sc.tcb.as_mut() } {
        if core::ptr::eq(from, to) {
            return;
        }
        sched::dequeue(from);
        from.sc = null_mut();
    }
    sched::release_remove(sc);
    sc.tcb = to;
    to.sc = sc;
    if !to.queued {
        to.affinity = sc.cpu;
    }
    sched::admit(to);
}

pub fn push_reply(sc: &mut SchedContext, r: &mut Reply) {
    r.sc = sc;
    r.next = sc.reply;
    sc.reply = r;
}

pub fn pop_reply(r: &mut Reply) -> Option<&'static mut SchedContext> {
    let sc = unsafe { r.sc.as_mut() }?;
    let mut link: *mut *mut Reply = &mut sc.reply;
    unsafe {
        while !(*link).is_null() {
            if core::ptr::eq(*link, r) {
                *link = r.next;
                break;
            }
            link = &mut (**link).next;
        }
    }
    r.sc = null_mut();
    r.next = null_mut();
    Some(sc)
}

pub fn bind_notification(sc: &mut SchedContext, n: &mut Notification) {
    sc.ntfn = n;
    n.sc = sc;
}

pub fn unbind_notification(sc: &mut SchedContext) {
    if let Some(n) = unsafe { sc.ntfn.as_mut() } {
        n.sc = null_mut();
    }
    sc.ntfn = null_mut();
}

pub fn lend_from_notification(n: &mut Notification, t: &mut Tcb) {
    if let Some(sc) = unsafe { n.sc.as_mut() }
        && t.sc.is_null()
        && sc.tcb.is_null()
    {
        sc.tcb = t;
        t.sc = sc;
        t.affinity = sc.cpu;
    }
}

pub fn return_to_notification(t: &mut Tcb, n: *mut Notification) {
    if let Some(sc) = unsafe { t.sc.as_mut() }
        && !n.is_null()
        && core::ptr::eq(sc.ntfn, n)
    {
        sched::dequeue(t);
        t.sc = null_mut();
        sc.tcb = null_mut();
        sched::release_remove(sc);
    }
}

pub fn charge_total(sc: &mut SchedContext, used: u64) {
    sc.total += used;
    if let Some(account) = unsafe { sc.account.as_mut() } {
        account.total += used;
    }
}

pub fn set_account(sc: &mut SchedContext, account: &mut SchedContext) -> Result<(), Error> {
    let nested = !account.account.is_null() || !sc.accounted.is_null();
    if core::ptr::eq(sc, account) || nested {
        return Err(Error::IllegalOperation);
    }
    leave_account(sc);
    sc.account = account;
    sc.account_next = account.accounted;
    account.accounted = sc;
    Ok(())
}

fn leave_account(sc: &mut SchedContext) {
    let Some(account) = (unsafe { sc.account.as_mut() }) else {
        return;
    };
    let mut link: *mut *mut SchedContext = &mut account.accounted;
    while let Some(member) = unsafe { (*link).as_mut() } {
        if core::ptr::eq(member, sc) {
            unsafe { *link = sc.account_next };
            break;
        }
        link = &mut member.account_next;
    }
    sc.account = null_mut();
    sc.account_next = null_mut();
}

fn dissolve_account(sc: &mut SchedContext) {
    while let Some(member) = unsafe { sc.accounted.as_mut() } {
        sc.accounted = member.account_next;
        member.account = null_mut();
        member.account_next = null_mut();
    }
}

pub fn finalise(sc: &mut SchedContext) {
    leave_account(sc);
    dissolve_account(sc);
    unbind_tcb(sc);
    unbind_notification(sc);
    while let Some(r) = unsafe { sc.reply.as_mut() } {
        sc.reply = r.next;
        r.sc = null_mut();
        r.next = null_mut();
    }
    sched::forget_sc(sc);
}
