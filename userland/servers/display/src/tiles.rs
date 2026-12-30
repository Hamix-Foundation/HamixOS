use alloc::collections::BTreeMap;
use alloc::vec::Vec;

use hxdraw::{Image, ImageMut, Rect};

use crate::compositor::Surface;
use crate::effects::{WHOLE, between, blend_rects, progress};

pub type Surfaces = BTreeMap<u32, Surface>;

const LIFT_SHARE: i32 = 16;
const LIFT_NS: u64 = 120_000_000;
const SETTLE_NS: u64 = 220_000_000;
const HIDDEN_SCALE: i32 = 700;
const OPAQUE: i32 = 255;
const SOLID_ALPHA: u32 = 200;

struct Sprite {
    surface: u32,
    area: Rect,
    pixels: Vec<u32>,
    size: (u32, u32),
}

impl Sprite {
    const fn new(surface: u32, area: Rect) -> Self {
        Self {
            surface,
            area,
            pixels: Vec::new(),
            size: (0, 0),
        }
    }

    fn render(&mut self, surfaces: &Surfaces, width: u32, height: u32) {
        if self.size == (width, height) {
            return;
        }
        let Some(image) = surfaces.get(&self.surface).and_then(Surface::image) else {
            return;
        };
        self.pixels.clear();
        self.size = (0, 0);
        if self.pixels.try_reserve(width as usize * height as usize).is_ok() {
            hxdraw::shrink(&image, width, height, &mut self.pixels);
            self.size = (width, height);
        }
    }

    fn draw(&self, target: &mut ImageMut, surfaces: &Surfaces, place: Rect, cover: u32, is_sharp: bool) {
        let whole = surfaces
            .get(&self.surface)
            .filter(|_| is_sharp)
            .and_then(Surface::image);
        let small = || Image::new(&self.pixels, self.size.0, self.size.1, self.size.0 as usize).ok();
        if let Some(image) = whole.or_else(small) {
            target.stretch(&image, place, cover);
        }
    }
}

pub fn mapped(area: Rect, from: Rect, to: Rect) -> Rect {
    let along = |value: i32, from: u32, to: u32| (i64::from(value) * i64::from(to) / i64::from(from.max(1))) as i32;
    let left = along(area.x - from.x, from.width, to.width);
    let top = along(area.y - from.y, from.height, to.height);
    let width = along(area.width as i32, from.width, to.width).max(1) as u32;
    let height = along(area.height as i32, from.height, to.height).max(1) as u32;
    Rect::new(to.x + left, to.y + top, width, height)
}

pub fn solid_bounds(image: &Image) -> Rect {
    let (width, height) = image.size();
    let is_solid = |x: u32, y: u32| image.at(x, y).is_some_and(|c| c.0 >> 24 >= SOLID_ALPHA);
    let (middle_x, middle_y) = (width / 2, height / 2);
    let left = (0..middle_x).find(|&x| is_solid(x, middle_y)).unwrap_or(0);
    let right = (middle_x..width)
        .rfind(|&x| is_solid(x, middle_y))
        .unwrap_or(width.saturating_sub(1));
    let top = (0..middle_y).find(|&y| is_solid(middle_x, y)).unwrap_or(0);
    let bottom = (middle_y..height)
        .rfind(|&y| is_solid(middle_x, y))
        .unwrap_or(height.saturating_sub(1));
    Rect::new(left as i32, top as i32, right + 1 - left, bottom + 1 - top)
}

fn grown(area: Rect, scale: i32) -> Rect {
    let (width, height) = (area.width as i32, area.height as i32);
    let (wide, tall) = (between(0, width, scale).max(1), between(0, height, scale).max(1));
    Rect::new(
        area.x + (width - wide) / 2,
        area.y + (height - tall) / 2,
        wide as u32,
        tall as u32,
    )
}

fn lifted(area: Rect) -> Rect {
    grown(area, WHOLE + WHOLE / LIFT_SHARE)
}

pub struct Tile {
    pub window: u32,
    pub area: Rect,
    body: Rect,
    pub is_minimized: bool,
    sprites: Vec<Sprite>,
    from: Rect,
    slot: Rect,
    settling: u64,
    is_lifted: bool,
    turned: u64,
}

impl Tile {
    pub fn new(window: u32, area: Rect, body: Rect, is_minimized: bool) -> Self {
        Self {
            window,
            area,
            body,
            is_minimized,
            sprites: Vec::from([Sprite::new(window, area)]),
            from: area,
            slot: area,
            settling: 0,
            is_lifted: false,
            turned: 0,
        }
    }

    pub fn attach(&mut self, surface: u32, area: Rect) {
        self.sprites.push(Sprite::new(surface, area));
    }

    fn render(&mut self, surfaces: &Surfaces) {
        let whole = if self.is_lifted { lifted(self.slot) } else { self.slot };
        for sprite in &mut self.sprites {
            let place = mapped(sprite.area, self.area, whole);
            sprite.render(surfaces, place.width, place.height);
        }
    }

    fn resting(&self, now: u64) -> Rect {
        blend_rects(self.from, self.slot, progress(self.settling, SETTLE_NS, now))
    }

    fn height_of_lift(&self, now: u64) -> i32 {
        let passed = progress(self.turned, LIFT_NS, now);
        if self.is_lifted { passed } else { WHOLE - passed }
    }

    pub fn place(&self, now: u64) -> Rect {
        let rest = self.resting(now);
        blend_rects(rest, lifted(rest), self.height_of_lift(now))
    }

    pub fn final_place(&self) -> Rect {
        lifted(self.slot)
    }

    pub fn final_body(&self) -> Rect {
        mapped(self.body, self.area, self.final_place())
    }

    pub fn start_at(&mut self, from: Rect) {
        self.from = from;
        self.slot = from;
        self.settling = 0;
    }

    pub fn settle(&mut self, slot: Rect, surfaces: &Surfaces, now: u64, is_animated: bool) {
        self.from = if is_animated { self.resting(now) } else { slot };
        self.slot = slot;
        self.settling = now;
        self.render(surfaces);
    }

    pub fn lift(&mut self, is_lifted: bool, surfaces: &Surfaces, now: u64, is_animated: bool) {
        if self.is_lifted != is_lifted {
            self.is_lifted = is_lifted;
            self.turned = if is_animated { now } else { 0 };
            self.render(surfaces);
        }
    }

    pub const fn is_lifted(&self) -> bool {
        self.is_lifted
    }

    pub const fn is_settling(&self, now: u64) -> bool {
        now.saturating_sub(self.settling) < SETTLE_NS
    }

    pub const fn is_turning(&self, now: u64) -> bool {
        now.saturating_sub(self.turned) < LIFT_NS
    }

    pub fn placed(&self, card: Rect, frame: Rect, screen: Rect, open: i32, now: u64) -> (Rect, u32) {
        let arranged = mapped(self.place(now), Rect::sized(card.width, card.height), frame);
        if open == WHOLE {
            return (arranged, OPAQUE as u32);
        }
        let (start, cover) = match self.is_minimized {
            true => (grown(arranged, HIDDEN_SCALE), between(0, OPAQUE, open)),
            false => (mapped(self.area, screen, frame), OPAQUE),
        };
        (blend_rects(start, arranged, open), cover as u32)
    }

    pub fn draw(&self, target: &mut ImageMut, surfaces: &Surfaces, place: Rect, cover: u32, is_sharp: bool) {
        for sprite in &self.sprites {
            let part = mapped(sprite.area, self.area, place);
            sprite.draw(target, surfaces, part, cover, is_sharp);
        }
    }
}
