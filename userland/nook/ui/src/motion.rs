use alloc::collections::BTreeMap;
use alloc::vec::Vec;

use hxdraw::{Axis, Color, Rect};

use crate::nodes::PerNode;
use crate::style::{Borders, Fill, Line, Shadow, Style};
use crate::ui::NodeId;

const NS_PER_MS: u64 = 1_000_000;
const FULL: u32 = 256;
const OPAQUE: u32 = 255;

pub fn ease_out(elapsed: u64, span: u64) -> u32 {
    let full = u64::from(FULL);
    let left = full - elapsed.min(span) * full / span.max(1);
    (full - left * left * left / (full * full)) as u32
}

fn mix_fill(from: Fill, to: Fill, weight: u32) -> Fill {
    let ends = |fill: Fill| match fill {
        Fill::None => (Color::TRANSPARENT, Color::TRANSPARENT, None),
        Fill::Solid(c) => (c, c, None),
        Fill::Gradient { from, to, axis } => (from, to, Some(axis)),
    };
    let ((a, b, first), (c, d, second)) = (ends(from), ends(to));
    match second.or(first) {
        None => Fill::Solid(a.mix(c, weight)),
        axis => Fill::Gradient {
            from: a.mix(c, weight),
            to: b.mix(d, weight),
            axis: axis.unwrap_or(Axis::Vertical),
        },
    }
}

fn mix_line(from: Line, to: Line, weight: u32) -> Line {
    Line {
        width: to.width,
        color: match from.width == to.width {
            true => from.color.mix(to.color, weight),
            false => to.color,
        },
    }
}

fn mix_borders(from: &Borders, to: &Borders, weight: u32) -> Borders {
    Borders {
        top: mix_line(from.top, to.top, weight),
        right: mix_line(from.right, to.right, weight),
        bottom: mix_line(from.bottom, to.bottom, weight),
        left: mix_line(from.left, to.left, weight),
    }
}

fn mix_shadows(from: &[Shadow], to: &[Shadow], weight: u32) -> Vec<Shadow> {
    if from == to {
        return to.to_vec();
    }
    let faded = |list: &[Shadow], share: u32| -> Vec<Shadow> {
        list.iter()
            .map(|&s| Shadow {
                color: s.color.fade(share * OPAQUE / FULL),
                ..s
            })
            .collect()
    };
    let mut mixed = faded(from, FULL - weight);
    mixed.extend(faded(to, weight));
    mixed
}

fn looks_alike(a: &Style, b: &Style) -> bool {
    a.color == b.color
        && a.icon_color == b.icon_color
        && a.fill == b.fill
        && a.borders == b.borders
        && a.shadows == b.shadows
}

fn mixed(from: &Style, to: &Style, weight: u32) -> Style {
    let icon = |s: &Style| s.icon_color.unwrap_or(s.color);
    Style {
        color: from.color.mix(to.color, weight),
        icon_color: to
            .icon_color
            .or(from.icon_color)
            .map(|_| icon(from).mix(icon(to), weight)),
        fill: mix_fill(from.fill, to.fill, weight),
        borders: mix_borders(&from.borders, &to.borders, weight),
        shadows: mix_shadows(&from.shadows, &to.shadows, weight),
        ..to.clone()
    }
}

struct Fade {
    from: Style,
    started: u64,
}

struct Glide {
    from: Rect,
    to: Rect,
    started: u64,
}

#[derive(Default)]
pub(crate) struct Motion {
    pub(crate) enabled: bool,
    pub(crate) now: u64,
    settled: PerNode<Style>,
    fades: BTreeMap<NodeId, Fade>,
    glides: BTreeMap<NodeId, Glide>,
}

fn span(style: &Style) -> u64 {
    u64::from(style.transition.millis) * NS_PER_MS
}

impl Motion {
    pub(crate) fn is_running(&self) -> bool {
        !self.fades.is_empty() || !self.glides.is_empty()
    }

    pub(crate) fn forget(&mut self, id: NodeId) {
        self.fades.remove(&id);
        self.glides.remove(&id);
        if let Some(settled) = self.settled.get_mut(id) {
            settled.hidden = true;
        }
    }

    pub(crate) fn retarget(
        &mut self,
        shown: &PerNode<Style>,
        targets: &PerNode<Style>,
        ids: impl Iterator<Item = NodeId>,
    ) {
        if !self.enabled {
            return;
        }
        for id in ids {
            let target = &targets[id];
            let Some((settled, shown)) = self.settled.get(id).zip(shown.get(id)) else {
                continue;
            };
            if looks_alike(settled, target) {
                continue;
            }
            self.fades.remove(&id);
            if target.transition.millis > 0 && !settled.hidden && !target.hidden {
                self.fades.insert(
                    id,
                    Fade {
                        from: shown.clone(),
                        started: self.now,
                    },
                );
            }
        }
        self.settled = targets.clone();
    }

    pub(crate) fn restart(&mut self) {
        self.settled.clear();
        self.fades.clear();
        self.glides.clear();
    }

    pub(crate) fn apply(&mut self, styles: &mut PerNode<Style>) -> Vec<NodeId> {
        let (now, settled) = (self.now, &self.settled);
        let mut touched = Vec::new();
        self.fades.retain(|&id, fade| {
            let (Some(target), Some(style)) = (settled.get(id), styles.get_mut(id)) else {
                return false;
            };
            touched.push(id);
            let elapsed = now.saturating_sub(fade.started);
            let running = elapsed < span(target);
            *style = match running {
                true => mixed(&fade.from, target, ease_out(elapsed, span(target))),
                false => target.clone(),
            };
            running
        });
        touched
    }

    pub(crate) fn glide(&mut self, id: NodeId, from: Rect, to: Rect) {
        if self.enabled && self.glides.get(&id).is_none_or(|g| g.to != to) {
            self.glides.insert(
                id,
                Glide {
                    from,
                    to,
                    started: self.now,
                },
            );
        }
    }

    pub(crate) fn gliding(&mut self, styles: &PerNode<Style>) -> Vec<(NodeId, Rect)> {
        let now = self.now;
        let mut moved = Vec::new();
        self.glides.retain(|&id, glide| {
            let Some(style) = styles.get(id) else {
                return false;
            };
            let elapsed = now.saturating_sub(glide.started);
            let weight = i64::from(ease_out(elapsed, span(style)));
            let between = |a: i64, b: i64| a + (b - a) * weight / i64::from(FULL);
            let (from, to) = (glide.from, glide.to);
            let frame = Rect::new(
                between(from.x.into(), to.x.into()) as i32,
                between(from.y.into(), to.y.into()) as i32,
                between(from.width.into(), to.width.into()) as u32,
                between(from.height.into(), to.height.into()) as u32,
            );
            moved.push((id, frame));
            elapsed < span(style)
        });
        moved
    }
}
