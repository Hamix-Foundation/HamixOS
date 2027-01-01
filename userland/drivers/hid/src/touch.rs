use alloc::vec::Vec;

use hxproto::input::{PointerEvent, SCROLL_UNIT, TOUCH_BEGAN, TOUCH_ENDED, TOUCH_SWIPE, TOUCH_TAP, TOUCHPAD};

pub const MAX_CONTACTS: usize = 5;

const PAD_PIXELS: i64 = 1300;
const FINE: i64 = 256;
const TAP_MS: u64 = 180;
const TAP_TRAVEL: i64 = 14 * FINE;
const SWIPE_FINGERS: usize = 3;
const SWIPE_START: i64 = 14 * FINE;
const SETTLE_MS: u64 = 70;
const SLOWEST_PERCENT: i64 = 55;
const FASTEST_PERCENT: i64 = 260;
const PERCENT_PER_SPEED: i64 = 95;
const SCROLL_PERCENT: i64 = 85;
const LONGEST_STEP_MS: u64 = 50;
const PLAIN_STEP_MS: u64 = 8;
const LEFT: u8 = 1;
const RIGHT: u8 = 2;
const MIDDLE: u8 = 4;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Contact {
    pub id: u8,
    pub x: i32,
    pub y: i32,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Contacts {
    pub fingers: Vec<Contact>,
    pub buttons: u8,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Gesture {
    pub x: i32,
    pub y: i32,
    pub scroll_x: i32,
    pub scroll_y: i32,
    pub buttons: u8,
    pub has_begun: bool,
    pub has_ended: bool,
    pub is_tap: bool,
    pub is_swipe: bool,
}

impl From<&Gesture> for PointerEvent {
    fn from(gesture: &Gesture) -> Self {
        let flags = [
            (gesture.is_tap, TOUCH_TAP),
            (gesture.is_swipe, TOUCH_SWIPE),
            (gesture.has_begun, TOUCH_BEGAN),
            (gesture.has_ended, TOUCH_ENDED),
        ];
        Self {
            x: gesture.x,
            y: gesture.y,
            buttons: gesture.buttons,
            scroll_x: gesture.scroll_x,
            scroll_y: gesture.scroll_y,
            touch: flags
                .iter()
                .filter(|(is_on, _)| *is_on)
                .fold(TOUCHPAD, |all, (_, flag)| all | flag),
            ..Self::default()
        }
    }
}

#[derive(Default)]
struct Rest {
    x: i64,
    y: i64,
}

impl Rest {
    fn take(&mut self, (x, y): (i64, i64), unit: i64) -> (i32, i32) {
        let part = |rest: &mut i64, more: i64| {
            let whole = *rest + more;
            *rest = whole % unit;
            (whole / unit) as i32
        };
        (part(&mut self.x, x), part(&mut self.y, y))
    }
}

struct Touch {
    began: u64,
    travel: i64,
    most: usize,
    swiped: (i64, i64),
    was_pressed: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Glide {
    Scroll,
    Swipe,
}

pub struct Touchpad {
    span: i64,
    before: Vec<Contact>,
    touch: Option<Touch>,
    seen: u64,
    changed: u64,
    glide: Option<Glide>,
    held: u8,
    motion: Rest,
    scroll: Rest,
}

const fn button_for(fingers: usize) -> u8 {
    match fingers {
        0 | 1 => LEFT,
        2 => RIGHT,
        _ => MIDDLE,
    }
}

impl Touchpad {
    pub fn new((least, most): (i32, i32)) -> Self {
        Self {
            span: (i64::from(most) - i64::from(least)).max(1),
            before: Vec::new(),
            touch: None,
            seen: 0,
            changed: 0,
            glide: None,
            held: 0,
            motion: Rest::default(),
            scroll: Rest::default(),
        }
    }

    fn moved(&self, fingers: &[Contact]) -> (i64, i64) {
        let pairs = fingers
            .iter()
            .filter_map(|now| Some((now, self.before.iter().find(|was| was.id == now.id)?)));
        let (mut x, mut y, mut count) = (0, 0, 0);
        for (now, was) in pairs {
            x += i64::from(now.x) - i64::from(was.x);
            y += i64::from(now.y) - i64::from(was.y);
            count += 1;
        }
        let pixels = |distance: i64| distance * PAD_PIXELS * FINE / (self.span * i64::from(count.max(1)));
        (pixels(x), pixels(y))
    }

    fn buttons(&mut self, pressed: u8, fingers: usize) -> u8 {
        if pressed == 0 {
            self.held = 0;
        } else if self.held == 0 {
            self.held = if pressed == LEFT { button_for(fingers) } else { pressed };
        }
        self.held
    }

    fn lift(&mut self, now: u64) -> Option<u8> {
        let touch = self.touch.take()?;
        let is_tap = !touch.was_pressed && touch.travel < TAP_TRAVEL && now.saturating_sub(touch.began) < TAP_MS;
        is_tap.then(|| button_for(touch.most))
    }

    fn point(&mut self, (x, y): (i64, i64), step: u64) -> (i32, i32) {
        let distance = x.abs().max(y.abs()) + x.abs().min(y.abs()) / 2;
        let speed = distance * PERCENT_PER_SPEED / (FINE * step as i64);
        let percent = (SLOWEST_PERCENT + speed).min(FASTEST_PERCENT);
        self.motion.take((x * percent, y * percent), 100 * FINE)
    }

    fn slide(&mut self, (x, y): (i64, i64)) -> (i32, i32) {
        let (x, y) = match x.abs() > 2 * y.abs() {
            true => (x, 0),
            false if y.abs() > 2 * x.abs() => (0, y),
            false => (x, y),
        };
        let fine = SCROLL_PERCENT * i64::from(SCROLL_UNIT);
        self.scroll.take((x * fine, y * fine), 100 * FINE)
    }

    fn wanted(&self, count: usize, buttons: u8) -> Option<Glide> {
        let touch = self.touch.as_ref().filter(|_| buttons == 0 && count >= 2)?;
        let (across, along) = (touch.swiped.0.abs(), touch.swiped.1.abs());
        if self.glide == Some(Glide::Swipe) {
            return self.glide;
        }
        if touch.most < SWIPE_FINGERS {
            return Some(Glide::Scroll);
        }
        (count >= SWIPE_FINGERS && along >= SWIPE_START && along > across).then_some(Glide::Swipe)
    }

    fn glide(&mut self, wanted: Option<Glide>, moved: (i64, i64), is_steady: bool, gesture: &mut Gesture) {
        gesture.is_swipe = wanted.or(self.glide) == Some(Glide::Swipe);
        if wanted != self.glide {
            (gesture.has_begun, gesture.has_ended) = (wanted.is_some(), wanted.is_none());
            self.glide = wanted;
            self.scroll = Rest::default();
        } else if wanted.is_some() && is_steady {
            let moved = if gesture.is_swipe { (0, moved.1) } else { moved };
            (gesture.scroll_x, gesture.scroll_y) = self.slide(moved);
        }
    }

    pub fn update(&mut self, contacts: &Contacts, now: u64) -> Vec<Gesture> {
        let fingers = &contacts.fingers;
        let count = fingers.len();
        let step = match now.saturating_sub(self.seen) {
            0 => 1,
            gap if gap > LONGEST_STEP_MS => PLAIN_STEP_MS,
            gap => gap,
        };
        self.seen = now;
        let held_before = self.held;
        let buttons = self.buttons(contacts.buttons, count);
        let moved = self.moved(fingers);
        let is_steady = count == self.before.len();
        if !is_steady {
            self.changed = now;
        }
        let is_settled = now.saturating_sub(self.changed) >= SETTLE_MS;
        let mut gesture = Gesture {
            buttons,
            ..Gesture::default()
        };
        let touch = (count > 0).then(|| {
            self.touch.get_or_insert(Touch {
                began: now,
                travel: 0,
                most: 0,
                swiped: (0, 0),
                was_pressed: false,
            })
        });
        let was_single = touch.is_none_or(|touch| {
            touch.travel += moved.0.abs() + moved.1.abs();
            touch.most = touch.most.max(count);
            touch.was_pressed |= buttons != 0;
            if count >= SWIPE_FINGERS && is_steady {
                touch.swiped = (touch.swiped.0 + moved.0, touch.swiped.1 + moved.1);
            }
            touch.most == 1
        });
        let wanted = self.wanted(count, buttons);
        self.glide(wanted, moved, is_steady, &mut gesture);
        let points = (count == 1 && (was_single || is_settled)) || (count > 0 && buttons != 0);
        if points && is_steady {
            (gesture.x, gesture.y) = self.point(moved, step);
        }
        self.before.clone_from(fingers);
        let mut gestures = Vec::new();
        let still = Gesture {
            buttons,
            is_swipe: gesture.is_swipe,
            ..Gesture::default()
        };
        let has_news = gesture != still;
        if has_news || buttons != held_before {
            gestures.push(gesture);
        }
        if count == 0
            && let Some(button) = self.lift(now)
        {
            let tap = Gesture {
                is_tap: true,
                ..Gesture::default()
            };
            gestures.extend([Gesture { buttons: button, ..tap }, tap]);
        }
        gestures
    }
}
