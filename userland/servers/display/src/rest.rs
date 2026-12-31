const NS_PER_SECOND: u64 = 1_000_000_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Touch {
    Ordinary,
    Wakes,
}

#[derive(Default)]
pub struct Rest {
    after_ns: Option<u64>,
    touched: u64,
    is_resting: bool,
}

impl Rest {
    pub fn set(&mut self, idle_seconds: u32, now: u64) {
        self.after_ns = (idle_seconds != 0).then(|| u64::from(idle_seconds) * NS_PER_SECOND);
        self.touched = now;
    }

    pub fn touch(&mut self, now: u64) -> Touch {
        self.touched = now;
        match core::mem::replace(&mut self.is_resting, false) {
            true => Touch::Wakes,
            false => Touch::Ordinary,
        }
    }

    pub fn is_due(&mut self, now: u64) -> bool {
        let is_due = self
            .after_ns
            .is_some_and(|after| now.saturating_sub(self.touched) >= after);
        is_due && !core::mem::replace(&mut self.is_resting, true)
    }
}
