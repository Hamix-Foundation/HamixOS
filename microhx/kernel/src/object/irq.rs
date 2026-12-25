use core::ptr::null_mut;

use microhx_abi::Error;

use super::notification::{self, Notification};
use crate::cap::{Cap, Cte, cte};
use crate::sync::Global;

pub const MAX_IRQS: usize = 1024 + 64;

#[derive(Clone, Copy, PartialEq, Eq)]
enum IrqState {
    Free,
    Reserved,
    Handler { ntfn: *mut Notification, badge: usize },
}

static IRQS: Global<[IrqState; MAX_IRQS]> = Global::new([IrqState::Free; MAX_IRQS]);

pub fn reserve(irq: usize) {
    IRQS.get()[irq] = IrqState::Reserved;
}

pub fn issue_handler(irq: usize, control: *mut Cte, dest: *mut Cte) -> Result<(), Error> {
    if irq >= MAX_IRQS.min(crate::arch::irq::count()) {
        return Err(Error::RangeError);
    }
    let irq = crate::nospec::index(irq, MAX_IRQS);
    cte::ensure_empty(dest)?;
    let s = &mut IRQS.get()[irq];
    if *s != IrqState::Free {
        return Err(Error::RevokeFirst);
    }
    crate::arch::irq::route(irq)?;
    *s = IrqState::Handler {
        ntfn: null_mut(),
        badge: 0,
    };
    cte::insert(Cap::irq_handler(irq), control, dest);
    Ok(())
}

pub fn issue_msi(irq: usize, device: usize, control: *mut Cte, dest: *mut Cte) -> Result<(usize, usize), Error> {
    if irq >= MAX_IRQS {
        return Err(Error::RangeError);
    }
    let irq = crate::nospec::index(irq, MAX_IRQS);
    let (addr, data) = crate::arch::irq::msi(irq, device)?;
    let s = &mut IRQS.get()[irq];
    if *s != IrqState::Free {
        return Err(Error::RevokeFirst);
    }
    if let Err(e) = cte::ensure_empty(dest) {
        crate::arch::irq::unroute(irq);
        return Err(e);
    }
    *s = IrqState::Handler {
        ntfn: null_mut(),
        badge: 0,
    };
    cte::insert(Cap::irq_handler(irq), control, dest);
    Ok((addr, data))
}

fn bind(irq: usize, state: IrqState) {
    let s = &mut IRQS.get()[irq];
    if let IrqState::Handler { ntfn, .. } = *s
        && let Some(n) = unsafe { ntfn.as_mut() }
    {
        n.irqs -= 1;
    }
    if let IrqState::Handler { ntfn, .. } = state
        && let Some(n) = unsafe { ntfn.as_mut() }
    {
        n.irqs += 1;
    }
    *s = state;
}

pub fn set_notification(irq: usize, ntfn: &Cap) {
    bind(
        irq,
        IrqState::Handler {
            ntfn: crate::mem::phys_ptr::<Notification>(ntfn.ptr()),
            badge: ntfn.badge(),
        },
    );
    crate::arch::irq::unmask(irq);
}

pub fn ack(irq: usize) {
    crate::arch::irq::unmask(irq);
}

pub fn unset_notification(irq: usize) {
    crate::arch::irq::mask(irq);
    if let IrqState::Handler { .. } = IRQS.get()[irq] {
        bind(
            irq,
            IrqState::Handler {
                ntfn: null_mut(),
                badge: 0,
            },
        );
    }
}

pub fn clear(irq: usize) {
    crate::arch::irq::mask(irq);
    crate::arch::irq::unroute(irq);
    bind(irq, IrqState::Free);
}

pub fn forget_notification(n: *mut Notification) {
    for s in IRQS.get().iter_mut() {
        if let IrqState::Handler { ntfn, .. } = s
            && *ntfn == n
        {
            unsafe { (**ntfn).irqs -= 1 };
            *ntfn = null_mut();
        }
    }
}

pub fn local(irq: usize) -> bool {
    match IRQS.get().get(irq).copied() {
        Some(IrqState::Handler { ntfn, .. }) => ntfn.is_null() || crate::cluster::local(ntfn),
        _ => true,
    }
}

pub fn deliver(irq: usize) {
    crate::arch::irq::mask(irq);
    if let Some(IrqState::Handler { ntfn, badge }) = IRQS.get().get(irq).copied()
        && !ntfn.is_null()
    {
        notification::signal(unsafe { &mut *ntfn }, badge);
    }
}
