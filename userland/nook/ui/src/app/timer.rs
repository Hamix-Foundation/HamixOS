use alloc::vec::Vec;

use hxrt::ipc::Notification;
use hxrt::time;

pub struct Timer {
    alarm: Option<time::Timer>,
    waker: Notification,
    deadlines: Vec<u64>,
}

impl Timer {
    pub fn start(waker: Notification) -> Option<Self> {
        match time::Timer::new(waker) {
            Ok(alarm) => Some(Self {
                alarm: Some(alarm),
                waker,
                deadlines: Vec::new(),
            }),
            Err(e) => {
                hxrt::println!("nook-ui: no timer: {e:?}");
                let _ = waker.destroy();
                None
            }
        }
    }

    pub fn after(&mut self, ns: u64) {
        self.deadlines
            .push(time::ticks().saturating_add(time::ns_to_ticks(ns.max(1))));
        self.arm();
    }

    pub fn arm(&mut self) {
        let now = time::ticks();
        self.deadlines.retain(|&d| d > now);
        if let (Some(alarm), Some(&next)) = (&self.alarm, self.deadlines.iter().min()) {
            alarm.at(next);
        }
    }
}

impl Drop for Timer {
    fn drop(&mut self) {
        if let Some(alarm) = self.alarm.take() {
            let _ = alarm.destroy();
        }
        let _ = self.waker.destroy();
    }
}
