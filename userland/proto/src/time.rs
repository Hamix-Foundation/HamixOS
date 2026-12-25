use crate::Cap;

crate::structure! {
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub struct Clock {
        pub realtime_at_zero: i64,
        pub source: u8,
    }
}

pub const SOURCE_NONE: u8 = 0;
pub const SOURCE_FIRMWARE: u8 = 4;

crate::protocol! {
    name "hxtime";
    version (1, 1);
    errors {
        Unsupported = 1,
        NotPermitted = 2,
    }
    messages {
        16 clock() -> Clock;
        17 page() -> Cap;
        18 set(realtime_at_zero: i64) -> ();
    }
}

#[cfg(target_os = "hamixos")]
mod client {
    use core::sync::atomic::{AtomicI64, AtomicUsize, Ordering};

    use hxrt::ipc::Endpoint;
    use hxrt::space;
    use hxrt::sys::abi::Rights;
    use hxrt::sys::invoke::frame_unmap;

    use super::{Cap, Client};
    use crate::ring::PAGE_BYTES;
    use crate::vfs::{NANOS_PER_SECOND, Time};

    const SERVICE: &str = "/svc/time";
    const UNKNOWN: usize = 0;
    const ABSENT: usize = 1;

    static PAGE: AtomicUsize = AtomicUsize::new(UNKNOWN);

    fn receive() -> Option<usize> {
        let client = Client::connect(Endpoint(hxrt::lookup(SERVICE)?)).ok()?;
        let Cap::Slot(frame) = client.page().ok()? else {
            return None;
        };
        let mapped = space::reserve(PAGE_BYTES)
            .and_then(|va| space::map_frame(frame, va, Rights::READ).map(|()| va))
            .ok();
        let Some(va) = mapped else {
            let _ = space::destroy(frame);
            return None;
        };
        match PAGE.compare_exchange(UNKNOWN, va, Ordering::AcqRel, Ordering::Acquire) {
            Ok(_) => Some(va),
            Err(first) => {
                let _ = frame_unmap(frame);
                let _ = space::destroy(frame);
                space::release(va, PAGE_BYTES);
                Some(first)
            }
        }
    }

    pub fn realtime_at_zero() -> Option<i64> {
        let page = match PAGE.load(Ordering::Acquire) {
            ABSENT => return None,
            UNKNOWN => match receive() {
                Some(page) => page,
                None => {
                    PAGE.store(ABSENT, Ordering::Release);
                    return None;
                }
            },
            page => page,
        };
        Some(unsafe { &*(page as *const AtomicI64) }.load(Ordering::Acquire))
    }

    pub fn forget() {
        PAGE.store(UNKNOWN, Ordering::Release);
    }

    pub fn now() -> Time {
        let nanos = realtime_at_zero()
            .unwrap_or(0)
            .saturating_add(hxrt::time::monotonic_ns() as i64);
        let per_second = i64::from(NANOS_PER_SECOND);
        Time {
            seconds: nanos.div_euclid(per_second),
            nanos: nanos.rem_euclid(per_second) as u32,
        }
    }
}

#[cfg(target_os = "hamixos")]
pub use client::{forget, now, realtime_at_zero};
