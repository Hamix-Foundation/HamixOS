use alloc::collections::BTreeMap;
use alloc::vec::Vec;

use hxdraw::math::floor;
use hxdraw::{Color, Image, ImageMut, Path, Radii, Rect, Shape, row};

use crate::crew::{each, hands};
use crate::item::{Fill, Group, Item, Layer, Matrix, Scene, Veil};
use crate::smear::smear;
use crate::typeface::{Sketches, Typefaces};

const FULL_COVER: u32 = 255;
const MAX_MITRE: u32 = 256;
const MAX_GROUP: u64 = 4096 * 4096;
const MAX_NESTING: usize = 24;
const MAX_KEPT: u64 = 2048 * 2048;
const MAX_KEPT_IN_ALL: u64 = 16 << 20;
const WORTH_SHARING: u64 = 1 << 16;
const BANDS_EACH: u32 = 2;
const GRID: i32 = 8;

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
    turn: u32,
    pixels: Vec<u32>,
}

#[derive(Default)]
pub struct Layers {
    kept: Vec<Kept>,
    turn: u32,
}

impl Layers {
    pub fn clear(&mut self) {
        self.kept.clear();
    }

    pub fn forget_pictures(&mut self) {
        self.kept.retain(|k| !k.has_pictures);
    }

    fn find(&self, wanted: &Wanted, offsets: &Offsets) -> Option<usize> {
        self.kept.iter().position(|k| {
            (k.source, k.blur, k.glyphs) == (wanted.source, wanted.group.blur, wanted.glyphs)
                && k.veil == wanted.group.veil
                && k.offsets == *offsets
                && k.items == wanted.items
        })
    }

    fn make_room(&mut self, area: u64) -> bool {
        let mut used: u64 = self.kept.iter().map(|k| k.source.area()).sum();
        while used + area > MAX_KEPT_IN_ALL {
            let turn = self.turn;
            let Some(oldest) = self.kept.iter().position(|k| k.turn != turn) else {
                return false;
            };
            used -= self.kept.remove(oldest).source.area();
        }
        true
    }
}

struct Wanted<'a> {
    group: &'a Group,
    items: &'a [Item],
    source: Rect,
    glyphs: usize,
    keeps: bool,
    on_screen: Matrix,
    back: Matrix,
    shown: Rect,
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

impl Level {
    fn lifted(self, by: i32) -> Self {
        Self {
            clip: self.clip.offset(0, -by),
            shift: (self.shift.0, self.shift.1 - by),
            window: self.window.offset(0, -by),
            origin: (self.origin.0, self.origin.1 - by),
            ..self
        }
    }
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
        let seen = clip.intersect(&target.bounds());
        let keep = |(x, y, size): (i32, i32, u32)| {
            let place = Rect::new(x, y, size, size).intersect(&seen);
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
            let mut covers = alloc::vec![0u8; place.width as usize];
            for (line, old) in lines.zip(pixels.chunks_exact(place.width as usize)) {
                self.shape.covers(line, place.x, &mut covers);
                let row = &mut target.row_mut(line as u32)[place.x as usize..][..old.len()];
                for ((cover, pixel), old) in covers.iter().zip(row).zip(old) {
                    if *cover < u8::MAX {
                        *pixel = Color(*old).mix(Color(*pixel), u32::from(*cover) * 256 / 255).0;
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
        layers.turn = layers.turn.wrapping_add(1);
        self.share(target, &scene.items, level, 0, layers);
        target.set_clip(outside);
    }

    fn share(&self, target: &mut ImageMut, items: &[Item], level: Level, depth: usize, layers: &mut Layers) {
        self.prepare(items, level, depth, layers);
        let layers = &*layers;
        let count = match level.clip.area() >= WORTH_SHARING && hands() > 1 {
            true => hands() as u32 * BANDS_EACH,
            false => 1,
        };
        each(target.bands(count), |(top, mut band)| {
            let level = level.lifted(top);
            let clip = level.clip.intersect(&band.clip());
            self.run(&mut band, items, Level { clip, ..level }, depth, layers);
        });
    }

    fn prepare(&self, items: &[Item], level: Level, depth: usize, layers: &mut Layers) {
        let mut found = Vec::new();
        self.walk(&mut Finder(&mut found), items, level, depth);
        for (group, inside, level) in found {
            let Some(wanted) = self.wanted(group, inside, level).filter(|w| w.keeps) else {
                continue;
            };
            let known = layers.find(&wanted, self.offsets);
            let turn = layers.turn;
            if let Some(index) = known {
                layers.kept[index].turn = turn;
                continue;
            }
            if !layers.make_room(wanted.source.area()) {
                continue;
            }
            let Some(pixels) = self.layer(&wanted, level, depth, Some(layers)) else {
                continue;
            };
            layers.kept.push(Kept {
                items: inside.to_vec(),
                source: wanted.source,
                blur: group.blur,
                veil: group.veil.clone(),
                glyphs: wanted.glyphs,
                offsets: self.offsets.clone(),
                has_pictures: inside.iter().any(|i| matches!(i, Item::Picture { .. })),
                turn,
                pixels,
            });
        }
    }

    fn run(&self, target: &mut ImageMut, items: &[Item], level: Level, depth: usize, layers: &Layers) {
        target.set_clip(level.clip);
        let mut brush = Brush {
            painter: self,
            target,
            layers,
            depth,
            cuts: Vec::new(),
        };
        self.walk(&mut brush, items, level, depth);
    }

    fn walk<'s>(&self, hand: &mut impl Hand<'s>, items: &'s [Item], level: Level, depth: usize) {
        let mut levels = alloc::vec![level];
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
                    hand.uncut(levels.len());
                    if levels.len() > 1 {
                        levels.pop();
                    }
                    if let Some(top) = levels.last() {
                        hand.clip(top.clip);
                    }
                    continue;
                }
                Item::PushClip(area, corners) => {
                    let area = area.offset(shift.0, shift.1);
                    let clip = clip.intersect(&area);
                    if alpha > 0 {
                        hand.cut(area, *corners, clip, levels.len() + 1);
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
                                hand.group(group, inside, level);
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
                        hand.item(item, shift, alpha);
                    }
                    continue;
                }
            };
            match next.clip.is_empty() || next.alpha == 0 {
                true => at += end_of(&items[at..]) + 1,
                false => {
                    hand.clip(next.clip);
                    levels.push(next);
                }
            }
        }
    }

    fn wanted<'g>(&self, group: &'g Group, items: &'g [Item], level: Level) -> Option<Wanted<'g>> {
        let on_screen = Matrix::shift(level.shift.0 as f32, level.shift.1 as f32).then(group.matrix);
        let back = on_screen.inverse()?;
        let reach = 2 * group.blur;
        let all = grown(group.area, reach);
        let shown = on_screen.cover(all).intersect(&level.clip);
        if shown.is_empty() {
            return None;
        }
        let keeps = all.area() <= MAX_KEPT && can_be_kept(items);
        let source = match keeps {
            true => all,
            false => aligned(grown(back.cover(shown), reach), all).intersect(&all),
        };
        (!source.is_empty() && source.area() <= MAX_GROUP).then(|| Wanted {
            group,
            items,
            source,
            glyphs: self.sketches.values().map(|s| s.glyphs.len()).sum(),
            keeps,
            on_screen,
            back,
            shown,
        })
    }

    fn group(
        &self,
        target: &mut ImageMut,
        (group, items): (&Group, &[Item]),
        level: Level,
        depth: usize,
        layers: &Layers,
    ) {
        let Some(wanted) = self.wanted(group, items, level) else {
            return;
        };
        let known = match wanted.keeps {
            true => layers.find(&wanted, self.offsets),
            false => None,
        };
        let made;
        let pixels = match known {
            Some(index) => &layers.kept[index].pixels,
            None => {
                let Some(pixels) = self.layer(&wanted, level, depth, None) else {
                    return;
                };
                made = pixels;
                &made
            }
        };
        let alpha = level.alpha * u32::from(group.opacity) / FULL_COVER;
        let clip = target.set_clip(level.clip);
        spread(target, pixels, &wanted, alpha);
        target.set_clip(clip);
    }

    fn layer(&self, wanted: &Wanted, level: Level, depth: usize, layers: Option<&mut Layers>) -> Option<Vec<u32>> {
        let (source, group) = (wanted.source, wanted.group);
        let apart = (level.origin.0 - level.shift.0, level.origin.1 - level.shift.1);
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
        match layers {
            Some(layers) => self.share(&mut layer, wanted.items, inner, depth + 1, layers),
            None => self.run(&mut layer, wanted.items, inner, depth + 1, &Layers::default()),
        }
        if group.blur > 0 {
            smear(&mut pixels, (source.width as usize, source.height as usize), group.blur);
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
                        target.tint_shape(rounded(area, *corners), None, color);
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
                    0 => target.tint_shape(shape, Some(hole), color),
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
                    0 => target.tint_shape(shape, Some(hole), color),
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

trait Hand<'s> {
    fn clip(&mut self, _: Rect) {}
    fn cut(&mut self, _: Rect, _: Radii, _: Rect, _: usize) {}
    fn uncut(&mut self, _: usize) {}
    fn item(&mut self, _: &Item, _: (i32, i32), _: u32) {}
    fn group(&mut self, group: &'s Group, items: &'s [Item], level: Level);
}

struct Finder<'f, 's>(&'f mut Vec<(&'s Group, &'s [Item], Level)>);

impl<'s> Hand<'s> for Finder<'_, 's> {
    fn group(&mut self, group: &'s Group, items: &'s [Item], level: Level) {
        self.0.push((group, items, level));
    }
}

struct Brush<'b, 't> {
    painter: &'b Painter<'b>,
    target: &'b mut ImageMut<'t>,
    layers: &'b Layers,
    depth: usize,
    cuts: Vec<Cut>,
}

impl Hand<'_> for Brush<'_, '_> {
    fn clip(&mut self, area: Rect) {
        self.target.set_clip(area);
    }

    fn cut(&mut self, area: Rect, corners: Radii, clip: Rect, level: usize) {
        self.cuts.extend(Cut::new(self.target, area, corners, clip, level));
    }

    fn uncut(&mut self, level: usize) {
        if let Some(cut) = self.cuts.pop_if(|cut| cut.level == level) {
            cut.restore(self.target);
        }
    }

    fn item(&mut self, item: &Item, shift: (i32, i32), alpha: u32) {
        self.painter.item(self.target, item, shift, alpha);
    }

    fn group(&mut self, group: &Group, items: &[Item], level: Level) {
        self.painter
            .group(self.target, (group, items), level, self.depth, self.layers);
    }
}

fn aligned(area: Rect, all: Rect) -> Rect {
    let (left, top) = ((area.x - all.x).rem_euclid(GRID), (area.y - all.y).rem_euclid(GRID));
    Rect::new(
        area.x - left,
        area.y - top,
        area.width + left as u32,
        area.height + top as u32,
    )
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
        if uniform {
            return target.tint_shape(rounded(area, corners), Some(hole), colors[0]);
        }
        target.fill_shape(rounded(area, corners), Some(hole), |x, y| match (x, y) {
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
    scaled(target, bitmap, area, corners, alpha);
}

fn nearest(at: i32, from: u32, to: u32) -> usize {
    (u64::from(at.max(0) as u32) * u64::from(from) / u64::from(to)) as usize
}

fn scaled(target: &mut ImageMut, bitmap: &Bitmap, area: Rect, corners: Radii, alpha: u32) {
    let clip = area.intersect(&target.clip());
    if clip.is_empty() {
        return;
    }
    let shape = rounded(area, corners);
    let Radii {
        top_left,
        top_right,
        bottom_right,
        bottom_left,
    } = shape.radii;
    let straight =
        area.y + top_left.max(top_right) as i32..area.y + area.height as i32 - bottom_left.max(bottom_right) as i32;
    let (left, width) = (clip.x as usize, clip.width as usize);
    let columns: Vec<usize> = (clip.x..clip.x + clip.width as i32)
        .map(|x| nearest(x - area.x, bitmap.width, area.width))
        .collect();
    let covers_all = bitmap.opaque && alpha == FULL_COVER;
    let mut covers = alloc::vec![0u8; width];
    let mut line_pixels = alloc::vec![0u32; width];
    let mut drawn: Option<(usize, u32)> = None;
    let mut loaded = None;
    for line in clip.y..clip.y + clip.height as i32 {
        let row = nearest(line - area.y, bitmap.height, area.height);
        let start = row * bitmap.width as usize;
        let Some(source) = bitmap.pixels.get(start..start + bitmap.width as usize) else {
            continue;
        };
        let is_whole = straight.contains(&line);
        if let Some((_, above)) = drawn.filter(|(same, _)| covers_all && is_whole && *same == row) {
            target.repeat_row(above, line as u32, left, width);
            continue;
        }
        let out = &mut target.row_mut(line as u32)[left..][..width];
        if covers_all && is_whole {
            for (pixel, column) in out.iter_mut().zip(&columns) {
                *pixel = source[*column];
            }
            drawn = Some((row, line as u32));
            continue;
        }
        if loaded.replace(row) != Some(row) {
            for (pixel, column) in line_pixels.iter_mut().zip(&columns) {
                *pixel = source[*column];
            }
        }
        if is_whole {
            row::blend_faded(out, &line_pixels, alpha);
        } else {
            shape.covers(line, clip.x, &mut covers);
            covers
                .iter_mut()
                .for_each(|c| *c = (u32::from(*c) * alpha / FULL_COVER) as u8);
            row::blend_covered(out, &line_pixels, &covers);
        }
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
    veil.blend.each_row(area, inside, |line, run| {
        let start = line as usize * width + inside.x as usize;
        let row = &mut pixels[start..start + inside.width as usize];
        for (i, pixel) in row.iter_mut().enumerate() {
            *pixel = Color(*pixel).fade(run.at(i).alpha()).0;
        }
    });
}

#[derive(Clone, Copy)]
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
    let place = |column: i32, line: i32| back.apply(column as f32 + 0.5, line as f32 + 0.5);
    let nothing = Sample {
        near: 0,
        far: 0,
        weight: 0,
    };
    let columns: Vec<Sample> = (clip.x..clip.x + clip.width as i32)
        .map(|x| sample(place(x, clip.y).0 - source.x as f32 - 0.5, source.width).unwrap_or(nothing))
        .collect();
    let mut framed = alloc::vec![0u32; width + 2];
    let mut load = |into: &mut [u32], line: usize| {
        let Some(row) = line.checked_sub(1).and_then(|l| pixels.get(l * width..(l + 1) * width)) else {
            return into.fill(0);
        };
        framed[1..=width].copy_from_slice(row);
        for (pixel, column) in into.iter_mut().zip(&columns) {
            *pixel = Color(framed[column.near])
                .mix(Color(framed[column.far]), column.weight)
                .0;
        }
    };
    let mut upper = alloc::vec![0u32; columns.len()];
    let mut lower = upper.clone();
    let mut mixed = upper.clone();
    let mut loaded: Option<usize> = None;
    for line in clip.y..clip.y + clip.height as i32 {
        let Some(row) = sample(place(clip.x, line).1 - source.y as f32 - 0.5, source.height) else {
            continue;
        };
        if loaded != Some(row.near) {
            match loaded.is_some_and(|near| near + 1 == row.near) {
                true => core::mem::swap(&mut upper, &mut lower),
                false => load(&mut upper, row.near),
            }
            load(&mut lower, row.far);
            loaded = Some(row.near);
        }
        row::mix(&mut mixed, &upper, &lower, row.weight);
        let out = &mut target.row_mut(line as u32)[clip.x as usize..][..clip.width as usize];
        row::blend_faded(out, &mixed, alpha);
    }
}

fn spread(target: &mut ImageMut, pixels: &[u32], wanted: &Wanted, alpha: u32) {
    let Wanted {
        source,
        on_screen,
        back,
        shown,
        ..
    } = wanted;
    let source = *source;
    let width = source.width as usize;
    if on_screen.is_shift() {
        let [.., x, y] = on_screen.0;
        let place = source.offset(whole(x), whole(y));
        let clip = place.intersect(&target.clip());
        for line in clip.y..clip.y + clip.height as i32 {
            let start = (line - place.y) as usize * width + (clip.x - place.x) as usize;
            let row = &mut target.row_mut(line as u32)[clip.x as usize..][..clip.width as usize];
            row::blend_faded(row, &pixels[start..start + clip.width as usize], alpha);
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
    let inside =
        |x: f32, y: f32| x >= 0.0 && y >= 0.0 && x < source.width as f32 - 1.0 && y < source.height as f32 - 1.0;
    let near = |x: f32, y: f32| x >= -1.0 && y >= -1.0 && x < source.width as f32 && y < source.height as f32;
    let mut mixed = alloc::vec![0u32; clip.width as usize];
    for line in clip.y..clip.y + clip.height as i32 {
        let (x, y) = back.apply(clip.x as f32 + 0.5, line as f32 + 0.5);
        let (from_x, from_y) = (x - source.x as f32 - 0.5, y - source.y as f32 - 0.5);
        for (i, pixel) in mixed.iter_mut().enumerate() {
            let (x, y) = (from_x + i as f32 * step_x, from_y + i as f32 * step_y);
            *pixel = if inside(x, y) {
                let (column, line) = (x as i32 as usize, y as i32 as usize);
                let (wx, wy) = (((x - column as f32) * 256.0) as i32, ((y - line as f32) * 256.0) as i32);
                let start = line * width + column;
                let (upper, lower) = (&pixels[start..start + 2], &pixels[start + width..start + width + 2]);
                let upper = Color(upper[0]).mix(Color(upper[1]), wx as u32);
                let lower = Color(lower[0]).mix(Color(lower[1]), wx as u32);
                upper.mix(lower, wy as u32).0
            } else if near(x, y) {
                let (left, top) = (floor(x), floor(y));
                let (wx, wy) = (((x - left) * 256.0) as u32, ((y - top) * 256.0) as u32);
                let (column, line) = (left as i32, top as i32);
                let upper = at(column, line).mix(at(column + 1, line), wx);
                let lower = at(column, line + 1).mix(at(column + 1, line + 1), wx);
                upper.mix(lower, wy).0
            } else {
                0
            };
        }
        let row = &mut target.row_mut(line as u32)[clip.x as usize..][..clip.width as usize];
        row::blend_faded(row, &mixed, alpha);
    }
}
