use alloc::collections::BTreeMap;
use alloc::vec::Vec;

use hxdraw::math::floor;
use hxdraw::{Color, Image, ImageMut, Path, Radii, Rect, Shape};

use crate::item::{Fill, Group, Item, Layer, Matrix, Scene, Veil};
use crate::typeface::{Sketches, Typefaces};

const FULL_COVER: u32 = 255;
const MAX_MITRE: u32 = 256;
const MAX_GROUP: u64 = 4096 * 4096;
const MAX_NESTING: usize = 24;
const MAX_KEPT: u64 = 2048 * 2048;
const MAX_KEPT_LAYERS: usize = 4;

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
    pub sketches: &'a Sketches,
}

struct Kept {
    items: Vec<Item>,
    source: Rect,
    blur: u32,
    veil: Option<Veil>,
    glyphs: usize,
    offsets: Offsets,
    has_pictures: bool,
    pixels: Vec<u32>,
}

#[derive(Default)]
pub struct Layers {
    kept: Vec<Kept>,
}

impl Layers {
    pub fn clear(&mut self) {
        self.kept.clear();
    }

    pub fn forget_pictures(&mut self) {
        self.kept.retain(|k| !k.has_pictures);
    }
}

fn can_be_kept(items: &[Item]) -> bool {
    items
        .iter()
        .all(|item| !matches!(item, Item::PushLayer(Layer::Fixed | Layer::Sticky { .. })))
}

#[derive(Clone, Copy)]
struct Level {
    clip: Rect,
    shift: (i32, i32),
    alpha: u32,
    window: Rect,
    origin: (i32, i32),
}

struct Cut {
    level: usize,
    shape: Shape,
    kept: Vec<(Rect, Vec<u32>)>,
}

impl Cut {
    fn new(target: &mut ImageMut, area: Rect, corners: Radii, clip: Rect, level: usize) -> Option<Self> {
        if corners.is_square() {
            return None;
        }
        let shape = Shape::new(area, corners);
        let Radii {
            top_left,
            top_right,
            bottom_right,
            bottom_left,
        } = shape.radii;
        let (right, bottom) = (area.right() as i32, area.bottom() as i32);
        let places = [
            (area.x, area.y, top_left),
            (right - top_right as i32, area.y, top_right),
            (right - bottom_right as i32, bottom - bottom_right as i32, bottom_right),
            (area.x, bottom - bottom_left as i32, bottom_left),
        ];
        let keep = |(x, y, size): (i32, i32, u32)| {
            let place = Rect::new(x, y, size, size).intersect(&clip);
            let lines = place.y..place.y + place.height as i32;
            let columns = place.x as usize..place.x as usize + place.width as usize;
            if place.is_empty() {
                return None;
            }
            let mut pixels = Vec::with_capacity(place.area() as usize);
            lines.for_each(|line| pixels.extend_from_slice(&target.row_mut(line as u32)[columns.clone()]));
            Some((place, pixels))
        };
        let kept: Vec<_> = places.into_iter().filter_map(keep).collect();
        (!kept.is_empty()).then_some(Self { level, shape, kept })
    }

    fn restore(self, target: &mut ImageMut) {
        for (place, pixels) in self.kept {
            let lines = place.y..place.y + place.height as i32;
            for (line, old) in lines.zip(pixels.chunks_exact(place.width as usize)) {
                let row = &mut target.row_mut(line as u32)[place.x as usize..][..old.len()];
                for ((x, pixel), old) in (place.x..).zip(row).zip(old) {
                    let cover = self.shape.coverage(x, line) * 256 / Shape::FULL;
                    if cover < 256 {
                        *pixel = Color(*old).mix(Color(*pixel), cover).0;
                    }
                }
            }
        }
    }
}

pub fn sticky_shift(position: i32, top: i32, from: i32, (least, most): (i32, i32)) -> i32 {
    position.saturating_add(top).saturating_sub(from).clamp(least, most)
}

fn rounded(area: Rect, corners: Radii) -> Shape {
    Shape::new(area, corners)
}

pub fn whole(value: f32) -> i32 {
    floor(value + 0.5) as i32
}

fn end_of(items: &[Item]) -> usize {
    let mut depth = 1;
    for (i, item) in items.iter().enumerate() {
        match item {
            Item::Pop => depth -= 1,
            push if push.is_push() => depth += 1,
            _ => {}
        }
        if depth == 0 {
            return i;
        }
    }
    items.len()
}

impl Painter<'_> {
    pub fn paint(&self, target: &mut ImageMut, scene: &Scene, view: View) {
        self.paint_keeping(target, scene, view, &mut Layers::default());
    }

    pub fn paint_keeping(&self, target: &mut ImageMut, scene: &Scene, view: View, layers: &mut Layers) {
        let clip = target.clip().intersect(&view.area);
        if clip.is_empty() {
            return;
        }
        let outside = target.set_clip(clip);
        target.fill(clip, scene.background);
        let level = Level {
            clip,
            shift: (view.area.x, view.area.y.saturating_sub(view.scroll)),
            alpha: FULL_COVER,
            window: view.area.intersect(&outside),
            origin: (view.area.x, view.area.y),
        };
        self.run(target, &scene.items, level, 0, layers);
        target.set_clip(outside);
    }

    fn run(&self, target: &mut ImageMut, items: &[Item], level: Level, depth: usize, layers: &mut Layers) {
        let mut levels = alloc::vec![level];
        let mut cuts: Vec<Cut> = Vec::new();
        let mut at = 0;
        while let (Some(item), Some(top)) = (items.get(at), levels.last()) {
            at += 1;
            let Level {
                clip,
                shift,
                alpha,
                window,
                origin,
            } = *top;
            let next = match item {
                Item::Pop => {
                    if let Some(cut) = cuts.pop_if(|cut| cut.level == levels.len()) {
                        cut.restore(target);
                    }
                    if levels.len() > 1 {
                        levels.pop();
                    }
                    if let Some(top) = levels.last() {
                        target.set_clip(top.clip);
                    }
                    continue;
                }
                Item::PushClip(area, corners) => {
                    let area = area.offset(shift.0, shift.1);
                    let clip = clip.intersect(&area);
                    if alpha > 0 {
                        cuts.extend(Cut::new(target, area, *corners, clip, levels.len() + 1));
                    }
                    Level {
                        clip,
                        shift,
                        alpha,
                        window,
                        origin,
                    }
                }
                Item::PushGroup(group) => {
                    let inside = &items[at..];
                    let inside = &inside[..end_of(inside)];
                    let is_plain = group.blur == 0 && group.veil.is_none();
                    let is_single = matches!(inside, [only] if !only.is_push());
                    let is_flat = group.opacity == u8::MAX || is_single;
                    match is_plain && is_flat && group.matrix.is_shift() {
                        true => {
                            let [.., x, y] = group.matrix.0;
                            Level {
                                clip,
                                shift: (shift.0 + whole(x), shift.1 + whole(y)),
                                alpha: alpha * u32::from(group.opacity) / FULL_COVER,
                                window,
                                origin,
                            }
                        }
                        false => {
                            let (is_seen, level) = (group.opacity > 0 && depth < MAX_NESTING, *top);
                            if is_seen {
                                self.group(target, group, inside, level, depth, layers);
                            }
                            at += inside.len() + 1;
                            continue;
                        }
                    }
                }
                Item::PushLayer(Layer::Fixed) => Level {
                    clip: window,
                    shift: origin,
                    alpha,
                    window,
                    origin,
                },
                Item::PushLayer(Layer::Sticky { top, from, least, most }) => {
                    let position = origin.1.saturating_sub(shift.1);
                    Level {
                        clip,
                        shift: (shift.0, shift.1 + sticky_shift(position, *top, *from, (*least, *most))),
                        alpha,
                        window,
                        origin,
                    }
                }
                Item::PushLayer(Layer::Scroller { id, area, content }) => {
                    let limit = content.saturating_sub(area.height) as i32;
                    let offset = self.offsets.get(id).map_or(0, |o| (*o).clamp(0, limit));
                    Level {
                        clip: clip.intersect(&area.offset(shift.0, shift.1)),
                        shift: (shift.0, shift.1 - offset),
                        alpha,
                        window,
                        origin,
                    }
                }
                Item::PushLayer(Layer::Frame { id, area, content }) => {
                    let place = area.offset(shift.0, shift.1);
                    let limit = content.saturating_sub(area.height) as i32;
                    let offset = self.offsets.get(id).map_or(0, |o| (*o).clamp(0, limit));
                    Level {
                        clip: clip.intersect(&place),
                        shift: (place.x, place.y - offset),
                        alpha,
                        window: clip.intersect(&place),
                        origin: (place.x, place.y),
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
                true => at += end_of(&items[at..]) + 1,
                false => {
                    target.set_clip(next.clip);
                    levels.push(next);
                }
            }
        }
    }

    fn group(
        &self,
        target: &mut ImageMut,
        group: &Group,
        items: &[Item],
        level: Level,
        depth: usize,
        layers: &mut Layers,
    ) {
        let on_screen = Matrix::shift(level.shift.0 as f32, level.shift.1 as f32).then(group.matrix);
        let Some(back) = on_screen.inverse() else {
            return;
        };
        let reach = 2 * group.blur;
        let shown = on_screen.cover(grown(group.area, reach)).intersect(&level.clip);
        if shown.is_empty() {
            return;
        }
        let all = grown(group.area, reach);
        let keeps = all.area() <= MAX_KEPT && can_be_kept(items);
        let source = match keeps {
            true => all,
            false => grown(back.cover(shown), reach).intersect(&all),
        };
        if source.is_empty() || source.area() > MAX_GROUP {
            return;
        }
        let glyphs = self.sketches.values().map(|s| s.glyphs.len()).sum();
        let found = keeps.then(|| {
            layers.kept.iter().position(|k| {
                (k.source, k.blur, k.glyphs) == (source, group.blur, glyphs)
                    && k.veil == group.veil
                    && k.offsets == *self.offsets
                    && k.items == items
            })
        });
        let pixels = match found.flatten() {
            Some(index) => layers.kept.remove(index).pixels,
            None => {
                let apart = (level.origin.0 - level.shift.0, level.origin.1 - level.shift.1);
                let Some(pixels) = self.layer(group, items, source, apart, depth, layers) else {
                    return;
                };
                pixels
            }
        };
        let alpha = level.alpha * u32::from(group.opacity) / FULL_COVER;
        let clip = target.set_clip(level.clip);
        spread(target, &pixels, source, &on_screen, &back, shown, alpha);
        target.set_clip(clip);
        if keeps {
            if layers.kept.len() >= MAX_KEPT_LAYERS {
                layers.kept.remove(0);
            }
            layers.kept.push(Kept {
                items: items.to_vec(),
                source,
                blur: group.blur,
                veil: group.veil.clone(),
                glyphs,
                offsets: self.offsets.clone(),
                has_pictures: items.iter().any(|i| matches!(i, Item::Picture { .. })),
                pixels,
            });
        }
    }

    fn layer(
        &self,
        group: &Group,
        items: &[Item],
        source: Rect,
        apart: (i32, i32),
        depth: usize,
        layers: &mut Layers,
    ) -> Option<Vec<u32>> {
        let mut pixels = alloc::vec![0u32; source.area() as usize];
        let size = (source.width, source.height);
        let mut layer = ImageMut::new(&mut pixels, size.0, size.1, size.0 as usize).ok()?;
        let shift = (-source.x, -source.y);
        let inner = Level {
            clip: layer.bounds(),
            shift,
            alpha: FULL_COVER,
            window: layer.bounds(),
            origin: (shift.0 + apart.0, shift.1 + apart.1),
        };
        self.run(&mut layer, items, inner, depth + 1, layers);
        if group.blur > 0 {
            smear(
                &mut pixels,
                (source.width as usize, source.height as usize),
                group.blur as usize,
            );
        }
        if let Some(veil) = &group.veil {
            cover(&mut pixels, source, veil);
        }
        Some(pixels)
    }

    fn item(&self, target: &mut ImageMut, item: &Item, (dx, dy): (i32, i32), alpha: u32) {
        let fade = |c: Color| if alpha == FULL_COVER { c } else { c.fade(alpha) };
        match item {
            Item::Box { area, corners, fill } => {
                let area = area.offset(dx, dy);
                match fill {
                    Fill::Solid(color) if corners.is_square() => target.fill(area, fade(*color)),
                    Fill::Solid(color) => {
                        let color = fade(*color);
                        target.fill_shape(rounded(area, *corners), None, |_, _| color);
                    }
                    Fill::Blend(blend) => blend.paint(target, area, *corners, alpha),
                }
            }
            Item::Ring {
                area,
                corners,
                widths,
                colors,
            } => ring(target, area.offset(dx, dy), *corners, *widths, colors.map(fade)),
            Item::Shadow {
                area,
                corners,
                blur,
                color,
                hole,
                hole_corners,
            } => {
                let shape = rounded(area.offset(dx, dy), *corners);
                let hole = rounded(hole.offset(dx, dy), *hole_corners);
                let color = fade(*color);
                match blur {
                    0 => target.fill_shape(shape, Some(hole), |_, _| color),
                    blur => target.soft_shadow(shape, *blur, color, hole),
                }
            }
            Item::Inset {
                area,
                corners,
                blur,
                color,
                hole,
                hole_corners,
            } => {
                let shape = rounded(area.offset(dx, dy), *corners);
                let hole = rounded(hole.offset(dx, dy), *hole_corners);
                let color = fade(*color);
                match blur {
                    0 => target.fill_shape(shape, Some(hole), |_, _| color),
                    blur => target.inner_shadow(shape, *blur, color, hole),
                }
            }
            Item::Text(run) => self.faces.draw(target, self.sketches, run, dx, dy, alpha),
            Item::Picture { area, corners, image } => {
                if let Some(bitmap) = self.pictures.get(image) {
                    picture(target, bitmap, area.offset(dx, dy), *corners, alpha);
                }
            }
            _ => {}
        }
    }
}

fn ring(target: &mut ImageMut, area: Rect, corners: Radii, widths: [u32; 4], colors: [Color; 4]) {
    let [top, right, bottom, left] = widths;
    let uniform = widths.iter().all(|w| *w == top) && colors.iter().all(|c| *c == colors[0]);
    let inner = Rect::new(
        area.x.saturating_add(left as i32),
        area.y.saturating_add(top as i32),
        area.width.saturating_sub(left + right),
        area.height.saturating_sub(top + bottom),
    );
    if !corners.is_square() {
        let hole = rounded(inner, corners.shrink(top.min(left)));
        let (right_edge, bottom_edge) = (inner.right() as i32, inner.bottom() as i32);
        target.fill_shape(rounded(area, corners), Some(hole), |x, y| match (x, y) {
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

fn picture(target: &mut ImageMut, bitmap: &Bitmap, area: Rect, corners: Radii, alpha: u32) {
    if area.is_empty() || bitmap.width == 0 || bitmap.height == 0 {
        return;
    }
    let exact = (bitmap.width, bitmap.height) == (area.width, area.height);
    if exact && corners.is_square() && alpha == FULL_COVER {
        let Ok(image) = Image::new(&bitmap.pixels, bitmap.width, bitmap.height, bitmap.width as usize) else {
            return;
        };
        match bitmap.opaque {
            true => target.copy(&image, image.bounds(), area.x, area.y),
            false => target.blend(&image, image.bounds(), area.x, area.y),
        }
        return;
    }
    if corners.is_square() {
        return scaled(target, bitmap, area, alpha);
    }
    let sample = |x: i32, y: i32| {
        let column = u64::from((x - area.x).max(0) as u32) * u64::from(bitmap.width) / u64::from(area.width);
        let row = u64::from((y - area.y).max(0) as u32) * u64::from(bitmap.height) / u64::from(area.height);
        let index = row as usize * bitmap.width as usize + column as usize;
        let color = bitmap.pixels.get(index).map_or(Color::TRANSPARENT, |p| Color(*p));
        if alpha == FULL_COVER { color } else { color.fade(alpha) }
    };
    target.fill_shape(rounded(area, corners), None, sample);
}

fn nearest(at: i32, from: u32, to: u32) -> usize {
    (u64::from(at.max(0) as u32) * u64::from(from) / u64::from(to)) as usize
}

fn scaled(target: &mut ImageMut, bitmap: &Bitmap, area: Rect, alpha: u32) {
    let clip = area.intersect(&target.clip());
    if clip.is_empty() {
        return;
    }
    let (left, width) = (clip.x as usize, clip.width as usize);
    let columns: Vec<usize> = (clip.x..clip.x + clip.width as i32)
        .map(|x| nearest(x - area.x, bitmap.width, area.width))
        .collect();
    let covers = bitmap.opaque && alpha == FULL_COVER;
    let mut drawn: Option<(usize, u32)> = None;
    for line in clip.y..clip.y + clip.height as i32 {
        let row = nearest(line - area.y, bitmap.height, area.height);
        let start = row * bitmap.width as usize;
        let Some(source) = bitmap.pixels.get(start..start + bitmap.width as usize) else {
            continue;
        };
        if let Some((_, above)) = drawn.filter(|(same, _)| covers && *same == row) {
            target.repeat_row(above, line as u32, left, width);
            continue;
        }
        let out = &mut target.row_mut(line as u32)[left..][..width];
        for (pixel, column) in out.iter_mut().zip(&columns) {
            let color = Color(source[*column]);
            *pixel = match covers {
                true => color.0,
                false => color.fade(alpha).over(Color(*pixel)).0,
            };
        }
        drawn = Some((row, line as u32));
    }
}

pub(crate) fn grown(area: Rect, by: u32) -> Rect {
    let reach = by as i32;
    Rect::new(
        area.x - reach,
        area.y - reach,
        area.width + 2 * by,
        area.height + 2 * by,
    )
}

fn cover(pixels: &mut [u32], source: Rect, veil: &Veil) {
    let area = veil.area.offset(-source.x, -source.y);
    let width = source.width as usize;
    let inside = area.intersect(&Rect::sized(source.width, source.height));
    for (y, row) in pixels.chunks_exact_mut(width).enumerate() {
        let is_inside = y as i32 >= inside.y && (y as i32) < inside.y + inside.height as i32;
        let (from, to) = match is_inside {
            true => (inside.x as usize, inside.x as usize + inside.width as usize),
            false => (width, width),
        };
        row[..from].fill(0);
        row[to..].fill(0);
    }
    veil.blend.each_row(area, inside, |line, colors| {
        let start = line as usize * width + inside.x as usize;
        for (pixel, color) in pixels[start..start + colors.len()].iter_mut().zip(colors) {
            *pixel = Color(*pixel).fade(color.alpha()).0;
        }
    });
}

fn channels(pixel: u32) -> [u32; 4] {
    [pixel >> 24, (pixel >> 16) & 0xff, (pixel >> 8) & 0xff, pixel & 0xff]
}

fn smear_line(line: &mut [u32], scratch: &mut Vec<u32>, reach: usize) {
    scratch.clear();
    scratch.extend_from_slice(line);
    let span = 2 * reach as u32 + 1;
    let mut sums = [0u32; 4];
    let at = |i: usize| scratch.get(i).map_or([0; 4], |p| channels(*p));
    for i in 0..reach {
        let next = at(i);
        (0..4).for_each(|c| sums[c] += next[c]);
    }
    for (i, pixel) in line.iter_mut().enumerate() {
        let next = at(i + reach);
        (0..4).for_each(|c| sums[c] += next[c]);
        let [a, r, g, b] = sums.map(|s| (s + span / 2) / span);
        *pixel = a << 24 | r << 16 | g << 8 | b;
        if let Some(gone) = i.checked_sub(reach) {
            let gone = at(gone);
            (0..4).for_each(|c| sums[c] -= gone[c]);
        }
    }
}

fn smear(pixels: &mut [u32], (width, height): (usize, usize), blur: usize) {
    const PASSES: usize = 3;
    let reach = blur.div_ceil(2).max(1);
    let mut scratch = Vec::with_capacity(width.max(height));
    let mut column = Vec::with_capacity(height);
    for row in pixels.chunks_exact_mut(width) {
        (0..PASSES).for_each(|_| smear_line(row, &mut scratch, reach));
    }
    for x in 0..width {
        column.clear();
        column.extend(pixels[x..].iter().step_by(width));
        (0..PASSES).for_each(|_| smear_line(&mut column, &mut scratch, reach));
        for (pixel, value) in pixels[x..].iter_mut().step_by(width).zip(&column) {
            *pixel = *value;
        }
    }
}

struct Sample {
    near: usize,
    far: usize,
    weight: u32,
}

fn sample(at: f32, count: u32) -> Option<Sample> {
    let low = floor(at);
    let first = low as i32;
    let last = count as i32 - 1;
    (first >= -1 && first <= last).then(|| Sample {
        near: (first + 1) as usize,
        far: (first + 2) as usize,
        weight: ((at - low) * 256.0) as u32,
    })
}

fn stretch(target: &mut ImageMut, pixels: &[u32], source: Rect, back: &Matrix, clip: Rect, alpha: u32) {
    let width = source.width as usize;
    let framed = width + 2;
    let place = |column: i32, line: i32| back.apply(column as f32 + 0.5, line as f32 + 0.5);
    let columns: Vec<Option<Sample>> = (clip.x..clip.x + clip.width as i32)
        .map(|x| sample(place(x, clip.y).0 - source.x as f32 - 0.5, source.width))
        .collect();
    let load = |into: &mut Vec<u32>, line: usize| {
        into.clear();
        into.resize(framed, 0);
        if let Some(row) = line.checked_sub(1).and_then(|l| pixels.get(l * width..(l + 1) * width)) {
            into[1..=width].copy_from_slice(row);
        }
    };
    let (mut upper, mut lower) = (Vec::with_capacity(framed), Vec::with_capacity(framed));
    let mut loaded = None;
    for line in clip.y..clip.y + clip.height as i32 {
        let Some(row) = sample(place(clip.x, line).1 - source.y as f32 - 0.5, source.height) else {
            continue;
        };
        if loaded != Some(row.near) {
            load(&mut upper, row.near);
            load(&mut lower, row.far);
            loaded = Some(row.near);
        }
        let out = &mut target.row_mut(line as u32)[clip.x as usize..][..clip.width as usize];
        for (pixel, column) in out.iter_mut().zip(&columns) {
            let Some(column) = column else {
                continue;
            };
            let pair = |line: &[u32]| Color(line[column.near]).mix(Color(line[column.far]), column.weight);
            let mut color = pair(&upper).mix(pair(&lower), row.weight);
            if alpha != FULL_COVER {
                color = color.fade(alpha);
            }
            *pixel = color.over(Color(*pixel)).0;
        }
    }
}

fn spread(
    target: &mut ImageMut,
    pixels: &[u32],
    source: Rect,
    on_screen: &Matrix,
    back: &Matrix,
    shown: Rect,
    alpha: u32,
) {
    let width = source.width as usize;
    if on_screen.is_shift() {
        let [.., x, y] = on_screen.0;
        let place = source.offset(whole(x), whole(y));
        let clip = place.intersect(&target.clip());
        for line in clip.y..clip.y + clip.height as i32 {
            let start = (line - place.y) as usize * width + (clip.x - place.x) as usize;
            let row = &mut target.row_mut(line as u32)[clip.x as usize..][..clip.width as usize];
            for (pixel, color) in row.iter_mut().zip(&pixels[start..]) {
                if *color != 0 {
                    *pixel = Color(*color).fade(alpha).over(Color(*pixel)).0;
                }
            }
        }
        return;
    }
    let clip = shown.intersect(&target.clip());
    let [step_x, step_y, skew, ..] = back.0;
    if step_y == 0.0 && skew == 0.0 {
        return stretch(target, pixels, source, back, clip, alpha);
    }
    let at = |x: i32, y: i32| match x >= 0 && y >= 0 && x < source.width as i32 && y < source.height as i32 {
        true => Color(pixels[y as usize * width + x as usize]),
        false => Color::TRANSPARENT,
    };
    for line in clip.y..clip.y + clip.height as i32 {
        let (x, y) = back.apply(clip.x as f32 + 0.5, line as f32 + 0.5);
        let (mut x, mut y) = (x - source.x as f32 - 0.5, y - source.y as f32 - 0.5);
        let row = &mut target.row_mut(line as u32)[clip.x as usize..][..clip.width as usize];
        for pixel in row {
            let (left, top) = (floor(x), floor(y));
            let (wx, wy) = (((x - left) * 256.0) as u32, ((y - top) * 256.0) as u32);
            let (column, line) = (left as i32, top as i32);
            let is_near = column >= -1 && line >= -1 && column < source.width as i32 && line < source.height as i32;
            if is_near {
                let upper = at(column, line).mix(at(column + 1, line), wx);
                let lower = at(column, line + 1).mix(at(column + 1, line + 1), wx);
                *pixel = upper.mix(lower, wy).fade(alpha).over(Color(*pixel)).0;
            }
            (x, y) = (x + step_x, y + step_y);
        }
    }
}
