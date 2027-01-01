use hxrt::sync::Mutex;
use hxrt::sys::abi::Error;
use hxrt::sys::invoke::{Energy, sched_control_energy};
use hxrt::{space, time};

const LEAST_STEP_NS: u64 = 200_000_000;
const MICROJOULES: u64 = 1_000_000;
const FIRST_CPU: usize = 0;

struct Reading {
    counter: u32,
    at: u64,
    total: u64,
}

pub struct Meter(Mutex<Option<Reading>>);

fn read() -> Option<Energy> {
    sched_control_energy(space::sched_control(FIRST_CPU)?).ok()
}

impl Meter {
    pub fn new() -> Result<Self, Error> {
        Mutex::new(None).map(Self)
    }

    pub fn microjoules(&self) -> Option<u64> {
        let now = time::monotonic_ns();
        let mut last = self.0.lock();
        if let Some(reading) = last.as_ref().filter(|reading| now - reading.at < LEAST_STEP_NS) {
            return Some(reading.total);
        }
        let energy = read()?;
        let total = last.as_ref().map_or(0, |reading| {
            let spent = u64::from(energy.counter.wrapping_sub(reading.counter));
            reading.total + ((spent * MICROJOULES) >> energy.units_per_joule_bits)
        });
        *last = Some(Reading {
            counter: energy.counter,
            at: now,
            total,
        });
        Some(total)
    }
}
