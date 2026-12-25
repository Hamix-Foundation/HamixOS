use hxproto::proc::signal::{self, LAST};
use hxproto::proc::{Exit, NO_SENDER, QUEUED, ReceivedSignal, SENT};

const NUMBERS: usize = LAST as usize + 1;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Origin {
    pid: u64,
    uid: u32,
    how: u8,
    code: i64,
}

impl Origin {
    pub const SYSTEM: Self = Self::sender(NO_SENDER, 0);

    pub const fn sender(pid: u64, uid: u32) -> Self {
        Self {
            pid,
            uid,
            how: SENT,
            code: 0,
        }
    }

    pub const fn carrying(self, value: i64) -> Self {
        Self {
            how: QUEUED,
            code: value,
            ..self
        }
    }

    pub const fn child(exit: Exit, uid: u32) -> Self {
        Self {
            pid: exit.pid,
            uid,
            how: exit.how,
            code: exit.code,
        }
    }
}

pub struct Pending {
    set: u64,
    origins: [Origin; NUMBERS],
}

impl Pending {
    pub const fn new() -> Self {
        Self {
            set: 0,
            origins: [Origin::SYSTEM; NUMBERS],
        }
    }

    pub const fn is_empty(&self) -> bool {
        self.set == 0
    }

    pub fn add(&mut self, number: u8, origin: Origin) {
        let Some(slot) = self.origins.get_mut(usize::from(number)) else {
            return;
        };
        if self.set & signal::bit(number) == 0 {
            self.set |= signal::bit(number);
            *slot = origin;
        }
    }

    pub const fn discard(&mut self, signals: u64) {
        self.set &= !signals;
    }

    pub const fn take_all(&mut self) -> u64 {
        core::mem::replace(&mut self.set, 0)
    }

    pub fn take(&mut self) -> Option<ReceivedSignal> {
        let number = (1..=LAST).find(|&n| self.set & signal::bit(n) != 0)?;
        let origin = self.origins[usize::from(number)];
        self.discard(signal::bit(number));
        Some(ReceivedSignal {
            number,
            how: origin.how,
            pid: origin.pid,
            uid: origin.uid,
            code: origin.code,
            more: !self.is_empty(),
        })
    }
}
