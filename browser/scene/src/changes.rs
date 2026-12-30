use alloc::vec::Vec;

use hxdraw::{Damage, Rect};

use crate::item::{Item, Layer, Matrix, Scene};
use crate::paint::{Offsets, View, grown, sticky_shift};

#[derive(Clone, Copy)]
struct Level {
    clip: Rect,
    matrix: Matrix,
    origin: (i32, i32),
    forced: bool,
}

fn is_balanced(items: &[Item]) -> bool {
    let mut depth = 0usize;
    for item in items {
        depth = match (item, depth) {
            (Item::Pop, 0) => return false,
            (Item::Pop, _) => depth - 1,
            (push, _) if push.is_push() => depth + 1,
            _ => depth,
        };
    }
    depth == 0
}

fn differing(old: &[Item], new: &[Item]) -> Option<(Vec<bool>, Vec<bool>)> {
    let nesting = |i: &Item| (i.is_push(), matches!(i, Item::Pop));
    if old.len() == new.len() && old.iter().zip(new).all(|(a, b)| nesting(a) == nesting(b)) {
        let changed: Vec<bool> = old.iter().zip(new).map(|(a, b)| a != b).collect();
        return Some((changed.clone(), changed));
    }
    let shorter = old.len().min(new.len());
    let before = old.iter().zip(new).take_while(|(a, b)| a == b).count();
    let after = old.iter().rev().zip(new.iter().rev());
    let after = after.take(shorter - before).take_while(|(a, b)| a == b).count();
    if !is_balanced(&old[before..old.len() - after]) || !is_balanced(&new[before..new.len() - after]) {
        return None;
    }
    let marked = |count: usize| (0..count).map(|i| i >= before && i < count - after).collect();
    Some((marked(old.len()), marked(new.len())))
}

pub fn still_places(scene: &Scene, view: View, offsets: &Offsets) -> Damage {
    let is_still = |i: &Item| matches!(i, Item::PushLayer(Layer::Fixed | Layer::Sticky { .. }));
    let still: Vec<bool> = scene.items.iter().map(is_still).collect();
    let mut out = Damage::new();
    if still.contains(&true) {
        mark(scene, &still, view, offsets, &mut out);
    }
    out
}

fn mark(scene: &Scene, changed: &[bool], view: View, offsets: &Offsets, out: &mut Damage) {
    let window = view.area;
    let shift = Matrix::shift(window.x as f32, (window.y - view.scroll) as f32);
    let mut levels = alloc::vec![Level {
        clip: window,
        matrix: shift,
        origin: (window.x, window.y),
        forced: false,
    }];
    let mut add = |level: &Level, area: Rect| {
        let area = level.matrix.cover(area).intersect(&level.clip);
        if !area.is_empty() {
            out.add(area);
        }
    };
    for (item, is_changed) in scene.items.iter().zip(changed) {
        let Some(top) = levels.last().copied() else {
            return;
        };
        let forced = top.forced || *is_changed;
        let [.., dx, dy] = top.matrix.0;
        let (dx, dy) = (dx as i32, dy as i32);
        let scrolled = |id: &u32, area: &Rect, content: &u32| {
            let limit = content.saturating_sub(area.height) as i32;
            offsets.get(id).map_or(0, |o| (*o).clamp(0, limit))
        };
        let next = match item {
            Item::Pop => {
                if levels.len() > 1 {
                    levels.pop();
                }
                continue;
            }
            Item::PushClip(area, _) => Level {
                clip: top.clip.intersect(&top.matrix.cover(*area)),
                forced,
                ..top
            },
            Item::PushLayer(Layer::Fixed) => Level {
                clip: window,
                matrix: Matrix::shift(top.origin.0 as f32, top.origin.1 as f32),
                forced,
                ..top
            },
            Item::PushLayer(Layer::Sticky {
                top: edge,
                from,
                least,
                most,
            }) => {
                let by = sticky_shift(top.origin.1 - dy, *edge, *from, (*least, *most));
                Level {
                    matrix: top.matrix.then(Matrix::shift(0.0, by as f32)),
                    forced,
                    ..top
                }
            }
            Item::PushLayer(Layer::Scroller { id, area, content }) => Level {
                clip: top.clip.intersect(&top.matrix.cover(*area)),
                matrix: top.matrix.then(Matrix::shift(0.0, -scrolled(id, area, content) as f32)),
                forced,
                ..top
            },
            Item::PushLayer(Layer::Frame { id, area, content }) => {
                let place = area.offset(dx, dy);
                Level {
                    clip: top.clip.intersect(&place),
                    matrix: Matrix::shift(place.x as f32, (place.y - scrolled(id, area, content)) as f32),
                    origin: (place.x, place.y),
                    forced,
                }
            }
            Item::PushGroup(group) => {
                let matrix = top.matrix.then(group.matrix);
                let next = Level { matrix, forced, ..top };
                if forced {
                    add(&next, grown(group.area, 2 * group.blur));
                }
                next
            }
            drawn => {
                if forced {
                    add(&top, drawn.bounds().unwrap_or_default());
                }
                continue;
            }
        };
        levels.push(next);
    }
}

pub fn picture_places(scene: &Scene, pictures: &[u32], view: View, offsets: &Offsets) -> Damage {
    let mut changed = alloc::vec![false; scene.items.len()];
    let mut blurred = Vec::new();
    for (at, item) in scene.items.iter().enumerate() {
        match item {
            Item::Pop => drop(blurred.pop()),
            Item::PushGroup(group) => blurred.push((group.blur > 0).then_some(at)),
            push if push.is_push() => blurred.push(None),
            Item::Picture { image, .. } if pictures.contains(image) => {
                let outermost = blurred.iter().flatten().next().copied();
                changed[outermost.unwrap_or(at)] = true;
            }
            _ => {}
        }
    }
    let mut out = Damage::new();
    mark(scene, &changed, view, offsets, &mut out);
    out
}

pub fn changes(old: &Scene, new: &Scene, view: View, offsets: &Offsets) -> Option<Damage> {
    let is_same = (old.width, old.height, old.background) == (new.width, new.height, new.background);
    if !is_same {
        return None;
    }
    let (gone, come) = differing(&old.items, &new.items)?;
    let mut out = Damage::new();
    mark(old, &gone, view, offsets, &mut out);
    mark(new, &come, view, offsets, &mut out);
    Some(out)
}
