use core::sync::atomic::{AtomicU64, Ordering};

use hxproto::proc::{LOAD_SCALE, LoadAverage};
use hxrt::sys::invoke::sched_control_cpu_use;
use hxrt::{space, time};

const SAMPLE_NS: u64 = 5 * time::NANOS_PER_SECOND;
const FRACTION_BITS: u32 = 32;
const KEPT_BITS: u32 = 16;
const KEPT_AFTER_SAMPLE: [u64; 3] = [60296, 64453, 65173];

pub struct Load([AtomicU64; 3]);

impl Load {
    pub const fn new() -> Self {
        Self([const { AtomicU64::new(0) }; 3])
    }

    fn record(&self, runnable: u64) {
        let runnable = runnable << FRACTION_BITS;
        for (average, kept) in self.0.iter().zip(KEPT_AFTER_SAMPLE) {
            let before = average.load(Ordering::Relaxed);
            let added = (1 << KEPT_BITS) - kept;
            let after = (before >> KEPT_BITS) * kept + (runnable >> KEPT_BITS) * added;
            average.store(after, Ordering::Relaxed);
        }
    }

    pub fn average(&self) -> LoadAverage {
        let shown = |average: &AtomicU64| {
            let scaled = average.load(Ordering::Relaxed) >> (FRACTION_BITS - LOAD_SCALE.ilog2());
            u32::try_from(scaled).unwrap_or(u32::MAX)
        };
        let [one, five, fifteen] = &self.0;
        LoadAverage {
            one: shown(one),
            five: shown(five),
            fifteen: shown(fifteen),
        }
    }

    pub fn keep(&self) {
        loop {
            if time::sleep_ns(SAMPLE_NS).is_err() {
                return;
            }
            let runnable = (0..)
                .map_while(space::sched_control)
                .filter_map(|control| sched_control_cpu_use(control).ok())
                .map(|cpu| cpu.others_runnable as u64)
                .sum();
            self.record(runnable);
        }
    }
}
