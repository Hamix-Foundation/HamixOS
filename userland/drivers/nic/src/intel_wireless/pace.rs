use super::orders::LADDER;

const WINDOW: u32 = 24;
const HARD_LIMIT: u32 = WINDOW / 3;
const EASY_LIMIT: u32 = WINDOW / 10;
const START: usize = 3;
const PATIENCE: u32 = 1;
const PATIENCE_MAX: u32 = 32;

pub struct Pace {
    level: usize,
    sent: u32,
    hard: u32,
    easy_windows: u32,
    needed: u32,
    has_just_risen: bool,
}

impl Pace {
    pub const fn new() -> Self {
        Self {
            level: START,
            sent: 0,
            hard: 0,
            easy_windows: 0,
            needed: PATIENCE,
            has_just_risen: false,
        }
    }

    pub fn level(&self) -> usize {
        self.level
    }

    pub fn note(&mut self, was_hard: bool) -> bool {
        self.sent += 1;
        self.hard += u32::from(was_hard);
        if self.hard > HARD_LIMIT {
            self.fall()
        } else if self.sent >= WINDOW {
            self.finish_window()
        } else {
            false
        }
    }

    fn clear(&mut self) {
        self.sent = 0;
        self.hard = 0;
    }

    fn fall(&mut self) -> bool {
        self.clear();
        self.easy_windows = 0;
        if self.has_just_risen {
            self.needed = (self.needed * 2).min(PATIENCE_MAX);
        }
        self.has_just_risen = false;
        let lower = (self.level + 1).min(LADDER.len() - 1);
        core::mem::replace(&mut self.level, lower) != lower
    }

    fn finish_window(&mut self) -> bool {
        let is_easy = self.hard <= EASY_LIMIT;
        self.clear();
        self.easy_windows = if is_easy { self.easy_windows + 1 } else { 0 };
        if self.has_just_risen && is_easy {
            self.has_just_risen = false;
            self.needed = PATIENCE;
        }
        if self.easy_windows < self.needed || self.level == 0 {
            return false;
        }
        self.easy_windows = 0;
        self.level -= 1;
        self.has_just_risen = true;
        true
    }
}
