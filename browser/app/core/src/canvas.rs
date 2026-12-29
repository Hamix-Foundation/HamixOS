use alloc::vec::Vec;

use hxdraw::{Damage, Image, ImageMut, Rect};
use hxweb_scene::{Layers, Offsets, Painter, Typefaces, View, still_places};

use crate::tab::{Link, Tab};

const MAX_LATE: usize = 64;

#[derive(Default)]
pub struct Canvas {
    pixels: Vec<u32>,
    size: (u32, u32),
    top: i32,
    valid: bool,
    touched: Damage,
    still: Damage,
    late: Vec<Rect>,
    layers: Layers,
    offsets: Offsets,
    pictured: u64,
}

impl Canvas {
    pub fn invalidate(&mut self) {
        self.valid = false;
        self.layers.clear();
    }

    pub fn update<L: Link>(&mut self, tab: &mut Tab<L>, faces: &Typefaces, size: (u32, u32)) -> Damage {
        let mut damage = core::mem::take(&mut self.touched);
        let (width, height) = size;
        if self.size != size {
            self.pixels.clear();
            self.pixels.resize(width as usize * height as usize, 0);
            (self.size, self.valid) = (size, false);
        }
        self.forget_old_pictures(tab.pictured);
        let marks = tab.take_marks();
        self.valid &= marks.is_some();
        let delta = tab.top - self.top;
        if self.offsets != tab.offsets {
            self.offsets.clone_from(&tab.offsets);
            self.invalidate();
        }
        let slides = delta.unsigned_abs() < height;
        self.valid &= delta == 0 || slides;
        self.top = tab.top;
        let whole = Rect::sized(width, height);
        let view = View {
            area: whole,
            scroll: tab.top,
        };
        let late = core::mem::take(&mut self.late);
        let still = core::mem::replace(&mut self.still, still_places(&tab.scene, view, &tab.offsets));
        if !core::mem::replace(&mut self.valid, true) {
            self.repaint(tab, faces, whole);
            damage.add(whole);
            return damage;
        }
        let mut stale = Damage::new();
        if delta != 0 {
            stale.add(self.slide(delta));
            for rect in still.rects() {
                stale.add(rect.offset(0, -delta).intersect(&whole));
            }
            for rect in self.still.rects() {
                stale.add(*rect);
            }
        }
        for mark in marks.unwrap_or_default().into_iter().chain(late) {
            stale.add(mark.offset(0, -tab.top).intersect(&whole));
        }
        for rect in stale.rects() {
            self.repaint(tab, faces, *rect);
            damage.add(*rect);
        }
        if delta != 0 {
            damage.add(whole);
        }
        damage
    }

    fn slide(&mut self, delta: i32) -> Rect {
        let (width, height) = self.size;
        let moved = delta.unsigned_abs() as usize * width as usize;
        let kept = self.pixels.len() - moved;
        if delta > 0 {
            self.pixels.copy_within(moved.., 0);
            Rect::new(0, height as i32 - delta, width, delta as u32)
        } else {
            self.pixels.copy_within(..kept, moved);
            Rect::new(0, 0, width, delta.unsigned_abs())
        }
    }

    fn repaint<L: Link>(&mut self, tab: &Tab<L>, faces: &Typefaces, place: Rect) {
        let (width, height) = self.size;
        let whole = Rect::sized(width, height);
        let place = place.intersect(&whole);
        if place.is_empty() {
            return;
        }
        let Ok(mut image) = ImageMut::new(&mut self.pixels, width, height, width as usize) else {
            return;
        };
        image.set_clip(place);
        let painter = Painter {
            faces,
            pictures: &tab.pictures,
            offsets: &tab.offsets,
            sketches: &tab.sketches,
        };
        let view = View {
            area: whole,
            scroll: tab.top,
        };
        painter.paint_keeping(&mut image, &tab.scene, view, &mut self.layers);
    }

    fn forget_old_pictures(&mut self, pictured: u64) {
        if core::mem::replace(&mut self.pictured, pictured) != pictured {
            self.layers.forget_pictures();
        }
    }

    pub fn update_places<L: Link>(&mut self, tab: &Tab<L>, faces: &Typefaces, places: &[Rect]) {
        self.forget_old_pictures(tab.pictured);
        if self.valid && tab.top == self.top {
            let whole = Rect::sized(self.size.0, self.size.1);
            for place in places {
                self.repaint(tab, faces, *place);
                self.touched.add(place.intersect(&whole));
            }
        } else {
            self.late.extend(places.iter().map(|p| p.offset(0, tab.top)));
            if self.late.len() > MAX_LATE {
                self.late.clear();
                self.valid = false;
            }
        }
    }

    pub fn show(&self, target: &mut ImageMut, at: Rect) {
        self.show_part(target, at, Rect::sized(self.size.0, self.size.1));
    }

    pub fn show_part(&self, target: &mut ImageMut, at: Rect, part: Rect) {
        let (width, height) = self.size;
        let part = part.intersect(&Rect::sized(width, height));
        if let Ok(image) = Image::new(&self.pixels, width, height, width as usize) {
            target.copy(&image, part, at.x + part.x, at.y + part.y);
        }
    }
}
