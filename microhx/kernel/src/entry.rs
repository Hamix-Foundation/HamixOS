use crate::fault::{self, Fault};
use crate::object::tcb::Tcb;
use crate::{arch, object, sched, smp};

pub fn lock() {
    crate::trace::wake();
    crate::idle::wake();
    smp::enter();
    smp::take_stalled();
}

fn lock_for_thread() -> Option<&'static mut Tcb> {
    crate::trace::wake();
    crate::idle::wake();
    smp::enter();
    if smp::take_stalled() {
        return None;
    }
    sched::current().filter(|t| t.is_runnable())
}

pub fn interrupt(irq: usize) -> ! {
    crate::trace::record(crate::trace::Kind::Interrupt, irq);
    if irq == arch::irq::IPI {
        arch::irq::eoi(irq);
        sched::exit_kernel()
    }
    if irq == arch::timer::irq() {
        sched::tick();
    } else {
        if !object::irq::local(irq) && smp::upgrade() {
            smp::take_stalled();
        }
        object::irq::deliver(irq);
    }
    arch::irq::eoi(irq);
    sched::exit_kernel()
}

pub fn irq(irq: usize) -> ! {
    lock();
    interrupt(irq)
}

pub fn nothing() -> ! {
    lock();
    sched::exit_kernel()
}

fn upgrade_for_thread(t: &'static mut Tcb) -> Option<&'static mut Tcb> {
    if !smp::upgrade() {
        return Some(t);
    }
    if smp::take_stalled() {
        return None;
    }
    sched::current().filter(|t| t.is_runnable())
}

pub fn syscall(t: &mut Tcb) -> ! {
    t.ctx.syscall_restart();
    let Some(mut t) = lock_for_thread() else {
        sched::exit_kernel()
    };
    if !crate::syscall::local(t) {
        match upgrade_for_thread(t) {
            Some(u) => t = u,
            None => sched::exit_kernel(),
        }
    }
    t.ctx.syscall_advance();
    crate::syscall::handle(t)
}

pub fn user_fault(f: Fault) -> ! {
    if let Some(t) = lock_for_thread() {
        fault::raise(t, f);
    }
    sched::exit_kernel()
}

pub fn vector_trap(f: Fault) -> ! {
    if let Some(t) = lock_for_thread()
        && !crate::fpu::vector_trap(t)
    {
        fault::raise(t, f);
    }
    sched::exit_kernel()
}

pub fn fpu_trap(f: Fault) -> ! {
    if let Some(t) = lock_for_thread()
        && !crate::fpu::claim(t)
    {
        fault::raise(t, f);
    }
    sched::exit_kernel()
}
