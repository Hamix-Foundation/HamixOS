use alloc::collections::BTreeMap;
use alloc::vec::Vec;

use hxdraw::{Image, ImageMut, Rect};
use hxproto::window::{LAYER_BACKGROUND, LAYER_NORMAL, LAYER_PANEL};

use crate::compositor::Surface;
use crate::effects::Effect;

pub struct Act {
    pub surface: u32,
    pub ghost: Option<Surface>,
    pub above: Option<u32>,
    pub effect: Effect,
}

impl Act {
    fn picture<'a>(&'a self, surfaces: &'a BTreeMap<u32, Surface>) -> Option<&'a Surface> {
        self.ghost.as_ref().or_else(|| surfaces.get(&self.surface))
    }

    pub fn bounds(&self, surfaces: &BTreeMap<u32, Surface>) -> Option<Rect> {
        Some(self.effect.bounds(self.picture(surfaces)?.area()))
    }
}

pub struct Scene<'a> {
    pub surfaces: &'a BTreeMap<u32, Surface>,
    pub stack: &'a [u32],
    pub acts: &'a [Act],
    pub clock: u64,
}

const RANK_BACKGROUND: u8 = 0;
const RANK_WINDOW: u8 = 1;
const RANK_DOCK: u8 = 2;
const RANK_FILLING: u8 = 3;
const RANK_PANEL: u8 = 4;
const RANK_OVERLAY: u8 = 5;

fn filling_window(windows: &[u32], surfaces: &BTreeMap<u32, Surface>) -> Option<usize> {
    let surface = |id: &u32| surfaces.get(id);
    let at = windows
        .iter()
        .rposition(|id| surface(id).is_some_and(|s| s.is_filling))?;
    let owner = surface(&windows[at]).map(|s| s.owner);
    let is_kept = windows[at..].iter().all(|id| surface(id).map(|s| s.owner) == owner);
    is_kept.then_some(at)
}

pub fn arranged(stack: Vec<u32>, surfaces: &BTreeMap<u32, Surface>) -> (Vec<u32>, Option<u32>) {
    let layer = |id: &u32| surfaces.get(id).map_or(LAYER_NORMAL, |s| s.layer);
    let windows: Vec<u32> = stack.iter().copied().filter(|id| layer(id) == LAYER_NORMAL).collect();
    let filling = filling_window(&windows, surfaces);
    let raised = filling.map_or(&windows[..0], |at| &windows[at..]);
    let rank = |id: &u32| match layer(id) {
        LAYER_BACKGROUND => RANK_BACKGROUND,
        LAYER_NORMAL if raised.contains(id) => RANK_FILLING,
        LAYER_NORMAL => RANK_WINDOW,
        LAYER_PANEL if surfaces.get(id).is_some_and(|s| s.reserved != (0, 0)) => RANK_DOCK,
        LAYER_PANEL => RANK_PANEL,
        _ => RANK_OVERLAY,
    };
    let mut ordered = stack;
    ordered.sort_by_key(rank);
    (ordered, raised.first().copied())
}

impl Scene<'_> {
    fn draw_surface(&self, target: &mut ImageMut, id: u32, clip: Rect) {
        let Some(surface) = self.surfaces.get(&id) else {
            return;
        };
        let Some(image) = surface.image() else {
            return;
        };
        if let Some(act) = self.acts.iter().find(|act| act.surface == id) {
            return act.effect.draw(target, &image, surface.area(), self.clock);
        }
        let area = surface.area();
        let visible = area.intersect(&clip);
        if !visible.is_empty() {
            target.blend(&image, visible.offset(-area.x, -area.y), visible.x, visible.y);
        }
    }

    fn draw_ghosts(&self, target: &mut ImageMut, is_here: impl Fn(&Act) -> bool) {
        for act in self
            .acts
            .iter()
            .filter(|act| !self.stack.contains(&act.surface) && is_here(act))
        {
            if let Some(surface) = act.picture(self.surfaces)
                && let Some(image) = surface.image()
            {
                act.effect.draw(target, &image, surface.area(), self.clock);
            }
        }
    }

    fn first_seen(&self, clip: Rect) -> Option<usize> {
        self.stack.iter().rposition(|id| {
            self.surfaces
                .get(id)
                .is_some_and(|s| s.is_solid && s.layer == LAYER_BACKGROUND && s.area().intersect(&clip) == clip)
        })
    }

    pub fn draw(&self, target: &mut ImageMut, background: Option<&Image>, clip: Rect) {
        let first = self.first_seen(clip);
        if let (Some(background), None) = (background, first) {
            target.copy(background, clip, clip.x, clip.y);
        }
        for &id in &self.stack[first.unwrap_or(0)..] {
            self.draw_surface(target, id, clip);
            self.draw_ghosts(target, |act| act.above == Some(id));
        }
        self.draw_ghosts(target, |act| act.above.is_none_or(|id| !self.stack.contains(&id)));
    }
}
