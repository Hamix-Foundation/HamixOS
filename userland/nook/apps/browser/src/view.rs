use alloc::vec::Vec;

use hxdraw::{Color, Image, ImageMut, Rect};
use nook_scene::{Painter, Typefaces, View};
use nook_ui::Style;
use nook_ui::fonts::Text;

use crate::tab::Tab;

pub const BAR_WIDTH: u32 = 12;
const THUMB_INSET: u32 = 3;
pub const THUMB_LEAST: u32 = 28;
const HINT_PADDING: u32 = 6;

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

    pub fn update(&mut self, tab: &Tab, faces: &Typefaces, size: (u32, u32)) {
        let (width, height) = size;
        if self.size != size {
            self.pixels.clear();
            self.pixels.resize(width as usize * height as usize, 0);
            (self.size, self.valid) = (size, false);
        }
        let delta = tab.top - self.top;
        if self.valid && delta == 0 {
            return;
        }
        let whole = Rect::sized(width, height);
        let slides = self.valid && delta.unsigned_abs() < height && tab.moves_with_view() && tab.offsets.is_empty();
        let strip = match slides {
            true => {
                let moved = delta.unsigned_abs() as usize * width as usize;
                let kept = self.pixels.len() - moved;
                match delta > 0 {
                    true => {
                        self.pixels.copy_within(moved.., 0);
                        Rect::new(0, height as i32 - delta, width, delta as u32)
                    }
                    false => {
                        self.pixels.copy_within(..kept, moved);
                        Rect::new(0, 0, width, delta.unsigned_abs())
                    }
                }
            }
            false => whole,
        };
        let Ok(mut image) = ImageMut::new(&mut self.pixels, width, height, width as usize) else {
            return;
        };
        image.set_clip(strip);
        let painter = Painter {
            faces,
            pictures: &tab.pictures,
            offsets: &tab.offsets,
        };
        let view = View {
            area: whole,
            scroll: tab.top,
        };
        painter.paint(&mut image, &tab.scene, view);
        self.top = tab.top;
        self.valid = true;
    }

    pub fn show(&self, target: &mut ImageMut, at: Rect) {
        let (width, height) = self.size;
        if let Ok(image) = Image::new(&self.pixels, width, height, width as usize) {
            target.copy(&image, image.bounds(), at.x, at.y);
        }
    }
}

pub fn draw_scrollbar(target: &mut ImageMut, tab: &Tab, view: Rect, style: &Style, active: bool) {
    let track = Rect::new(view.right() as i32 - BAR_WIDTH as i32, view.y, BAR_WIDTH, view.height);
    let Some(thumb) = tab.thumb(view, BAR_WIDTH, THUMB_LEAST) else {
        return;
    };
    target.fill(track, style.color.fade(20));
    let inner = Rect::new(
        thumb.x + THUMB_INSET as i32,
        thumb.y + THUMB_INSET as i32,
        thumb.width - 2 * THUMB_INSET,
        thumb.height.saturating_sub(2 * THUMB_INSET),
    );
    target.fill(inner, style.color.fade(if active { 170 } else { 100 }));
}

pub fn draw_hint(target: &mut ImageMut, text: &Text, view: Rect, background: Color, color: Color) {
    let line = text.fitted(view.width * 2 / 3);
    let height = text.line_height() + HINT_PADDING;
    let width = text.width_of(&line) + 2 * HINT_PADDING;
    let area = Rect::new(view.x, view.bottom() as i32 - height as i32, width, height);
    target.fill(area, background);
    target.outline(area, 1, color.fade(80));
    text.draw(
        target,
        area.x + HINT_PADDING as i32,
        area.y + HINT_PADDING as i32 / 2,
        &line,
        color,
    );
}
