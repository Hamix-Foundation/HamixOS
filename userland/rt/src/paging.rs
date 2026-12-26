use core::ptr::null_mut;
use core::sync::atomic::{AtomicPtr, Ordering};

use microhx_sys::abi::{CPtr, Error};

pub struct Pager {
    pub extend: fn(usize) -> Result<(), Error>,
    pub route: fn(CPtr, CPtr) -> Result<CPtr, Error>,
}

static PAGER: AtomicPtr<Pager> = AtomicPtr::new(null_mut());

pub(crate) fn pager() -> Option<&'static Pager> {
    unsafe { PAGER.load(Ordering::Acquire).as_ref() }
}

pub fn install(pager: &'static Pager) {
    PAGER.store((&raw const *pager).cast_mut(), Ordering::Release);
}

pub fn uninstall() {
    PAGER.store(null_mut(), Ordering::Release);
}

pub fn route(tcb: CPtr, handler: CPtr) -> Option<CPtr> {
    pager().and_then(|pager| (pager.route)(tcb, handler).ok())
}
