use hxproto::input::{
    ABSOLUTE_MAX, BUTTON_EXTRA, BUTTON_LEFT, BUTTON_MIDDLE, BUTTON_RIGHT, BUTTON_SIDE, PointerEvent, TOUCH_SWIPE,
    TOUCHPAD,
};

use crate::virtio::{Axis, Event, Kind};

const EV_SYN: u16 = 0;
const EV_KEY: u16 = 1;
const EV_REL: u16 = 2;
const EV_ABS: u16 = 3;
const SYN_REPORT: u16 = 0;
const REL_X: u16 = 0;
const REL_Y: u16 = 1;
const REL_WHEEL: u16 = 8;
const ABS_X: u16 = 0;
const ABS_Y: u16 = 1;
const BTN_LEFT: u16 = 0x110;
const BTN_RIGHT: u16 = 0x111;
const BTN_MIDDLE: u16 = 0x112;
const BTN_SIDE: u16 = 0x113;
const BTN_EXTRA: u16 = 0x114;
const BTN_TOUCH: u16 = 0x14a;

enum Motion {
    Relative,
    Absolute { x: Axis, y: Axis },
}

pub struct Report {
    motion: Motion,
    pending: PointerEvent,
    sent: PointerEvent,
}

fn button(code: u16) -> Option<u8> {
    match code {
        BTN_LEFT | BTN_TOUCH => Some(BUTTON_LEFT),
        BTN_RIGHT => Some(BUTTON_RIGHT),
        BTN_MIDDLE => Some(BUTTON_MIDDLE),
        BTN_SIDE => Some(BUTTON_SIDE),
        BTN_EXTRA => Some(BUTTON_EXTRA),
        _ => None,
    }
}

fn scale(value: i32, axis: Axis) -> i32 {
    let offset = i64::from(value.clamp(axis.min, axis.max)) - i64::from(axis.min);
    let span = i64::from(axis.max) - i64::from(axis.min);
    (offset * i64::from(ABSOLUTE_MAX) / span) as i32
}

impl Report {
    pub fn for_kind(kind: Kind) -> Option<Self> {
        let (motion, absolute) = match kind {
            Kind::Keyboard => return None,
            Kind::Mouse => (Motion::Relative, false),
            Kind::Tablet { x, y } => (Motion::Absolute { x, y }, true),
        };
        let blank = PointerEvent {
            absolute,
            ..PointerEvent::default()
        };
        Some(Self {
            motion,
            pending: blank,
            sent: blank,
        })
    }

    pub fn take(&mut self, event: Event) -> Option<PointerEvent> {
        let value = event.value as i32;
        match (event.kind, &self.motion) {
            (EV_SYN, _) if event.code == SYN_REPORT => return self.finish(),
            (EV_KEY, _) => {
                if let Some(bit) = button(event.code) {
                    match value {
                        0 => self.pending.buttons &= !bit,
                        _ => self.pending.buttons |= bit,
                    }
                }
            }
            (EV_REL, _) if event.code == REL_WHEEL => self.pending.wheel = self.pending.wheel.saturating_add(value),
            (EV_REL, Motion::Relative) if event.code == REL_X => self.pending.x = self.pending.x.saturating_add(value),
            (EV_REL, Motion::Relative) if event.code == REL_Y => self.pending.y = self.pending.y.saturating_add(value),
            (EV_ABS, Motion::Absolute { x, .. }) if event.code == ABS_X => self.pending.x = scale(value, *x),
            (EV_ABS, Motion::Absolute { y, .. }) if event.code == ABS_Y => self.pending.y = scale(value, *y),
            _ => {}
        }
        None
    }

    fn finish(&mut self) -> Option<PointerEvent> {
        let event = self.pending;
        let moved = match self.motion {
            Motion::Relative => event.x != 0 || event.y != 0,
            Motion::Absolute { .. } => (event.x, event.y) != (self.sent.x, self.sent.y),
        };
        let changed = moved || event.wheel != 0 || event.buttons != self.sent.buttons;
        self.sent = event;
        self.pending.wheel = 0;
        if let Motion::Relative = self.motion {
            self.pending.x = 0;
            self.pending.y = 0;
        }
        changed.then_some(event)
    }
}

pub fn merge(last: &mut PointerEvent, next: &PointerEvent) -> bool {
    let is_plain = |event: &PointerEvent| event.wheel == 0 && event.touch & !(TOUCHPAD | TOUCH_SWIPE) == 0;
    let movement_only = (last.absolute, last.buttons, last.touch) == (next.absolute, next.buttons, next.touch)
        && is_plain(last)
        && is_plain(next);
    if !movement_only {
        return false;
    }
    match next.absolute {
        true => (last.x, last.y) = (next.x, next.y),
        false => {
            last.x = last.x.saturating_add(next.x);
            last.y = last.y.saturating_add(next.y);
            last.scroll_x = last.scroll_x.saturating_add(next.scroll_x);
            last.scroll_y = last.scroll_y.saturating_add(next.scroll_y);
        }
    }
    true
}
