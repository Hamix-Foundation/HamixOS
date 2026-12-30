const ONE: i64 = 1 << 16;
const TOUCH_UNIT: i64 = ONE / 16;
const NS_PER_MS: u64 = 1_000_000;
const LONGEST_STEP_MS: u64 = 100;
const COAST_MS: i64 = 325;
const SPRING_MS: i64 = 85;
const GLIDE_MS: i64 = 55;
const SLOWEST: i64 = ONE / 50;
const FASTEST: i64 = 12 * ONE;
const NEAR: i64 = ONE / 2;
const STIFFNESS: i64 = 55;
const WHOLE_STIFFNESS: i64 = 100;
const SAMPLES: usize = 8;
const SAMPLE_WINDOW_MS: u64 = 90;
const REST_AFTER_MS: u64 = 45;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Phase {
    #[default]
    Rest,
    Held {
        pulled: i64,
    },
    Coast {
        speed: i64,
    },
    Spring {
        speed: i64,
    },
    Glide {
        goal: i64,
    },
}

#[derive(Clone, Copy, Debug, Default)]
struct Sample {
    at: u64,
    moved: i64,
}

#[derive(Clone, Debug, Default)]
pub struct Roller {
    place: i64,
    range: i64,
    view: i64,
    phase: Phase,
    is_stale: bool,
    now: u64,
    samples: [Sample; SAMPLES],
    next_sample: usize,
}

const fn whole(value: i64) -> i64 {
    (value + ONE / 2) >> 16
}

impl Roller {
    pub fn new(place: u32, range: u32, view: u32) -> Self {
        let mut roller = Self::default();
        roller.fit(range, view);
        roller.move_to(place);
        roller.is_stale = false;
        roller
    }

    pub fn fit(&mut self, range: u32, view: u32) {
        self.range = i64::from(range) * ONE;
        self.view = i64::from(view.max(1)) * ONE;
        if self.phase == Phase::Rest {
            self.place = self.place.clamp(0, self.range);
        }
    }

    pub fn move_to(&mut self, place: u32) {
        self.place = (i64::from(place) * ONE).min(self.range);
        self.phase = Phase::Rest;
        self.is_stale = true;
    }

    pub fn place(&self) -> u32 {
        whole(self.place.clamp(0, self.range)) as u32
    }

    pub fn stretch(&self) -> i32 {
        whole(self.place - self.place.clamp(0, self.range)) as i32
    }

    pub fn is_moving(&self) -> bool {
        self.is_stale || !matches!(self.phase, Phase::Rest | Phase::Held { .. })
    }

    pub fn is_held(&self) -> bool {
        matches!(self.phase, Phase::Held { .. })
    }

    fn resisted(&self, over: i64) -> i64 {
        let pull = over * STIFFNESS / WHOLE_STIFFNESS;
        ((i128::from(self.view) * i128::from(pull)) / i128::from(self.view + pull)) as i64
    }

    fn unresisted(&self, shown: i64) -> i64 {
        let shown = shown.min(self.view - ONE);
        let pull = (i128::from(self.view) * i128::from(shown)) / i128::from(self.view - shown).max(1);
        pull as i64 * WHOLE_STIFFNESS / STIFFNESS
    }

    fn shown(&self, pulled: i64) -> i64 {
        if pulled < 0 {
            -self.resisted(-pulled)
        } else if pulled > self.range {
            self.range + self.resisted(pulled - self.range)
        } else {
            pulled
        }
    }

    fn pulled(&self) -> i64 {
        if self.place < 0 {
            -self.unresisted(-self.place)
        } else if self.place > self.range {
            self.range + self.unresisted(self.place - self.range)
        } else {
            self.place
        }
    }

    pub fn touch(&mut self, now: u64) {
        self.now = now;
        self.samples = Default::default();
        self.phase = Phase::Held { pulled: self.pulled() };
    }

    pub fn drag(&mut self, moved: i32, now: u64) {
        if !self.is_held() {
            self.touch(now);
        }
        let Phase::Held { pulled } = &mut self.phase else {
            return;
        };
        let moved = i64::from(moved) * TOUCH_UNIT;
        *pulled += moved;
        let pulled = *pulled;
        self.place = self.shown(pulled);
        self.now = now;
        self.is_stale = true;
        self.samples[self.next_sample] = Sample { at: now, moved };
        self.next_sample = (self.next_sample + 1) % SAMPLES;
    }

    fn finger_speed(&self, now: u64) -> i64 {
        let recent = |s: &&Sample| s.at != 0 && now.saturating_sub(s.at) < SAMPLE_WINDOW_MS * NS_PER_MS;
        let samples = || self.samples.iter().filter(recent);
        let (Some(first), Some(last)) = (samples().map(|s| s.at).min(), samples().map(|s| s.at).max()) else {
            return 0;
        };
        let span = (last - first) / NS_PER_MS;
        if span == 0 || now.saturating_sub(last) > REST_AFTER_MS * NS_PER_MS {
            return 0;
        }
        let moved: i64 = samples().filter(|s| s.at != first).map(|s| s.moved).sum();
        (moved / span as i64).clamp(-FASTEST, FASTEST)
    }

    pub fn let_go(&mut self, coasts: bool, now: u64) {
        if !self.is_held() {
            return;
        }
        let speed = if coasts { self.finger_speed(now) } else { 0 };
        self.now = now;
        self.phase = if !(0..=self.range).contains(&self.place) {
            Phase::Spring { speed: 0 }
        } else if speed.abs() > SLOWEST {
            Phase::Coast { speed }
        } else {
            Phase::Rest
        };
    }

    pub fn glide(&mut self, pixels: i32, now: u64) {
        let from = match self.phase {
            Phase::Glide { goal } => goal,
            _ => self.place,
        };
        if !self.is_moving() {
            self.now = now;
        }
        let goal = (from + i64::from(pixels) * ONE).clamp(0, self.range);
        self.phase = Phase::Glide { goal };
    }

    pub fn jump(&mut self, pixels: i32) {
        let goal = (self.place + i64::from(pixels) * ONE).clamp(0, self.range);
        self.is_stale = goal != self.place;
        self.place = goal;
        self.phase = Phase::Rest;
    }

    pub fn settle(&mut self) {
        self.place = self.place.clamp(0, self.range);
        self.phase = Phase::Rest;
        self.is_stale = true;
    }

    fn step(&mut self) {
        match self.phase {
            Phase::Rest | Phase::Held { .. } => {}
            Phase::Coast { speed } => {
                self.place += speed;
                let slower = speed - speed / COAST_MS;
                self.phase = if !(0..=self.range).contains(&self.place) {
                    Phase::Spring { speed: slower }
                } else if slower.abs() < SLOWEST {
                    Phase::Rest
                } else {
                    Phase::Coast { speed: slower }
                };
            }
            Phase::Spring { speed } => {
                let edge = self.place.clamp(0, self.range);
                let edge = if self.place == edge && speed < 0 { 0 } else { edge };
                let over = self.place - edge;
                let speed = speed - over / (SPRING_MS * SPRING_MS) - 2 * speed / SPRING_MS;
                self.place += speed;
                let is_back = (over > 0 && self.place <= edge) || (over < 0 && self.place >= edge);
                self.phase = if is_back || (over.abs() < NEAR && speed.abs() < SLOWEST) {
                    self.place = edge;
                    Phase::Rest
                } else {
                    Phase::Spring { speed }
                };
            }
            Phase::Glide { goal } => {
                let goal = goal.min(self.range);
                let left = goal - self.place;
                self.place += left / GLIDE_MS;
                self.phase = if left.abs() < NEAR {
                    self.place = goal;
                    Phase::Rest
                } else {
                    Phase::Glide { goal }
                };
            }
        }
    }

    pub fn advance(&mut self, now: u64) {
        self.is_stale = false;
        let elapsed = now.saturating_sub(self.now) / NS_PER_MS;
        self.now += elapsed * NS_PER_MS;
        for _ in 0..elapsed.min(LONGEST_STEP_MS) {
            self.step();
        }
    }
}
