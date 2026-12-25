use crate::time::Instant;

use super::RttEstimator;

pub(super) mod no_control;

pub(super) mod reno;

#[allow(unused_variables)]
pub(super) trait Controller {
    fn window(&self) -> usize;

    fn set_remote_window(&mut self, remote_window: usize) {}

    fn on_ack(&mut self, now: Instant, len: usize, rtt: &RttEstimator) {}

    fn on_retransmit(&mut self, now: Instant) {}

    fn on_duplicate_ack(&mut self, now: Instant) {}

    fn pre_transmit(&mut self, now: Instant) {}

    fn post_transmit(&mut self, now: Instant, len: usize) {}

    fn set_mss(&mut self, mss: usize) {}
}

#[derive(Debug)]

pub(super) enum AnyController {
    None(no_control::NoControl),

    Reno(reno::Reno),
}

impl AnyController {
    #[allow(unreachable_code)]
    #[inline]
    pub fn new() -> Self {
        {
            return AnyController::Reno(reno::Reno::new());
        }

        AnyController::None(no_control::NoControl)
    }

    #[inline]
    pub fn inner_mut(&mut self) -> &mut dyn Controller {
        match self {
            AnyController::None(n) => n,

            AnyController::Reno(r) => r,
        }
    }

    #[inline]
    pub fn inner(&self) -> &dyn Controller {
        match self {
            AnyController::None(n) => n,

            AnyController::Reno(r) => r,
        }
    }
}
