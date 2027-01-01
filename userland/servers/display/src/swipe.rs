use hxproto::input::SCROLL_UNIT;

use crate::effects::WHOLE;

const FULL: i64 = 260 * SCROLL_UNIT as i64;
const FLICK_PER_SECOND: i64 = FULL;
const PAUSE_NS: u64 = 120_000_000;
const NS_PER_SECOND: i64 = 1_000_000_000;

pub struct Swipe {
    climbed: i64,
    speed: i64,
    seen: u64,
}

impl Swipe {
    pub const fn new(openness: i32, now: u64) -> Self {
        Self {
            climbed: openness as i64 * FULL / WHOLE as i64,
            speed: 0,
            seen: now,
        }
    }

    pub fn climb(&mut self, down: i32, now: u64) -> i32 {
        let moved = -i64::from(down);
        let passed = now.saturating_sub(self.seen).clamp(1, PAUSE_NS) as i64;
        self.speed = (self.speed + moved * NS_PER_SECOND / passed) / 2;
        self.seen = now;
        self.climbed = (self.climbed + moved).clamp(0, FULL);
        (self.climbed * i64::from(WHOLE) / FULL) as i32
    }

    pub fn opens(&self, now: u64) -> bool {
        let is_flick = now.saturating_sub(self.seen) < PAUSE_NS && self.speed.abs() >= FLICK_PER_SECOND;
        match is_flick {
            true => self.speed > 0,
            false => self.climbed >= FULL / 2,
        }
    }
}
