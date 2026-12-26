use core::sync::atomic::{AtomicUsize, Ordering};

use hxrt::fault::{Fault, Kind};
use hxrt::sys::abi::CPtr;

use crate::errno::{ENOMEM, Errno};
use crate::spin::Spin;

const WORTH_PAGING: usize = 8 << 20;
const DECIDED: usize = usize::MAX;

static THRESHOLD: AtomicUsize = AtomicUsize::new(WORTH_PAGING);
static RETRIED: Spin<Option<(CPtr, usize)>> = Spin::new(None);

#[inline]
pub(crate) fn before_allocation(size: usize) {
    let threshold = THRESHOLD.load(Ordering::Relaxed);
    if hxrt::heap::grown_bytes().saturating_add(size) >= threshold {
        begin(threshold);
    }
}

#[cold]
fn begin(threshold: usize) {
    let is_first = THRESHOLD
        .compare_exchange(threshold, DECIDED, Ordering::AcqRel, Ordering::Relaxed)
        .is_ok();
    if !is_first {
        return;
    }
    let service = crate::state::lock().and_then(|mut state| state.processes().map(|p| p.service));
    if let Ok(service) = service {
        hxpager::start(service, crate::signal::route_faults_through_pager);
    }
}

pub(crate) fn hold() -> Result<hxpager::Hold, Errno> {
    hxpager::hold().ok_or(Errno(ENOMEM))
}

pub(crate) fn become_child() {
    hxpager::become_child();
    THRESHOLD.store(WORTH_PAGING, Ordering::Relaxed);
}

pub(crate) fn is_worth_a_retry(tcb: CPtr, fault: &Fault) -> bool {
    if fault.kind != Kind::Memory || !hxpager::manages(fault.address) {
        return false;
    }
    let this = Some((tcb, fault.address));
    RETRIED.with(|last| {
        let is_repeated = *last == this;
        *last = this.filter(|_| !is_repeated);
        !is_repeated
    })
}
