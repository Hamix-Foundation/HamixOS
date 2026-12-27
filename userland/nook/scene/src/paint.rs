use alloc::collections::BTreeMap;
use alloc::vec::Vec;

use hxdraw::{Color, Image, ImageMut, Path, Radii, Rect, Shape};

use crate::item::{Fill, Item, Layer, Scene, Stop};
use crate::typeface::Typefaces;

const FULL_COVER: u32 = 255;
const MAX_MITRE: u32 = 256;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Bitmap {
    pub width: u32,
    pub height: u32,
    pub opaque: bool,
    pub pixels: Vec<u32>,
}

pub type Picture = BTreeMap<u32, Bitmap>;
pub type Offsets = BTreeMap<u32, i32>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct View {
    pub area: Rect,
    pub scroll: i32,
}

pub struct Painter<'a> {
    pub faces: &'a Typefaces<'a>,
    pub pictures: &'a Picture,
    pub offsets: &'a Offsets,
}

struct Level {
    clip: Rect,
    shift: (i32, i32),
    alpha: u32,
}

pub fn sticky_shift(position: i32, top: i32, from: i32, limit: i32) -> i32 {
    position.saturating_add(top).saturating_sub(from).clamp(0, limit)
}

fn gradient_at(stops: &[Stop], at: f32) -> Color {
    let after = stops.iter().position(|s| s.at >= at);
    match after {
        Some(0) => stops[0].color,
        Some(i) => {
            let (a, b) = (stops[i - 1], stops[i]);
            let span = (b.at - a.at).max(1e-6);
            a.color.mix(b.color, ((at - a.at) / span * 256.0) as u32)
        }
        None => stops.last().map_or(Color::TRANSPARENT, |s| s.color),
    }
}

fn rounded(area: Rect, radius: u32) -> Shape {
    Shape::new(area, Radii::all(radius))
}

impl Painter<'_> {
    pub fn paint(&self, target: &mut ImageMut, scene: &Scene, view: View) {
        let clip = target.clip().intersect(&view.area);
        if clip.is_empty() {
            return;
        }
        let outside = target.set_clip(clip);
        target.fill(clip, scene.background);
        let base = (view.area.x, view.area.y);
        let mut levels = alloc::vec![Level {
            clip,
            shift: (base.0, base.1.saturating_sub(view.scroll)),
            alpha: FULL_COVER,
        }];
        let mut skipped = 0u32;
        for item in &scene.items {
            let Some(top) = levels.last() else {
                break;
            };
            if skipped > 0 {
                match item {
                    Item::Pop => skipped -= 1,
                    push if push.is_push() => skipped += 1,
                    _ => {}
                }
                continue;
            }
            let (clip, shift, alpha) = (top.clip, top.shift, top.alpha);
            let next = match item {
                Item::Pop => {
                    if levels.len() > 1 {
                        levels.pop();
                    }
                    if let Some(top) = levels.last() {
                        target.set_clip(top.clip);
                    }
                    continue;
                }
                Item::PushClip(area) => Level {
                    clip: clip.intersect(&area.offset(shift.0, shift.1)),
                    shift,
                    alpha,
                },
                Item::PushOpacity(value) => Level {
                    clip,
                    shift,
                    alpha: alpha * u32::from(*value) / FULL_COVER,
                },
                Item::PushLayer(Layer::Fixed) => Level {
                    clip: view.area.intersect(&outside),
                    shift: base,
                    alpha,
                },
                Item::PushLayer(Layer::Sticky { top, from, limit }) => {
                    let position = base.1.saturating_sub(shift.1);
                    Level {
                        clip,
                        shift: (shift.0, shift.1 + sticky_shift(position, *top, *from, *limit)),
                        alpha,
                    }
                }
                Item::PushLayer(Layer::Scroller { id, area, content }) => {
                    let limit = content.saturating_sub(area.height) as i32;
                    let offset = self.offsets.get(id).map_or(0, |o| (*o).clamp(0, limit));
                    Level {
                        clip: clip.intersect(&area.offset(shift.0, shift.1)),
                        shift: (shift.0, shift.1 - offset),
                        alpha,
                    }
                }
                _ => {
                    let bounds = item.bounds().unwrap_or_default().offset(shift.0, shift.1);
                    if !bounds.intersect(&clip).is_empty() {
                        self.item(target, item, shift, alpha);
                    }
                    continue;
                }
            };
            match next.clip.is_empty() || next.alpha == 0 {
                true => skipped = 1,
                false => {
                    target.set_clip(next.clip);
                    levels.push(next);
                }
            }
        }
        target.set_clip(outside);
    }

    fn item(&self, target: &mut ImageMut, item: &Item, (dx, dy): (i32, i32), alpha: u32) {
        let fade = |c: Color| if alpha == FULL_COVER { c } else { c.fade(alpha) };
        match item {
            Item::Box { area, radius, fill } => {
                let area = area.offset(dx, dy);
                match (fill, radius) {
                    (Fill::Solid(color), 0) => target.fill(area, fade(*color)),
                    (Fill::Solid(color), _) => {
                        let color = fade(*color);
                        target.fill_shape(rounded(area, *radius), None, |_, _| color);
                    }
                    (Fill::Linear { x, y, stops }, _) => {
                        let (w, h) = (area.width as f32, area.height as f32);
                        let length = (w * x.abs() + h * y.abs()).max(1.0);
                        let (cx, cy) = (area.x as f32 + w / 2.0, area.y as f32 + h / 2.0);
                        target.fill_shape(rounded(area, *radius), None, |px, py| {
                            let along = (px as f32 + 0.5 - cx) * x + (py as f32 + 0.5 - cy) * y;
                            fade(gradient_at(stops, along / length + 0.5))
                        });
                    }
                }
            }
            Item::Ring {
                area,
                radius,
                widths,
                colors,
            } => ring(target, area.offset(dx, dy), *radius, *widths, colors.map(fade)),
            Item::Shadow {
                area,
                radius,
                blur,
                color,
                hole,
            } => {
                let shape = rounded(area.offset(dx, dy), *radius);
                let hole = rounded(hole.offset(dx, dy), *radius);
                let color = fade(*color);
                match blur {
                    0 => target.fill_shape(shape, Some(hole), |_, _| color),
                    blur => target.soft_shadow(shape, *blur, color, hole),
                }
            }
            Item::Text(run) => self.faces.draw(target, run, dx, dy, alpha),
            Item::Picture { area, radius, image } => {
                if let Some(bitmap) = self.pictures.get(image) {
                    picture(target, bitmap, area.offset(dx, dy), *radius, alpha);
                }
            }
            _ => {}
        }
    }
}

fn ring(target: &mut ImageMut, area: Rect, radius: u32, widths: [u32; 4], colors: [Color; 4]) {
    let [top, right, bottom, left] = widths;
    let uniform = widths.iter().all(|w| *w == top) && colors.iter().all(|c| *c == colors[0]);
    let inner = Rect::new(
        area.x.saturating_add(left as i32),
        area.y.saturating_add(top as i32),
        area.width.saturating_sub(left + right),
        area.height.saturating_sub(top + bottom),
    );
    if radius > 0 {
        let hole = rounded(inner, radius.saturating_sub(top.min(left)));
        let (right_edge, bottom_edge) = (inner.right() as i32, inner.bottom() as i32);
        target.fill_shape(rounded(area, radius), Some(hole), |x, y| match (x, y) {
            _ if uniform => colors[0],
            _ if y < inner.y && top > 0 => colors[0],
            _ if y >= bottom_edge && bottom > 0 => colors[2],
            _ if x >= right_edge && right > 0 => colors[1],
            _ if left > 0 => colors[3],
            _ => Color::TRANSPARENT,
        });
        return;
    }
    let is_mitred = inner.is_empty() && area.width <= MAX_MITRE && area.height <= MAX_MITRE;
    if is_mitred && !uniform {
        return mitred(target, area, &inner, colors);
    }
    let edge = |offset: u32| area.y.saturating_add(offset as i32);
    target.fill(Rect::new(area.x, area.y, area.width, top), colors[0]);
    target.fill(
        Rect::new(area.x, edge(area.height.saturating_sub(bottom)), area.width, bottom),
        colors[2],
    );
    let right_x = area.x.saturating_add(area.width.saturating_sub(right) as i32);
    target.fill(Rect::new(right_x, inner.y, right, inner.height), colors[1]);
    target.fill(Rect::new(area.x, inner.y, left, inner.height), colors[3]);
}

fn mitred(target: &mut ImageMut, area: Rect, inner: &Rect, colors: [Color; 4]) {
    let (left, top) = (area.x as f32, area.y as f32);
    let (right, bottom) = (left + area.width as f32, top + area.height as f32);
    let (inner_left, inner_top) = (inner.x as f32, inner.y as f32);
    let (inner_right, inner_bottom) = (inner_left + inner.width as f32, inner_top + inner.height as f32);
    let outer = [(left, top), (right, top), (right, bottom), (left, bottom)];
    let hole = [
        (inner_left, inner_top),
        (inner_right, inner_top),
        (inner_right, inner_bottom),
        (inner_left, inner_bottom),
    ];
    for (side, color) in colors.into_iter().enumerate().filter(|(_, c)| c.alpha() > 0) {
        let next = (side + 1) % outer.len();
        let mut path = Path::default();
        path.move_to(outer[side].0, outer[side].1);
        path.line_to(outer[next].0, outer[next].1);
        path.line_to(hole[next].0, hole[next].1);
        path.line_to(hole[side].0, hole[side].1);
        path.close();
        target.fill_path(&path, color);
    }
}

fn picture(target: &mut ImageMut, bitmap: &Bitmap, area: Rect, radius: u32, alpha: u32) {
    if area.is_empty() || bitmap.width == 0 || bitmap.height == 0 {
        return;
    }
    let exact = (bitmap.width, bitmap.height) == (area.width, area.height);
    if exact && radius == 0 && alpha == FULL_COVER {
        let Ok(image) = Image::new(&bitmap.pixels, bitmap.width, bitmap.height, bitmap.width as usize) else {
            return;
        };
        match bitmap.opaque {
            true => target.copy(&image, image.bounds(), area.x, area.y),
            false => target.blend(&image, image.bounds(), area.x, area.y),
        }
        return;
    }
    let sample = |x: i32, y: i32| {
        let column = u64::from((x - area.x).max(0) as u32) * u64::from(bitmap.width) / u64::from(area.width);
        let row = u64::from((y - area.y).max(0) as u32) * u64::from(bitmap.height) / u64::from(area.height);
        let index = row as usize * bitmap.width as usize + column as usize;
        let color = bitmap.pixels.get(index).map_or(Color::TRANSPARENT, |p| Color(*p));
        if alpha == FULL_COVER { color } else { color.fade(alpha) }
    };
    target.fill_shape(rounded(area, radius), None, sample);
}
