use hxproto::input::{BUTTON_LEFT, BUTTON_RIGHT, PointerEvent, TOUCH_SWIPE, TOUCH_TAP, TOUCHPAD};
use hxproto::window::{Error, Pointing, SCROLL_COASTS, WHEEL_GLIDES};

const LEAST_PERCENT: u16 = 10;
const MOST_PERCENT: u16 = 1000;
const WHOLE: i32 = 100;

#[derive(Default)]
struct Rest(i32);

impl Rest {
    fn scale(&mut self, value: i32, percent: u16) -> i32 {
        let whole = value.saturating_mul(percent.into()).saturating_add(self.0);
        self.0 = whole % WHOLE;
        whole / WHOLE
    }
}

#[derive(Default)]
pub struct Pointers {
    settings: Pointing,
    rests: [Rest; 4],
}

const fn swapped(buttons: u8) -> u8 {
    let kept = buttons & !(BUTTON_LEFT | BUTTON_RIGHT);
    let left = if buttons & BUTTON_RIGHT != 0 { BUTTON_LEFT } else { 0 };
    let right = if buttons & BUTTON_LEFT != 0 { BUTTON_RIGHT } else { 0 };
    kept | left | right
}

impl Pointers {
    pub fn set(&mut self, settings: Pointing) -> Result<(), Error> {
        let speeds = [
            settings.pointer_speed,
            settings.wheel_speed,
            settings.touchpad_speed,
            settings.scroll_speed,
        ];
        if speeds.iter().any(|s| !(LEAST_PERCENT..=MOST_PERCENT).contains(s)) {
            return Err(Error::BadPointing);
        }
        self.settings = settings;
        Ok(())
    }

    pub fn adjust(&mut self, event: PointerEvent) -> Option<PointerEvent> {
        let settings = &self.settings;
        let [x, y, scroll_x, scroll_y] = &mut self.rests;
        if event.touch & TOUCHPAD == 0 {
            let speed = settings.pointer_speed;
            let is_scaled = !event.absolute;
            return Some(PointerEvent {
                x: if is_scaled { x.scale(event.x, speed) } else { event.x },
                y: if is_scaled { y.scale(event.y, speed) } else { event.y },
                wheel: if settings.is_wheel_reversed {
                    -event.wheel
                } else {
                    event.wheel
                },
                buttons: match settings.is_left_handed {
                    true => swapped(event.buttons),
                    false => event.buttons,
                },
                ..event
            });
        }
        if event.touch & TOUCH_SWIPE != 0 {
            return Some(event);
        }
        if event.touch & TOUCH_TAP != 0 && !settings.taps_click {
            return None;
        }
        let sign = if settings.is_scroll_natural { -1 } else { 1 };
        Some(PointerEvent {
            x: x.scale(event.x, settings.touchpad_speed),
            y: y.scale(event.y, settings.touchpad_speed),
            scroll_x: scroll_x.scale(event.scroll_x * sign, settings.scroll_speed),
            scroll_y: scroll_y.scale(event.scroll_y * sign, settings.scroll_speed),
            ..event
        })
    }

    pub const fn wheel_code(&self) -> u16 {
        let glides = if self.settings.wheel_glides { WHEEL_GLIDES } else { 0 };
        self.settings.wheel_speed | glides
    }

    pub const fn scroll_code(&self, phase: u16) -> u16 {
        phase | if self.settings.scroll_coasts { SCROLL_COASTS } else { 0 }
    }
}
