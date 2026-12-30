use hxdraw::Rect;
use hxweb_wire::Command;
use nook_browser_core::Tab;

use crate::chrome::PLAIN_ZOOM;
use crate::engine::Engine;

const ZOOMS: [u32; 15] = [30, 50, 67, 80, 90, 100, 110, 120, 133, 150, 170, 200, 240, 300, 400];
const GLIDE: f32 = 0.045;
const FRICTION: f32 = 3.6;
const SLOWEST: f32 = 40.0;
const FASTEST: f32 = 9000.0;

pub struct Sheet {
    pub tab: Tab<Engine>,
    pub zoom: u32,
    pub size: (u32, u32),
    is_dark: bool,
    speed: f32,
    flight: f32,
    rest: f32,
}

impl Sheet {
    pub const fn new(tab: Tab<Engine>) -> Self {
        Self {
            tab,
            zoom: PLAIN_ZOOM,
            size: (0, 0),
            is_dark: false,
            speed: 0.0,
            flight: 0.0,
            rest: 0.0,
        }
    }

    pub fn factor(&self) -> f32 {
        self.zoom as f32 / PLAIN_ZOOM as f32
    }

    pub fn change_zoom(&mut self, is_larger: bool) {
        let next = match is_larger {
            true => ZOOMS.iter().find(|z| **z > self.zoom),
            false => ZOOMS.iter().rfind(|z| **z < self.zoom),
        };
        self.zoom = next.copied().unwrap_or(self.zoom);
    }

    pub fn resize_command(&self) -> Command {
        Command::Resize {
            width: self.size.0,
            height: self.size.1,
            dark: self.is_dark,
        }
    }

    pub fn prefer(&mut self, is_dark: bool) {
        if self.is_dark != is_dark {
            self.is_dark = is_dark;
            self.tab.send(self.resize_command());
        }
    }

    pub fn fit(&mut self, room: (u32, u32)) {
        let factor = self.factor();
        let size = (
            ((room.0 as f32 / factor) as u32).max(1),
            ((room.1 as f32 / factor) as u32).max(1),
        );
        if size != self.size {
            self.size = size;
            self.tab.send(self.resize_command());
        }
    }

    pub fn page_point(&self, (x, y): (i32, i32), top: i32) -> (i32, i32) {
        let factor = self.factor();
        ((x as f32 / factor) as i32, ((y - top) as f32 / factor).floor() as i32)
    }

    pub fn limit(&self) -> i32 {
        self.tab.limit(self.size.1).max(0)
    }

    pub fn scroll_by(&mut self, step: i32) {
        self.stop();
        self.tab.goal = self.tab.goal.saturating_add(step).clamp(0, self.limit());
    }

    pub const fn stop(&mut self) {
        (self.speed, self.flight, self.rest) = (0.0, 0.0, 0.0);
    }

    fn slide(&mut self, at: (i32, i32), amount: f32) {
        let wanted = amount + self.rest;
        let step = wanted.trunc();
        self.rest = wanted - step;
        if step != 0.0 {
            self.tab.wheel(at, step as i32, self.size.1);
            if self.tab.top != self.tab.goal {
                self.tab.top = self.tab.goal;
                self.tab.tell_scroll();
            }
        }
    }

    pub fn follow(&mut self, at: (i32, i32), amount: f32, seconds: f32) {
        self.flight = 0.0;
        let speed = amount / seconds.clamp(0.004, 0.1);
        self.speed = (self.speed * 0.6 + speed * 0.4).clamp(-FASTEST, FASTEST);
        self.slide(at, amount);
    }

    pub fn let_go(&mut self, seconds: f32) {
        const STILL: f32 = 0.08;
        self.flight = if seconds < STILL { self.speed } else { 0.0 };
        self.speed = 0.0;
    }

    pub fn advance(&mut self, at: (i32, i32), seconds: f32) -> bool {
        if self.flight.abs() > SLOWEST {
            let before = self.tab.top;
            self.slide(at, self.flight * seconds);
            self.flight *= (-FRICTION * seconds).exp();
            let is_stuck = self.tab.top == before && (self.tab.top == 0 || self.tab.top == self.limit());
            if is_stuck && self.limit() > 0 {
                self.stop();
            }
            return true;
        }
        self.flight = 0.0;
        let left = self.tab.goal - self.tab.top;
        if left == 0 {
            return false;
        }
        let part = (left as f32 * (1.0 - (-seconds / GLIDE).exp())) as i32;
        self.tab.top += if left.abs() < 3 { left } else { part + left.signum() };
        self.tab.tell_scroll();
        true
    }

    pub fn thumb(&self, track: Rect, least: u32) -> Option<Rect> {
        let limit = u64::from(self.limit().unsigned_abs());
        if limit == 0 {
            return None;
        }
        let whole = u64::from(self.tab.scene.height).max(1);
        let length = (u64::from(track.height) * u64::from(self.size.1) / whole) as u32;
        let length = length.max(least).min(track.height);
        let travel = u64::from(track.height - length) * self.tab.top.max(0) as u64 / limit;
        Some(Rect::new(track.x, track.y + travel as i32, track.width, length))
    }

    pub fn drag_to(&mut self, track: Rect, thumb: Rect, y: i32) {
        self.stop();
        let travel = i64::from(track.height - thumb.height).max(1);
        let limit = i64::from(self.limit());
        self.tab.goal = (i64::from(y - track.y) * limit / travel).clamp(0, limit) as i32;
        self.tab.top = self.tab.goal;
        self.tab.tell_scroll();
    }
}
