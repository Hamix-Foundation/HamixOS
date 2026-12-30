use hxdraw::{Color, ImageMut, Radii, Rect, Shape, Transform};
use hxweb_scene::{FontStyle, Scale, Sketches, TextRun, Typefaces};

use crate::icons::{self, Icon};
use crate::theme::glass;

pub const TEXT_SIZE: f32 = 13.0;
pub const SMALL: f32 = 12.0;
const FACET_ALPHA: u32 = 0x99;

const REGULAR: FontStyle = FontStyle {
    bold: false,
    italic: false,
    mono: false,
    face: 0,
};

pub struct Brush<'a, 'b> {
    target: &'a mut ImageMut<'b>,
    faces: &'a Typefaces<'static>,
    scale: Scale,
}

pub fn text_width(faces: &Typefaces, text: &str, size: f32) -> f32 {
    faces.width(REGULAR, size, 0.0, text)
}

pub fn fitted<'t>(faces: &Typefaces, text: &'t str, size: f32, width: f32) -> &'t str {
    let mut room = width;
    for (at, letter) in text.char_indices() {
        room -= text_width(faces, letter.encode_utf8(&mut [0; 4]), size);
        if room < 0.0 {
            return &text[..at];
        }
    }
    text
}

impl<'a, 'b> Brush<'a, 'b> {
    pub const fn new(target: &'a mut ImageMut<'b>, faces: &'a Typefaces<'static>, scale: f32) -> Self {
        Self {
            target,
            faces,
            scale: Scale(scale),
        }
    }

    pub const fn faces(&self) -> &'a Typefaces<'static> {
        self.faces
    }

    pub fn within(&mut self, area: Rect, draw: impl FnOnce(&mut Self)) {
        let old = self.target.clip();
        self.target.set_clip(self.scale.rect(area).intersect(&old));
        draw(self);
        self.target.set_clip(old);
    }

    pub fn fill(&mut self, area: Rect, color: Color) {
        self.target.fill(self.scale.rect(area), color);
    }

    fn shape(&self, area: Rect, radius: u32) -> Shape {
        Shape::new(self.scale.rect(area), Radii::all(self.scale.length(radius)))
    }

    pub fn round(&mut self, area: Rect, radius: u32, color: Color) {
        let shape = self.shape(area, radius);
        self.target.tint_shape(shape, None, color);
    }

    pub fn ring(&mut self, area: Rect, radius: u32, color: Color) {
        let outer = self.shape(area, radius);
        let line = self.scale.length(1).max(1);
        let inner = Rect::new(
            outer.area.x + line as i32,
            outer.area.y + line as i32,
            outer.area.width.saturating_sub(2 * line),
            outer.area.height.saturating_sub(2 * line),
        );
        let inner = Shape::new(inner, outer.radii.shrink(line));
        self.target.tint_shape(outer, Some(inner), color);
    }

    pub fn shadow(&mut self, area: Rect, radius: u32, blur: u32) {
        let shape = self.shape(area, radius);
        let fallen = Shape::new(shape.area.offset(0, self.scale.place(4)), shape.radii);
        self.target
            .soft_shadow(fallen, self.scale.length(blur), Color(0x7000_0000), shape);
    }

    pub fn text(&mut self, text: &str, (x, baseline): (f32, f32), size: f32, color: Color) -> f32 {
        let width = text_width(self.faces, text, size);
        let by = self.scale.0;
        let run = TextRun {
            x: x * by,
            baseline: baseline * by,
            width: width * by,
            size: size * by,
            spacing: 0.0,
            style: REGULAR,
            color,
            text: text.into(),
        };
        self.faces.draw(self.target, &Sketches::new(), &run, 0, 0, 255);
        width
    }

    pub fn label(&mut self, text: &str, area: Rect, size: f32, color: Color) {
        let room = area.width as f32;
        let shown = fitted(self.faces, text, size, room);
        let baseline = middle(area, size);
        if shown.len() == text.len() {
            self.text(shown, (area.x as f32, baseline), size, color);
            return;
        }
        let dots = text_width(self.faces, "…", size);
        let shown = fitted(self.faces, text, size, room - dots).trim_end();
        let width = self.text(shown, (area.x as f32, baseline), size, color);
        self.text("…", (area.x as f32 + width, baseline), size, color);
    }

    fn placed(&self, area: Rect, size: f32, grid: f32) -> Transform {
        let by = self.scale.0;
        let factor = size / grid * by;
        Transform {
            scale_x: factor,
            scale_y: factor,
            dx: ((area.x as f32 + (area.width as f32 - size) / 2.0) * by).round(),
            dy: ((area.y as f32 + (area.height as f32 - size) / 2.0) * by).round(),
        }
    }

    pub fn logo(&mut self, area: Rect, color: Color) {
        let transform = self.placed(area, area.width as f32, icons::LOGO_GRID);
        let [tile, facets] = icons::logo(transform);
        self.target.fill_path(&tile, color);
        self.target.fill_path(&facets, color);
        self.target.fill_path(&facets, glass(FACET_ALPHA, 0xff_ffff));
    }

    pub fn icon(&mut self, icon: Icon, area: Rect, size: f32, color: Color) {
        let transform = self.placed(area, size, icons::GRID);
        let path = icons::shape(icon, transform);
        self.target.fill_path(&path, color);
    }
}

pub fn middle(area: Rect, size: f32) -> f32 {
    area.y as f32 + area.height as f32 / 2.0 + size * 0.36
}
