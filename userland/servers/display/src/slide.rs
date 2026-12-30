use alloc::vec::Vec;

use hxdraw::{Color, Image, ImageMut, Rect};

use crate::effects::eased;

const SLIDE_NS: u64 = 320_000_000;
const GAP: u32 = 32;
const GAP_COLOR: Color = Color::rgb(0x14, 0x14, 0x13);

struct View {
    desktop: u8,
    pixels: Vec<u32>,
}

pub struct Slide {
    pub area: Rect,
    pub kept: Vec<u32>,
    lane: Vec<View>,
    from: i32,
    target: i32,
    started: u64,
}

impl Slide {
    pub fn new(area: Rect, desktop: u8, pixels: Vec<u32>, now: u64) -> Self {
        Self {
            area,
            kept: Vec::new(),
            lane: Vec::from([View { desktop, pixels }]),
            from: 0,
            target: 0,
            started: now,
        }
    }

    const fn pitch(&self) -> i32 {
        (self.area.width + GAP) as i32
    }

    fn position(&self, now: u64) -> i32 {
        eased(self.from, self.target, self.started, SLIDE_NS, now)
    }

    pub fn has(&self, desktop: u8) -> bool {
        self.lane.iter().any(|view| view.desktop == desktop)
    }

    pub fn add(&mut self, desktop: u8, pixels: Vec<u32>) {
        let place = self.lane.partition_point(|view| view.desktop < desktop);
        let pitch = self.pitch();
        let is_before = |position: i32| place as i32 * pitch <= position;
        if is_before(self.from) {
            self.from += pitch;
        }
        if is_before(self.target) {
            self.target += pitch;
        }
        self.lane.insert(place, View { desktop, pixels });
    }

    pub fn aim(&mut self, desktop: u8, now: u64) {
        let place = self.lane.iter().position(|view| view.desktop == desktop);
        self.from = self.position(now);
        self.target = place.unwrap_or(0) as i32 * self.pitch();
        self.started = now;
    }

    pub fn is_over(&self, now: u64) -> bool {
        now.saturating_sub(self.started) >= SLIDE_NS
    }

    pub fn draw(&self, target: &mut ImageMut, clip: Rect, now: u64) {
        let clip = clip.intersect(&self.area);
        let (width, height) = (self.area.width, self.area.height);
        let position = self.position(now);
        for (view, start) in self.lane.iter().zip((0..).step_by(self.pitch() as usize)) {
            let left = start - position;
            let gap = Rect::new(left + width as i32, self.area.y, GAP, height).intersect(&clip);
            if !gap.is_empty() {
                target.fill(gap, GAP_COLOR);
            }
            let shown = Rect::new(left, self.area.y, width, height).intersect(&clip);
            if shown.is_empty() {
                continue;
            }
            let rows = view.pixels.len() as u32 / width.max(1);
            if let Ok(image) = Image::new(&view.pixels, width, rows, width as usize) {
                target.copy(&image, shown.offset(-left, 0), shown.x, shown.y);
            }
        }
    }
}
