use core::sync::atomic::{AtomicUsize, Ordering};

use hxrt::space;
use hxrt::sys::abi::CPtr;
use hxrt::sys::invoke::cnode_describe;

const CPTR_DEPTH: usize = usize::BITS as usize;

static REQUESTS_TAKEN: AtomicUsize = AtomicUsize::new(0);

pub(crate) fn request_taken() {
    REQUESTS_TAKEN.fetch_add(1, Ordering::Release);
}

pub struct Holder {
    given: CPtr,
    given_during: usize,
    reached: bool,
}

impl Holder {
    pub fn new(given: CPtr) -> Self {
        Self {
            given,
            given_during: REQUESTS_TAKEN.load(Ordering::Acquire),
            reached: false,
        }
    }

    pub fn is_gone(&mut self) -> bool {
        self.reached |= REQUESTS_TAKEN.load(Ordering::Acquire) != self.given_during;
        let lent = cnode_describe(space::cnode(), self.given, CPTR_DEPTH).is_ok_and(|found| found.lent);
        self.reached |= lent;
        self.reached && !lent
    }

    pub fn revoke(self) {
        let _ = space::revoke_and_destroy(self.given);
    }
}
