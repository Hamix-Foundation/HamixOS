use alloc::vec::Vec;

use hxdraw::{Image, ImageMut, Rect};
use nook_scene::{Painter, Typefaces, View};

use crate::tab::{Link, Tab};

#[derive(Default)]
pub struct Canvas {
    pixels: Vec<u32>,
    size: (u32, u32),
    top: i32,
    valid: bool,
}

impl Canvas {
    pub fn invalidate(&mut self) {
        self.valid = false;
    }

    pub fn update<L: Link>(&mut self, tab: &mut Tab<L>, faces: &Typefaces, size: (u32, u32)) {
        let (width, height) = size;
        if self.size != size {
            self.pixels.clear();
            self.pixels.resize(width as usize * height as usize, 0);
            (self.size, self.valid) = (size, false);
        }
        let marks = tab.take_marks();
        self.valid &= marks.is_some();
        let delta = tab.top - self.top;
        let slides = delta.unsigned_abs() < height && tab.moves_with_view() && tab.offsets.is_empty();
        self.valid &= delta == 0 || slides;
        self.top = tab.top;
        if !core::mem::replace(&mut self.valid, true) {
            return self.repaint(tab, faces, Rect::sized(width, height));
        }
        if delta != 0 {
            let strip = self.slide(delta);
            self.repaint(tab, faces, strip);
        }
        for mark in marks.unwrap_or_default() {
            self.repaint(tab, faces, mark.offset(0, -tab.top));
        }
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
        painter.paint(&mut image, &tab.scene, view);
    }

    pub fn update_places<L: Link>(&mut self, tab: &Tab<L>, faces: &Typefaces, places: &[Rect]) {
        if self.valid && tab.top == self.top {
            places.iter().for_each(|p| self.repaint(tab, faces, *p));
        }
    }

    pub fn show(&self, target: &mut ImageMut, at: Rect) {
        let (width, height) = self.size;
        if let Ok(image) = Image::new(&self.pixels, width, height, width as usize) {
            target.copy(&image, image.bounds(), at.x, at.y);
        }
    }
}
