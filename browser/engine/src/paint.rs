use std::rc::Rc;

use hxdraw::{Color, Radii, Rect};
use hxweb_scene::{
    Blend, Fill, Group, Item, Layer, MAX_BLUR, Matrix, Scene, Shade, Stop, TextRun, Tile, Veil, sticky_shift,
};

use crate::controls::{self, ControlKind};
use crate::css::{
    BackgroundSize, Backing, Extent, Gradient, GradientForm, Image, LineStyle, ObjectFit, Overflow, PaintBox, Position,
    Reach, Repeat, Rgba, Shadow, Size, Style, Visibility, transform_matrix,
};
use crate::dom::{Document, NodeId};
use crate::layout::{
    Bounds, Fonts, Frame, FrameId, Kind, Line, MARKER_GAP, Marker, PartKind, Point, Replaced, Source, font_style,
    marker_room,
};
use crate::pictures::{PictureKey, PictureSource, Pictures};
use crate::reels::{BAR_EDGE, Reel, bar_of};
use crate::resources::Resources;
use crate::selection::{Caret, Selection, Spot, covered};
use crate::svg::Looks;

const MAX_DASHES: u32 = 2000;
const PAPER: Color = Color(0xffff_ffff);
const MAX_TILES: i32 = 2000;
const CHECK_SIZE: f32 = 13.0;
const POPUP_ROW: f32 = 22.0;
const ACCENT: Rgba = Rgba::new(0x2f, 0x6f, 0xd0, 255);

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Space {
    Clip(Rect, Radii),
    Layer(Layer),
    Moved(Option<Matrix>),
}

#[derive(Clone, Copy, Debug)]
pub struct Hit {
    pub area: Bounds,
    pub node: NodeId,
    pub space: usize,
    pub inert: bool,
}

#[derive(Clone, Copy, Debug)]
pub struct Focus {
    pub node: NodeId,
    pub caret: usize,
    pub anchor: usize,
    pub popup: bool,
}

#[derive(Default)]
pub struct Painted {
    pub scene: Scene,
    pub hits: Vec<Hit>,
    pub spaces: Vec<(usize, Space)>,
    pub caret: Option<Bounds>,
    pub films: Vec<(u32, (u32, u32))>,
    pub spots: Vec<Spot>,
    items: usize,
}

impl Painted {
    pub fn with_room_of(last: &Self) -> Self {
        let mut own = Self::default();
        own.scene.items.reserve(last.items + last.items / SPARE_SHARE);
        own.hits.reserve(last.hits.len() + last.hits.len() / SPARE_SHARE);
        own.spots.reserve(last.spots.len() + last.spots.len() / SPARE_SHARE);
        own
    }
}

const SPARE_SHARE: usize = 16;
const HIGHLIGHT: Color = Color::rgb(0xb3, 0xd4, 0xfc);

fn fitted(style: &Style, fit: ObjectFit, natural: (f32, f32), area: &Bounds) -> Bounds {
    let (across, along) = (area.width / natural.0, area.height / natural.1);
    let scale = match fit {
        ObjectFit::Fill => None,
        ObjectFit::Contain => Some(across.min(along)),
        ObjectFit::Cover => Some(across.max(along)),
        ObjectFit::None => Some(1.0),
        ObjectFit::ScaleDown => Some(across.min(along).min(1.0)),
    };
    let (w, h) = scale.map_or((area.width, area.height), |s| (natural.0 * s, natural.1 * s));
    Bounds {
        x: area.x + style.object_place.0.of(area.width - w),
        y: area.y + style.object_place.1.of(area.height - h),
        width: w,
        height: h,
    }
}

pub struct Canvas<'a> {
    pub document: &'a Document,
    pub frames: &'a [Frame],
    pub fonts: &'a Fonts,
    pub resources: &'a Resources,
    pub pictures: &'a mut Pictures,
    pub focus: Option<Focus>,
    pub root: FrameId,
    looks: &'a Looks,
    selection: Option<(Caret, Caret)>,
    out: Painted,
    space: usize,
    clips: usize,
    fixed: usize,
    extent: f32,
    view_height: f32,
    canvas_source: Option<FrameId>,
}

#[derive(Clone)]
struct Deferred {
    z: i32,
    id: FrameId,
    wrappers: Vec<Space>,
}

fn color(c: Rgba) -> Color {
    let [r, g, b, a] = c.parts();
    Color::rgba(r, g, b, a)
}

fn snapped(b: &Bounds) -> Rect {
    let limit = |v: f32| v.clamp(-1e7, 1e7);
    let (left, top) = (limit(b.x).round(), limit(b.y).round());
    let (right, bottom) = (limit(b.right()).round(), limit(b.bottom()).round());
    Rect::new(
        left as i32,
        top as i32,
        (right - left).max(0.0) as u32,
        (bottom - top).max(0.0) as u32,
    )
}

fn corners(style: &Style, width: f32, height: f32) -> Radii {
    let sides = [
        style.radius_top_left,
        style.radius_top_right,
        style.radius_bottom_right,
        style.radius_bottom_left,
    ];
    if sides.iter().all(|c| *c == Extent::ZERO) {
        return Radii::default();
    }
    let [a, b, c, d] = sides.map(|c| c.of(width.min(height)).max(0.0));
    let shares = [width / (a + b), width / (c + d), height / (b + c), height / (d + a)];
    let share = shares.into_iter().filter(|s| s.is_finite()).fold(1.0, f32::min);
    let [top_left, top_right, bottom_right, bottom_left] = [a, b, c, d].map(|r| (r * share).round() as u32);
    Radii {
        top_left,
        top_right,
        bottom_right,
        bottom_left,
    }
}

fn grown(area: Rect, by: u32) -> Rect {
    let reach = by as i32;
    Rect::new(
        area.x - reach,
        area.y - reach,
        area.width + 2 * by,
        area.height + 2 * by,
    )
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

fn reach_of(items: &[Item]) -> Rect {
    const EVERYWHERE: Rect = Rect::new(-10_000_000, -10_000_000, 20_000_000, 40_000_000);
    let mut clips = vec![EVERYWHERE];
    let mut all = Rect::default();
    let mut at = 0;
    while let Some(item) = items.get(at) {
        at += 1;
        let clip = clips.last().copied().unwrap_or(EVERYWHERE);
        let own = match item {
            Item::Pop => {
                clips.pop();
                continue;
            }
            Item::PushClip(area, _) => {
                clips.push(clip.intersect(area));
                continue;
            }
            Item::PushLayer(Layer::Fixed | Layer::Sticky { .. }) => {
                clips.push(clip);
                continue;
            }
            Item::PushLayer(Layer::Scroller { area, .. } | Layer::Frame { area, .. }) => {
                at += end_of(&items[at..]) + 1;
                *area
            }
            Item::PushGroup(group) => {
                at += end_of(&items[at..]) + 1;
                group.matrix.cover(grown(group.area, 2 * group.blur))
            }
            item => item.bounds().unwrap_or_default(),
        };
        all = all.union(&own.intersect(&clip));
    }
    all
}

pub(crate) fn matrix_of(frame: &Frame) -> Option<Matrix> {
    let style = &frame.style;
    if !style.is_transformed() || matches!(frame.kind, Kind::Inline | Kind::Text(_) | Kind::Break) {
        return None;
    }
    let area = frame.bounds();
    let own = transform_matrix(&style.transform, (area.width, area.height));
    Some(
        Matrix::shift(area.x, area.y)
            .then(own)
            .then(Matrix::shift(-area.x, -area.y)),
    )
}

const fn repeats(repeat: Repeat) -> (bool, bool) {
    (
        matches!(repeat, Repeat::Both | Repeat::X | Repeat::Round | Repeat::Space),
        matches!(repeat, Repeat::Both | Repeat::Y | Repeat::Round | Repeat::Space),
    )
}

impl<'a> Canvas<'a> {
    pub fn new(
        document: &'a Document,
        frames: &'a [Frame],
        fonts: &'a Fonts,
        resources: &'a Resources,
        pictures: &'a mut Pictures,
        focus: Option<Focus>,
        root: FrameId,
        looks: &'a Looks,
        selection: Option<Selection>,
        last: &Painted,
    ) -> Self {
        Self {
            document,
            frames,
            fonts,
            resources,
            pictures,
            focus,
            root,
            looks,
            selection: selection.map(Selection::range),
            out: Painted::with_room_of(last),
            space: 0,
            clips: 0,
            fixed: 0,
            extent: 0.0,
            view_height: 0.0,
            canvas_source: None,
        }
    }

    fn frame(&self, id: FrameId) -> &'a Frame {
        &self.frames[id.0 as usize]
    }

    pub fn run(mut self, width: f32, height: f32) -> Painted {
        self.view_height = height;
        self.out
            .spaces
            .push((0, Space::Clip(Rect::default(), Radii::default())));
        let background = self.canvas_color();
        self.context(self.root);
        if let Some(focus) = self.focus.filter(|f| f.popup) {
            self.popup(focus.node, height);
        }
        let mut out = self.out;
        out.scene.width = width as u32;
        out.scene.height = self.frames[self.root.0 as usize]
            .height
            .max(self.extent)
            .clamp(0.0, 1.6e7)
            .ceil() as u32;
        out.scene.background = background;
        out.items = out.scene.items.len();
        out
    }

    fn canvas_color(&mut self) -> Color {
        let html = self.document.root_element();
        let body = self.document.body();
        for node in [html, body].into_iter().flatten() {
            let found = self.frames.iter().position(|f| f.node == Some(node) && !f.anonymous);
            let Some(index) = found else {
                continue;
            };
            let style = &self.frames[index].style;
            if !style.background_color.is_clear() || !style.background.images.is_empty() {
                if style.background.images.is_empty() {
                    self.canvas_source = Some(FrameId(index as u32));
                }
                let base = color(style.background_color);
                return base.over(PAPER);
            }
        }
        PAPER
    }

    fn push(&mut self, item: Item) {
        if self.clips == 0
            && self.fixed == 0
            && let Some(bounds) = item.bounds()
        {
            self.extent = self.extent.max(bounds.bottom() as f32);
        }
        self.out.scene.items.push(item);
    }

    fn enter(&mut self, space: Space) -> usize {
        let before = self.space;
        self.out.spaces.push((before, space));
        self.space = self.out.spaces.len() - 1;
        match space {
            Space::Clip(area, round) => {
                self.clips += 1;
                self.push(Item::PushClip(area, round));
            }
            Space::Layer(layer) => {
                self.fixed += usize::from(layer == Layer::Fixed);
                self.clips += usize::from(matches!(layer, Layer::Scroller { .. }));
                self.push(Item::PushLayer(layer));
            }
            Space::Moved(_) => self.clips += 1,
        }
        before
    }

    fn leave(&mut self, before: usize) {
        match self.out.spaces[self.space].1 {
            Space::Clip(..) => self.clips -= 1,
            Space::Layer(layer) => {
                self.fixed -= usize::from(layer == Layer::Fixed);
                self.clips -= usize::from(matches!(layer, Layer::Scroller { .. }));
            }
            Space::Moved(_) => {
                self.clips -= 1;
                self.space = before;
                return;
            }
        }
        self.space = before;
        if self.out.scene.items.last().is_some_and(Item::is_push) {
            self.out.scene.items.pop();
        } else {
            self.out.scene.items.push(Item::Pop);
        }
    }

    fn is_root_like(&self, frame: &Frame) -> bool {
        frame.node.is_none() && frame.parent.is_none()
            || frame
                .node
                .is_some_and(|n| Some(n) == self.document.root_element() || Some(n) == self.document.body())
    }

    fn clip_of(&self, id: FrameId) -> Option<Space> {
        let frame = self.frame(id);
        if !frame.is_container() || !frame.style.clips() || self.is_root_like(frame) {
            return None;
        }
        if let Some((area, content)) = frame.scroll_box(self.frames) {
            let node = frame.node?;
            return Some(Space::Layer(Layer::Scroller {
                id: node.0,
                area: snapped(&area),
                content: content.ceil() as u32,
            }));
        }
        let style = &frame.style;
        let [top, right, bottom, left] = style.border_widths();
        let area = Bounds {
            x: frame.place.x + left,
            y: frame.place.y + top,
            width: (frame.width - left - right).max(0.0),
            height: (frame.height - top - bottom).max(0.0),
        };
        let mut area = area;
        if style.overflow_x == Overflow::Visible {
            (area.x, area.width) = (-1e6, 2e6);
        }
        if style.overflow_y == Overflow::Visible {
            (area.y, area.height) = (-1e6, 2e7);
        }
        let clips_both = style.overflow_x != Overflow::Visible && style.overflow_y != Overflow::Visible;
        let round = match clips_both {
            true => corners(style, frame.width, frame.height).shrink(top.min(left).round() as u32),
            false => Radii::default(),
        };
        if round.is_square() && frame.holds_inline && style.height == Size::Auto {
            let (ascent, descent) = self.fonts.metrics(font_style(style), style.font_size);
            area.height += ((ascent + descent - style.line_height_px()) / 2.0).max(0.0);
        }
        Some(Space::Clip(snapped(&area), round))
    }

    fn sticky_of(&self, frame: &Frame) -> Option<Space> {
        let parent = self.frame(frame.parent?);
        let (top, from, up, down) = match (frame.style.top, frame.style.bottom) {
            (Size::Fixed(top), _) => {
                let down = parent.place.y + parent.height - frame.place.y - frame.height;
                (top.px, frame.place.y, 0.0, down)
            }
            (_, Size::Fixed(bottom)) => {
                let from = frame.place.y + frame.height + bottom.px - self.view_height;
                (0.0, from, frame.place.y - parent.place.y, 0.0)
            }
            _ => return None,
        };
        (up.max(down) > 0.5).then_some(Space::Layer(Layer::Sticky {
            top: top.round() as i32,
            from: from.round() as i32,
            least: -(up.max(0.0).round() as i32),
            most: down.max(0.0).round() as i32,
        }))
    }

    fn is_deferred(&self, frame: &Frame) -> bool {
        let style = &frame.style;
        matches!(frame.kind, Kind::Block | Kind::Replaced(_))
            && (style.position != Position::Static || self.is_context(frame))
    }

    fn is_context(&self, frame: &Frame) -> bool {
        let style = &frame.style;
        style.opacity < 1.0
            || style.isolated
            || style.is_transformed()
            || style.blur > 0.0
            || !style.mask.images.is_empty()
            || matches!(style.position, Position::Fixed | Position::Sticky)
            || (style.z_index.is_some() && style.position != Position::Static)
    }

    fn collect(&self, id: FrameId, wrappers: &mut Vec<Space>, holder: usize, out: &mut Vec<Deferred>) {
        let frame = self.frame(id);
        let descend =
            |this: &Self, child: FrameId, wrappers: &mut Vec<Space>, holder: usize, out: &mut Vec<Deferred>| {
                let frame = this.frame(child);
                let style = &frame.style;
                if !this.is_deferred(frame) {
                    let clip = this.clip_of(child);
                    wrappers.extend(clip);
                    this.collect(child, wrappers, holder, out);
                    wrappers.truncate(wrappers.len() - usize::from(clip.is_some()));
                    return;
                }
                let kept = match style.position {
                    Position::Fixed => 0,
                    Position::Absolute => holder,
                    _ => wrappers.len(),
                };
                let cut = wrappers.split_off(kept);
                out.push(Deferred {
                    z: style.z_index.unwrap_or(0),
                    id: child,
                    wrappers: wrappers.clone(),
                });
                if !this.is_context(frame) {
                    let clip = this.clip_of(child);
                    wrappers.extend(clip);
                    let inner = wrappers.len();
                    this.collect(child, wrappers, inner, out);
                    wrappers.truncate(inner - usize::from(clip.is_some()));
                }
                wrappers.extend(cut);
            };
        match frame.holds_inline {
            true => {
                for atom in frame.atoms() {
                    descend(self, atom, wrappers, holder, out);
                }
            }
            false => {
                for child in &frame.children {
                    descend(self, *child, wrappers, holder, out);
                }
            }
        }
    }

    fn veil_of(&self, frame: &Frame) -> Option<Veil> {
        let style = &frame.style;
        let backing = style.mask.layers().next()?;
        let Image::Gradient(gradient) = backing.image else {
            return None;
        };
        let area = frame.bounds();
        let (area, blend) = self.blend(style, gradient, &backing, &area, &area)?;
        Some(Veil { area, blend })
    }

    fn open_group(&mut self, frame: &Frame) -> Option<(usize, Option<usize>)> {
        let style = &frame.style;
        let (matrix, veil) = (matrix_of(frame), self.veil_of(frame));
        let blur = (style.blur.round() as u32).min(MAX_BLUR);
        if style.opacity >= 1.0 && blur == 0 && matrix.is_none() && veil.is_none() {
            return None;
        }
        let before = matrix.map(|m| self.enter(Space::Moved(m.inverse())));
        self.out.scene.items.push(Item::PushGroup(Box::new(Group {
            area: Rect::default(),
            matrix: matrix.unwrap_or(Matrix::IDENTITY),
            opacity: (style.opacity * 255.0).round() as u8,
            blur,
            veil,
        })));
        Some((self.out.scene.items.len() - 1, before))
    }

    fn close_group(&mut self, (index, before): (usize, Option<usize>)) {
        if let Some(before) = before {
            self.leave(before);
        }
        let items = &mut self.out.scene.items;
        let reach = reach_of(&items[index + 1..]);
        let Item::PushGroup(group) = &mut items[index] else {
            return;
        };
        if reach.is_empty() || group.opacity == 0 {
            return items.truncate(index);
        }
        group.area = reach;
        let shown = group.matrix.cover(reach);
        if before.is_some() && self.clips == 0 && self.fixed == 0 {
            self.extent = self.extent.max(shown.bottom() as f32 - 1.0);
        }
        items.push(Item::Pop);
    }

    fn context(&mut self, id: FrameId) {
        let frame = self.frame(id);
        if frame.style.clipped && frame.style.is_out_of_flow() {
            return;
        }
        let outer = match frame.style.position {
            Position::Fixed => Some(self.enter(Space::Layer(Layer::Fixed))),
            Position::Sticky => self.sticky_of(frame).map(|s| self.enter(s)),
            _ => None,
        };
        let group = self.open_group(frame);
        self.decorate(id);
        let clip = self.clip_of(id).map(|c| self.enter(c));
        let mut deferred = Vec::new();
        self.collect(id, &mut Vec::new(), 0, &mut deferred);
        deferred.sort_by_key(|d| d.z);
        let first = deferred.partition_point(|d| d.z < 0);
        let (below, above) = deferred.split_at(first);
        below.iter().for_each(|d| self.deferred(d));
        self.phases(id);
        above.iter().for_each(|d| self.deferred(d));
        if let Some(before) = clip {
            self.leave(before);
        }
        if let Some(group) = group {
            self.close_group(group);
        }
        if let Some(before) = outer {
            self.leave(before);
        }
    }

    fn deferred(&mut self, item: &Deferred) {
        let frame = self.frame(item.id);
        let before: Vec<usize> = item.wrappers.iter().map(|w| self.enter(*w)).collect();
        match self.is_context(frame) {
            true => self.context(item.id),
            false => self.layer(item.id),
        }
        before.into_iter().rev().for_each(|b| self.leave(b));
    }

    fn layer(&mut self, id: FrameId) {
        let frame = self.frame(id);
        if frame.style.clipped && frame.style.is_out_of_flow() {
            return;
        }
        self.decorate(id);
        let clip = self.clip_of(id).map(|c| self.enter(c));
        self.phases(id);
        if let Some(before) = clip {
            self.leave(before);
        }
    }

    fn phases(&mut self, id: FrameId) {
        self.blocks(id);
        self.floats(id);
        self.inlines(id);
    }

    fn is_atomic(&self, frame: &Frame) -> bool {
        frame.is_replaced() || (frame.style.clips() && !self.is_root_like(frame))
    }

    fn blocks(&mut self, id: FrameId) {
        let frame = self.frame(id);
        if frame.holds_inline || frame.is_flex() || frame.is_grid() {
            return;
        }
        for child in &frame.children {
            let child_frame = self.frame(*child);
            if self.is_deferred(child_frame) || child_frame.is_floating() {
                continue;
            }
            match self.is_atomic(child_frame) {
                true => self.layer(*child),
                false => {
                    self.decorate(*child);
                    self.blocks(*child);
                }
            }
        }
    }

    fn floats(&mut self, id: FrameId) {
        let frame = self.frame(id);
        if frame.is_flex() || frame.is_grid() {
            return;
        }
        if frame.holds_inline {
            for atom in frame.atoms() {
                let atom_frame = self.frame(atom);
                if atom_frame.is_floating() && !self.is_deferred(atom_frame) {
                    self.layer(atom);
                }
            }
            return;
        }
        for child in &frame.children {
            let child_frame = self.frame(*child);
            if self.is_deferred(child_frame) {
                continue;
            }
            match child_frame.is_floating() {
                true => self.layer(*child),
                false if self.is_atomic(child_frame) => {}
                false => self.floats(*child),
            }
        }
    }

    fn inlines(&mut self, id: FrameId) {
        let frame = self.frame(id);
        self.marker(id);
        if frame.holds_inline {
            self.lines(id);
            return;
        }
        let is_left = |this: &Self, child: FrameId| {
            let frame = this.frame(child);
            this.is_deferred(frame) || frame.is_floating()
        };
        if frame.is_flex() || frame.is_grid() {
            let mut children = frame.children.clone();
            children.sort_by_key(|c| self.frame(*c).style.order);
            for child in children {
                if !is_left(self, child) {
                    self.layer(child);
                }
            }
            return;
        }
        for child in &frame.children {
            if !is_left(self, *child) && !self.is_atomic(self.frame(*child)) {
                self.inlines(*child);
            }
        }
    }

    fn hit(&mut self, area: Bounds, node: NodeId, style: &Style) {
        if style.visibility == Visibility::Visible {
            self.out.hits.push(Hit {
                area,
                node,
                space: self.space,
                inert: style.inert,
            });
        }
    }

    fn decorate(&mut self, id: FrameId) {
        let frame = self.frame(id);
        let area = frame.bounds();
        if let Some(node) = frame.node {
            self.hit(area, node, &frame.style);
        }
        if frame.style.visibility != Visibility::Visible {
            return;
        }
        if area.width > 0.0 && area.height > 0.0 {
            match frame.legend {
                Some(legend) => self.surface_around(id, &area, legend),
                None => self.surface(id, &area, (true, true)),
            }
        }
        if let Kind::Replaced(replaced) = &frame.kind {
            self.replaced(frame, replaced);
        }
        self.control(frame);
    }

    fn inset(&mut self, style: &Style, shadow: &Shadow, area: &Bounds, round: Radii) {
        let tint = shadow.color.unwrap_or(style.color);
        if tint.is_clear() {
            return;
        }
        let inner = Self::padding_area(style, area);
        let round = round.shrink(style.border_widths()[0] as u32);
        let hole = Bounds {
            x: inner.x + shadow.x + shadow.spread,
            y: inner.y + shadow.y + shadow.spread,
            width: (inner.width - 2.0 * shadow.spread).max(0.0),
            height: (inner.height - 2.0 * shadow.spread).max(0.0),
        };
        let hole_corners = match shadow.spread >= 0.0 {
            true => round.shrink(shadow.spread as u32),
            false => round.grow(-shadow.spread as u32),
        };
        self.push(Item::Inset {
            area: snapped(&inner),
            corners: round,
            blur: (shadow.blur as u32).min(MAX_BLUR),
            color: color(tint),
            hole: snapped(&hole),
            hole_corners,
        });
    }

    fn surface_around(&mut self, id: FrameId, area: &Bounds, legend: FrameId) {
        let title = self.frame(legend).bounds();
        let border = self.frame(id).style.border_widths()[0];
        let drop = ((title.height - border) / 2.0).max(0.0).round();
        let below = Bounds {
            y: area.y + drop,
            height: (area.height - drop).max(0.0),
            ..*area
        };
        let first_item = self.out.scene.items.len();
        self.surface(id, &below, (true, true));
        let gap = snapped(&title);
        self.open_around(first_item, gap);
    }

    fn open_around(&mut self, first_item: usize, gap: Rect) {
        let mut sides = Vec::new();
        for item in self.out.scene.items.iter_mut().skip(first_item) {
            if let Item::Ring {
                area, widths, colors, ..
            } = item
            {
                let thickness = std::mem::take(&mut widths[0]);
                let spans = [(i64::from(area.x), i64::from(gap.x)), (gap.right(), area.right())];
                sides.extend(spans.into_iter().filter(|(from, to)| to > from).map(|(from, to)| {
                    let line = Rect::new(from as i32, area.y, (to - from) as u32, thickness);
                    (line, colors[0])
                }));
            }
        }
        for (area, color) in sides {
            self.push(Item::Box {
                area,
                corners: Radii::default(),
                fill: Fill::Solid(color),
            });
        }
    }

    fn surface(&mut self, id: FrameId, area: &Bounds, (first, last): (bool, bool)) {
        let frame = self.frame(id);
        let style = &frame.style;
        let round = corners(style, area.width, area.height);
        let rect = snapped(area);
        for shadow in style.shadow.iter().rev().filter(|s| !s.inset) {
            let tint = shadow.color.unwrap_or(style.color);
            if tint.is_clear() {
                continue;
            }
            let shape = Bounds {
                x: area.x + shadow.x - shadow.spread,
                y: area.y + shadow.y - shadow.spread,
                width: (area.width + 2.0 * shadow.spread).max(0.0),
                height: (area.height + 2.0 * shadow.spread).max(0.0),
            };
            let shape_corners = match shadow.spread >= 0.0 {
                true => round.grow(shadow.spread as u32),
                false => round.shrink(-shadow.spread as u32),
            };
            self.push(Item::Shadow {
                area: snapped(&shape),
                corners: shape_corners,
                blur: (shadow.blur as u32).min(MAX_BLUR),
                color: color(tint),
                hole: rect,
                hole_corners: round,
            });
        }
        let picture_mask = style.mask.urls().next();
        if let Some(mask) = picture_mask {
            self.mask(style, mask, area);
        }
        let is_surfaced = picture_mask.is_none() && !style.background.clips_text;
        if is_surfaced && !style.background_color.is_clear() && self.canvas_source != Some(id) {
            let (painted, corners) = Self::boxed(style, style.background.color_clip(), area, round);
            self.push(Item::Box {
                area: snapped(&painted),
                corners,
                fill: Fill::Solid(color(style.background_color)),
            });
        }
        if is_surfaced {
            for backing in style.background.layers().rev() {
                self.background(style, &backing, area, round);
            }
        }
        for shadow in style.shadow.iter().rev().filter(|s| s.inset) {
            self.inset(style, shadow, area, round);
        }
        let mut widths = style.border_widths();
        if !first {
            widths[3] = 0.0;
        }
        if !last {
            widths[1] = 0.0;
        }
        if widths.iter().any(|w| *w > 0.0) {
            let shade = |own: Option<Rgba>, kind: LineStyle, dark: bool| {
                let base = own.unwrap_or(style.color);
                match kind {
                    LineStyle::Inset | LineStyle::Groove if dark => Rgba::new(0x76, 0x76, 0x76, 255),
                    LineStyle::Outset | LineStyle::Ridge if !dark => Rgba::new(0xe0, 0xe0, 0xe0, 255),
                    _ => base,
                }
            };
            let colors = [
                shade(style.border_top_color, style.border_top_style, true),
                shade(style.border_right_color, style.border_right_style, false),
                shade(style.border_bottom_color, style.border_bottom_style, false),
                shade(style.border_left_color, style.border_left_style, true),
            ];
            let kinds = [
                style.border_top_style,
                style.border_right_style,
                style.border_bottom_style,
                style.border_left_style,
            ];
            if round == Radii::default() {
                self.broken_sides(rect, &mut widths, colors, kinds);
            }
            self.ring(rect, round, widths, colors);
        }
        let outline = style.outline;
        let is_drawn = !matches!(outline.style, LineStyle::None | LineStyle::Hidden) && outline.width > 0.0;
        if is_drawn {
            let reach = (outline.width + outline.offset).round() as i32;
            let around = match reach >= 0 {
                true => grown(rect, reach as u32),
                false => rect,
            };
            let tint = outline.color.unwrap_or(style.color);
            let round = round.grow(reach.max(0) as u32);
            let mut widths = [outline.width; 4];
            if round == Radii::default() {
                self.broken_sides(around, &mut widths, [tint; 4], [outline.style; 4]);
            }
            self.ring(around, round, widths, [tint; 4]);
        }
    }

    fn broken_sides(&mut self, area: Rect, widths: &mut [f32; 4], colors: [Rgba; 4], kinds: [LineStyle; 4]) {
        for (side, (width, (tint, kind))) in widths.iter_mut().zip(colors.into_iter().zip(kinds)).enumerate() {
            let dashes = match kind {
                LineStyle::Dashed => 3.0,
                LineStyle::Dotted => 1.0,
                _ => continue,
            };
            let thick = width.round() as u32;
            let length = if side % 2 == 0 { area.width } else { area.height };
            let dash = (thick as f32 * dashes) as u32;
            let count = length.saturating_add(dash) / dash.saturating_mul(2).max(1);
            if thick == 0 || tint.is_clear() || !(2..=MAX_DASHES).contains(&count) {
                continue;
            }
            *width = 0.0;
            let round = match kind == LineStyle::Dotted && thick >= 3 {
                true => Radii::all(thick / 2),
                false => Radii::default(),
            };
            let pitch = (length - dash) as f32 / (count - 1) as f32;
            for index in 0..count {
                let along = (index as f32 * pitch).round() as i32;
                let (right, bottom) = (area.right() as i32 - thick as i32, area.bottom() as i32 - thick as i32);
                let shape = match side {
                    0 => Rect::new(area.x + along, area.y, dash, thick),
                    1 => Rect::new(right, area.y + along, thick, dash),
                    2 => Rect::new(area.x + along, bottom, dash, thick),
                    _ => Rect::new(area.x, area.y + along, thick, dash),
                };
                self.push(Item::Box {
                    area: shape,
                    corners: round,
                    fill: Fill::Solid(color(tint)),
                });
            }
        }
    }

    fn ring(&mut self, area: Rect, corners: Radii, widths: [f32; 4], colors: [Rgba; 4]) {
        let visible = widths.iter().zip(&colors).any(|(w, c)| *w > 0.0 && !c.is_clear());
        if visible {
            self.push(Item::Ring {
                area,
                corners,
                widths: widths.map(|w| w.min(4096.0) as u32),
                colors: colors.map(color),
            });
        }
    }

    fn artwork_size(&self, size: BackgroundSize, natural: (f32, f32), area: &Bounds) -> (f32, f32) {
        let ratio = natural.0 / natural.1.max(0.01);
        let (cover, contain) = (
            (area.width / natural.0.max(0.01)).max(area.height / natural.1.max(0.01)),
            (area.width / natural.0.max(0.01)).min(area.height / natural.1.max(0.01)),
        );
        match size {
            BackgroundSize::Auto => natural,
            BackgroundSize::Cover => (natural.0 * cover, natural.1 * cover),
            BackgroundSize::Contain => (natural.0 * contain, natural.1 * contain),
            BackgroundSize::Fixed(w, h) => match (w.of(area.width), h.of(area.height)) {
                (Some(w), Some(h)) => (w, h),
                (Some(w), None) => (w, w / ratio),
                (None, Some(h)) => (h * ratio, h),
                (None, None) => natural,
            },
        }
    }

    fn padding_area(style: &Style, area: &Bounds) -> Bounds {
        let [top, right, bottom, left] = style.border_widths();
        Bounds {
            x: area.x + left,
            y: area.y + top,
            width: (area.width - left - right).max(0.0),
            height: (area.height - top - bottom).max(0.0),
        }
    }

    fn boxed(style: &Style, clip: PaintBox, area: &Bounds, round: Radii) -> (Bounds, Radii) {
        if clip == PaintBox::Border {
            return (*area, round);
        }
        let [top, right, bottom, left] = style.border_widths();
        let less = |radius: u32, a: f32, b: f32| radius.saturating_sub(a.max(b).round() as u32);
        let round = Radii {
            top_left: less(round.top_left, top, left),
            top_right: less(round.top_right, top, right),
            bottom_right: less(round.bottom_right, bottom, right),
            bottom_left: less(round.bottom_left, bottom, left),
        };
        let inner = Self::padding_area(style, area);
        if clip == PaintBox::Padding {
            return (inner, round);
        }
        let padding = [
            style.padding_top,
            style.padding_right,
            style.padding_bottom,
            style.padding_left,
        ];
        let [top, right, bottom, left] = padding.map(|p| p.px);
        let content = Bounds {
            x: inner.x + left,
            y: inner.y + top,
            width: (inner.width - left - right).max(0.0),
            height: (inner.height - top - bottom).max(0.0),
        };
        (content, Radii::default())
    }

    fn mask(&mut self, style: &Style, url: &Rc<str>, area: &Bounds) {
        let url = self.resources.resolve(url);
        let Some(natural) = self.resources.size(&url) else {
            return;
        };
        let Some(backing) = style.mask.layers().next() else {
            return;
        };
        let place = self.backing_place(&backing, natural, area);
        let key = PictureKey {
            source: PictureSource::Url(url),
            width: place.width.round() as u32,
            height: place.height.round() as u32,
            tint: Some(style.background_color),
        };
        if !style.background_color.is_clear() {
            self.clipped_picture(key, &place, area, Radii::default());
        }
    }

    fn backing_place(&self, backing: &Backing, natural: (f32, f32), area: &Bounds) -> Bounds {
        let (width, height) = self.artwork_size(backing.size, natural, area);
        Bounds {
            x: area.x + backing.x.of(area.width - width),
            y: area.y + backing.y.of(area.height - height),
            width,
            height,
        }
    }

    fn clipped_picture(&mut self, key: PictureKey, place: &Bounds, area: &Bounds, corners: Radii) {
        let (width, height) = (key.width, key.height);
        let Some(image) = self.pictures.request(key) else {
            return;
        };
        let (clip, at) = (snapped(area), snapped(place));
        let picture = Item::Picture {
            area: Rect::new(at.x, at.y, width, height),
            corners,
            image,
        };
        let inside = at.intersect(&clip) == at;
        if !inside {
            self.clips += 1;
            self.push(Item::PushClip(clip, Radii::default()));
        }
        self.push(picture);
        if !inside {
            self.push(Item::Pop);
            self.clips -= 1;
        }
    }

    fn stops(style: &Style, gradient: &Gradient, length: f32) -> Vec<Stop> {
        const MAX_STOPS: usize = 64;
        let count = gradient.stops.len();
        let shade = |c: Option<Rgba>| color(c.unwrap_or(style.color));
        let known: Vec<Option<f32>> = gradient
            .stops
            .iter()
            .enumerate()
            .map(|(i, (at, _))| match at {
                Some(at) => Some(at.of(length) / length),
                None if i == 0 => Some(0.0),
                None if i + 1 == count => Some(1.0),
                None => None,
            })
            .collect();
        let mut stops: Vec<Stop> = Vec::with_capacity(count);
        for (i, (_, tint)) in gradient.stops.iter().enumerate().take(MAX_STOPS) {
            let at = known[i].unwrap_or_else(|| {
                let next = (i..count).find(|j| known[*j].is_some()).unwrap_or(count - 1);
                let before = stops.last().map_or(0.0, |s| s.at);
                before + (known[next].unwrap_or(1.0) - before) / (next - i + 1) as f32
            });
            let floor = stops.last().map_or(f32::MIN, |s| s.at);
            stops.push(Stop {
                at: at.max(floor),
                color: shade(*tint),
            });
        }
        let span = stops.last().map_or(0.0, |s| s.at) - stops.first().map_or(0.0, |s| s.at);
        if gradient.repeats && span > 1e-4 {
            let own = stops.clone();
            let first = -(own[0].at / span).ceil();
            stops.clear();
            for turn in 0..MAX_STOPS / own.len() {
                let shift = (first + turn as f32) * span;
                stops.extend(own.iter().map(|s| Stop { at: s.at + shift, ..*s }));
                if stops.last().is_some_and(|s| s.at >= 1.5) {
                    break;
                }
            }
        }
        stops
    }

    fn radii_of(form: (bool, Reach), at: (f32, f32), (width, height): (f32, f32)) -> (f32, f32) {
        let (circle, reach) = form;
        let (near_x, near_y) = (
            at.0.abs().min((width - at.0).abs()),
            at.1.abs().min((height - at.1).abs()),
        );
        let (far_x, far_y) = (
            at.0.abs().max((width - at.0).abs()),
            at.1.abs().max((height - at.1).abs()),
        );
        let corner = |x: f32, y: f32| match circle {
            true => {
                let r = (x * x + y * y).sqrt();
                (r, r)
            }
            false => (x * std::f32::consts::SQRT_2, y * std::f32::consts::SQRT_2),
        };
        match reach {
            Reach::Exact(x, y) => (x.of(width), y.of(height)),
            Reach::ClosestSide if circle => (near_x.min(near_y), near_x.min(near_y)),
            Reach::ClosestSide => (near_x, near_y),
            Reach::FarthestSide if circle => (far_x.max(far_y), far_x.max(far_y)),
            Reach::FarthestSide => (far_x, far_y),
            Reach::ClosestCorner => corner(near_x, near_y),
            Reach::FarthestCorner => corner(far_x, far_y),
        }
    }

    fn blend(
        &self,
        style: &Style,
        gradient: &Gradient,
        backing: &Backing,
        inner: &Bounds,
        outer: &Bounds,
    ) -> Option<(Rect, Blend)> {
        let place = self.backing_place(backing, (inner.width, inner.height), inner);
        let (width, height) = (place.width, place.height);
        if width < 0.5 || height < 0.5 {
            return None;
        }
        let (across, along) = repeats(backing.repeat);
        let mut area = snapped(outer);
        let own = snapped(&place);
        if !across {
            area = area.intersect(&Rect::new(own.x, area.y, own.width, area.height));
        }
        if !along {
            area = area.intersect(&Rect::new(area.x, own.y, area.width, own.height));
        }
        if area.is_empty() {
            return None;
        }
        let at = |(x, y): (Extent, Extent)| (x.of(width), y.of(height));
        let (shade, length) = match gradient.form {
            GradientForm::Linear(angle) => {
                let (sin, cos) = angle.to_radians().sin_cos();
                let length = (width * sin.abs() + height * cos.abs()).max(1.0);
                (Shade::Linear { x: sin, y: -cos }, length)
            }
            GradientForm::Radial {
                circle,
                reach,
                at: from,
            } => {
                let (x, y) = at(from);
                let (wide, tall) = Self::radii_of((circle, reach), (x, y), (width, height));
                let (wide, tall) = (wide.max(0.01), tall.max(0.01));
                let shade = Shade::Radial {
                    x,
                    y,
                    across: wide,
                    along: tall,
                };
                (shade, wide)
            }
            GradientForm::Conic { from, at: centre } => {
                let (x, y) = at(centre);
                let turn = from / 360.0;
                (Shade::Conic { x, y, turn }, 1.0)
            }
        };
        let blend = Blend {
            shade,
            tile: Tile {
                x: place.x - area.x as f32,
                y: place.y - area.y as f32,
                width,
                height,
            },
            repeats: across || along,
            stops: Self::stops(style, gradient, length),
        };
        Some((area, blend))
    }

    fn background(&mut self, style: &Style, backing: &Backing, area: &Bounds, round: Radii) {
        let (inner, _) = Self::boxed(style, backing.origin, area, round);
        let (painted, round) = Self::boxed(style, backing.clip, area, round);
        let area = &painted;
        let url = match backing.image {
            Image::Url(url) => self.resources.resolve(url),
            Image::Gradient(gradient) => {
                if let Some((own, blend)) = self.blend(style, gradient, backing, &inner, area) {
                    let is_whole = own == snapped(area);
                    self.push(Item::Box {
                        area: own,
                        corners: if is_whole { round } else { Radii::default() },
                        fill: Fill::Blend(blend),
                    });
                }
                return;
            }
        };
        let Some(natural) = self.resources.size(&url) else {
            return;
        };
        let place = self.backing_place(backing, natural, &inner);
        let (x, y) = (place.x, place.y);
        let (width, height) = (place.width.round().max(1.0), place.height.round().max(1.0));
        let key = PictureKey {
            source: PictureSource::Url(url),
            width: width as u32,
            height: height as u32,
            tint: None,
        };
        let (across, along) = repeats(backing.repeat);
        let place = Bounds { x, y, width, height };
        if !across && !along {
            let is_covering = place.x <= area.x
                && place.y <= area.y
                && place.right() >= area.right()
                && place.bottom() >= area.bottom();
            let is_exact = snapped(&place) == snapped(area);
            let round = if is_covering && is_exact {
                round
            } else {
                Radii::default()
            };
            return self.clipped_picture(key, &place, area, round);
        }
        let range = |repeat: bool, at: f32, size: f32, from: f32, to: f32| match repeat {
            true => (((from - at) / size).floor() as i32, ((to - at) / size).ceil() as i32),
            false => (0, 1),
        };
        let (x0, x1) = range(across, x, width, area.x, area.right());
        let (y0, y1) = range(along, y, height, area.y, area.bottom());
        let many = (x1 - x0).saturating_mul(y1 - y0);
        let Some(id) = self.pictures.request(key).filter(|_| many <= MAX_TILES) else {
            return;
        };
        self.clips += 1;
        self.push(Item::PushClip(snapped(area), Radii::default()));
        for row in y0..y1 {
            for column in x0..x1 {
                let (tx, ty) = (x + column as f32 * width, y + row as f32 * height);
                self.push(Item::Picture {
                    area: Rect::new(tx.round() as i32, ty.round() as i32, width as u32, height as u32),
                    corners: Radii::default(),
                    image: id,
                });
            }
        }
        self.push(Item::Pop);
        self.clips -= 1;
    }

    fn replaced(&mut self, frame: &Frame, replaced: &Replaced) {
        let style = &frame.style;
        let area = frame.content_box();
        if area.width < 1.0 || area.height < 1.0 {
            return;
        }
        let source = match &replaced.source {
            Source::Image(url) if self.resources.get(url).is_some() => PictureSource::Url(url.clone()),
            Source::Image(_) | Source::Blank => return,
            Source::Window(node) => {
                self.push(Item::PushLayer(Layer::Frame {
                    id: node.0,
                    area: snapped(&area),
                    content: 0,
                }));
                return self.push(Item::Pop);
            }
            Source::Film(node) => return self.film(style, *node, replaced, &area),
            Source::Surface(node) => return self.canvas_surface(style, *node, replaced, &area),
            Source::Svg(node) => PictureSource::Inline {
                node: *node,
                digest: self.pictures.stamp(self.document, self.looks, *node),
            },
        };
        let is_vector = matches!(source, PictureSource::Inline { .. });
        let natural = (
            replaced.width.unwrap_or(area.width).max(1.0),
            replaced.height.unwrap_or(area.height).max(1.0),
        );
        let place = match is_vector {
            true => area,
            false => fitted(style, style.object_fit, natural, &area),
        };
        let rect = snapped(&place);
        let key = PictureKey {
            source,
            width: rect.width,
            height: rect.height,
            tint: None,
        };
        self.clipped_picture(key, &place, &area, corners(style, area.width, area.height));
    }

    fn canvas_surface(&mut self, style: &Style, node: NodeId, replaced: &Replaced, area: &Bounds) {
        if let Some(surface) = self.resources.surfaces.by_node.get(&node) {
            let natural = (replaced.width.unwrap_or(1.0), replaced.height.unwrap_or(1.0));
            let place = snapped(&fitted(style, style.object_fit, natural, area));
            self.moving_picture(style, surface.picture, place, area);
        }
    }

    fn moving_picture(&mut self, style: &Style, image: u32, place: Rect, area: &Bounds) {
        let clip = snapped(area);
        let is_inside = place.intersect(&clip) == place;
        if !is_inside {
            self.clips += 1;
            self.push(Item::PushClip(clip, Radii::default()));
        }
        self.push(Item::Picture {
            area: place,
            corners: corners(style, area.width, area.height),
            image,
        });
        if !is_inside {
            self.push(Item::Pop);
            self.clips -= 1;
        }
    }

    fn film(&mut self, style: &Style, node: NodeId, replaced: &Replaced, area: &Bounds) {
        let reel = self.resources.reels.by_node.get(&node).copied().unwrap_or_default();
        if reel.size.is_some() {
            let natural = (replaced.width.unwrap_or(1.0), replaced.height.unwrap_or(1.0));
            let fit = match style.object_fit {
                ObjectFit::Fill => ObjectFit::Contain,
                other => other,
            };
            let place = snapped(&fitted(style, fit, natural, area));
            self.out.films.push((reel.film, (place.width, place.height)));
            self.moving_picture(style, reel.film, place, area);
        }
        if self.document.attribute(node, "controls").is_some() {
            self.film_bar(&reel, &bar_of(area));
        }
    }

    fn film_bar(&mut self, reel: &Reel, bar: &Bounds) {
        let mut block = |x: f32, y: f32, width: f32, height: f32, shade: Color| {
            let area = Rect::new((bar.x + x) as i32, (bar.y + y) as i32, width as u32, height as u32);
            self.push(Item::Box {
                area,
                corners: Radii::default(),
                fill: Fill::Solid(shade),
            });
        };
        let (white, dim) = (Color::rgba(255, 255, 255, 255), Color::rgba(255, 255, 255, 90));
        block(0.0, 0.0, bar.width, bar.height, Color::rgba(0, 0, 0, 170));
        let middle = (bar.height / 2.0).round();
        match reel.is_playing {
            true => [14.0, 21.0]
                .into_iter()
                .for_each(|x| block(x, middle - 7.0, 4.0, 14.0, white)),
            false => (0..7u8).map(f32::from).for_each(|step| {
                block(14.0 + 2.0 * step, middle - 7.0 + step, 2.0, 14.0 - 2.0 * step, white);
            }),
        }
        let track = (bar.width - 2.0 * BAR_EDGE).max(0.0);
        let share = if reel.length > 0.0 {
            reel.time / reel.length
        } else {
            0.0
        };
        block(BAR_EDGE, middle - 2.0, track, 4.0, dim);
        block(BAR_EDGE, middle - 2.0, track * share.clamp(0.0, 1.0) as f32, 4.0, white);
    }

    fn marker(&mut self, id: FrameId) {
        let frame = self.frame(id);
        let Some(marker) = &frame.marker else {
            return;
        };
        let style = &frame.style;
        if style.visibility != Visibility::Visible {
            return;
        }
        let first = self.first_line(id).unwrap_or(
            frame.place.y
                + style.border_widths()[0]
                + style.padding_top.px
                + self.fonts.ascent(font_style(style), style.font_size),
        );
        let size = style.font_size;
        let inset = style.border_widths()[3] + style.padding_left.px;
        let edge = match style.list_inside {
            true => frame.place.x + inset + marker_room(self.fonts, frame),
            false => frame.place.x + style.padding_left.px,
        };
        let dot = (size * 0.35).round().max(3.0);
        let middle = first - size * 0.36;
        let area = snapped(&Bounds {
            x: edge - MARKER_GAP - dot,
            y: middle - dot / 2.0,
            width: dot,
            height: dot,
        });
        let tint = color(style.color);
        match marker {
            Marker::Disc => self.push(Item::Box {
                area,
                corners: Radii::all(area.width / 2),
                fill: Fill::Solid(tint),
            }),
            Marker::Square => self.push(Item::Box {
                area,
                corners: Radii::default(),
                fill: Fill::Solid(tint),
            }),
            Marker::Circle => self.push(Item::Ring {
                area,
                corners: Radii::all(area.width / 2),
                widths: [1; 4],
                colors: [tint; 4],
            }),
            Marker::Disclosure { is_open } => {
                let side = (size * 0.5).round().max(6.0) as u32;
                let left = snapped(&Bounds {
                    x: edge - MARKER_GAP - side as f32,
                    y: middle - side as f32 / 2.0,
                    width: side as f32,
                    height: side as f32,
                });
                for row in 0..side {
                    let shape = match is_open {
                        true => Rect::new(left.x + (row / 2) as i32, left.y + row as i32, side - row / 2 * 2, 1),
                        false => Rect::new(left.x, left.y + row as i32, (row.min(side - 1 - row) + 1) * 2 - 1, 1),
                    };
                    self.push(Item::Box {
                        area: shape,
                        corners: Radii::default(),
                        fill: Fill::Solid(tint),
                    });
                }
            }
            Marker::Text(text) => {
                let width = self.fonts.width(font_style(style), size, 0.0, text);
                self.text(style, edge - MARKER_GAP + 2.0 - width, first, width, text, style.color);
            }
            Marker::Image(url) => {
                if let Some((w, h)) = self.resources.size(url) {
                    let key = PictureKey {
                        source: PictureSource::Url(url.clone()),
                        width: w.round() as u32,
                        height: h.round() as u32,
                        tint: None,
                    };
                    let place = Bounds {
                        x: edge - MARKER_GAP - w,
                        y: middle - h / 2.0,
                        width: w,
                        height: h,
                    };
                    self.clipped_picture(key, &place, &place, Radii::default());
                }
            }
        }
    }

    fn first_line(&self, id: FrameId) -> Option<f32> {
        let frame = self.frame(id);
        if frame.holds_inline {
            return frame.lines.first().map(|l| frame.inner.y + l.y + l.baseline);
        }
        let mut children = frame.children.iter().filter(|c| !self.frame(**c).is_out());
        children.next().and_then(|c| self.first_line(*c))
    }

    fn text(&mut self, style: &Style, x: f32, baseline: f32, width: f32, text: &str, tint: Rgba) {
        if !(1.0..=500.0).contains(&style.font_size) || text.trim().is_empty() {
            return;
        }
        if tint.is_clear() && style.text_shadow.is_empty() {
            return;
        }
        let face = font_style(style);
        self.fonts.sketch(face, text);
        let run = TextRun {
            x,
            baseline,
            width: width.max(0.0),
            size: style.font_size,
            spacing: style.letter_spacing,
            style: face,
            color: color(tint),
            text: text.into(),
        };
        for shadow in style.text_shadow.iter().rev() {
            let below = Item::Text(TextRun {
                x: x + shadow.x,
                baseline: baseline + shadow.y,
                color: color(shadow.color.unwrap_or(style.color)),
                ..run.clone()
            });
            let blur = (shadow.blur as u32).min(MAX_BLUR);
            if blur == 0 {
                self.push(below);
                continue;
            }
            self.out.scene.items.push(Item::PushGroup(Box::new(Group {
                area: below.bounds().unwrap_or_default(),
                matrix: Matrix::IDENTITY,
                opacity: u8::MAX,
                blur,
                veil: None,
            })));
            self.out.scene.items.push(below);
            self.out.scene.items.push(Item::Pop);
        }
        if !tint.is_clear() {
            self.push(Item::Text(run));
        }
    }

    fn painted_through(&self, owner: FrameId, x: f32) -> Option<Rgba> {
        let mut at = Some(owner);
        while let Some(frame) = at.map(|i| self.frame(i)) {
            if frame.style.background.clips_text {
                let backing = frame.style.background.layers().next();
                let Some(Image::Gradient(gradient)) = backing.map(|b| b.image) else {
                    return Some(frame.style.background_color);
                };
                let area = frame.bounds();
                let part = ((x - area.x) / area.width.max(1.0)).clamp(0.0, 0.999);
                let index = (part * gradient.stops.len() as f32) as usize;
                return gradient.stops.get(index).and_then(|s| s.1);
            }
            at = frame.parent;
        }
        None
    }

    fn element_of(&self, id: FrameId) -> Option<NodeId> {
        let mut at = Some(id);
        while let Some(frame) = at.map(|i| self.frame(i)) {
            if let Some(node) = frame.node.filter(|n| self.document.element(*n).is_some()) {
                return Some(node);
            }
            at = frame.parent;
        }
        None
    }

    fn decorations(&mut self, owner: FrameId, x: f32, baseline: f32, width: f32) {
        let mut at = self.frame(owner).parent;
        let usual = (self.frame(owner).style.font_size / 16.0).round().max(1.0);
        let line = |this: &mut Self, style: &Style, y: f32| {
            let tint = style.decoration_color.unwrap_or(style.color);
            this.push(Item::Box {
                area: snapped(&Bounds {
                    x,
                    y: y.round(),
                    width,
                    height: style.decoration_thickness.map_or(usual, |t| t.round().max(1.0)),
                }),
                corners: Radii::default(),
                fill: Fill::Solid(color(tint)),
            });
        };
        while let Some(frame) = at.map(|i| self.frame(i)) {
            let style = &frame.style;
            if style.underline {
                let offset = style.underline_offset.unwrap_or((style.font_size * 0.12).max(1.0));
                line(self, style, baseline + offset);
            }
            if style.strike {
                line(self, style, baseline - style.font_size * 0.28);
            }
            if frame.is_independent() {
                return;
            }
            at = frame.parent;
        }
    }

    fn caret_slide(&self, id: FrameId) -> f32 {
        let frame = self.frame(id);
        let Some(focus) = self.focus.filter(|f| Some(f.node) == frame.node) else {
            return 0.0;
        };
        if !self.document.is(focus.node, "input") {
            return 0.0;
        }
        let Some(line) = frame.lines.first() else {
            return 0.0;
        };
        let text = frame.text();
        let upto: String = text.chars().take(focus.caret).collect();
        let Some(part) = line.parts.first() else {
            return 0.0;
        };
        let style = &self.frame(part.owner).style;
        let before = self
            .fonts
            .width(font_style(style), style.font_size, style.letter_spacing, &upto);
        let room = frame.width - frame.style.padding_left.px - frame.style.padding_right.px - 4.0;
        (before - room).max(0.0)
    }

    fn lines(&mut self, id: FrameId) {
        let frame = self.frame(id);
        let text = frame.text();
        let slide = self.caret_slide(id);
        for line in &frame.lines {
            for part in line.parts.iter().map(|p| p.moved(frame.inner)) {
                let owner = self.frame(part.owner);
                let bounds = Bounds {
                    x: part.x - slide,
                    y: part.y,
                    width: part.width,
                    height: part.height,
                };
                match part.kind {
                    PartKind::Atom => {
                        if !self.is_deferred(owner) {
                            self.layer(part.owner);
                        }
                    }
                    PartKind::Span { first, last } => {
                        if let Some(node) = owner.node {
                            self.hit(bounds, node, &owner.style);
                        }
                        if owner.style.visibility == Visibility::Visible {
                            self.surface(part.owner, &bounds, (first, last));
                        }
                    }
                    PartKind::Run { start, end, baseline } => {
                        if let Some(node) = self.element_of(part.owner) {
                            self.hit(bounds, node, &owner.style);
                        }
                        if owner.style.visibility == Visibility::Visible {
                            let (from, to) = (start as usize, end as usize);
                            self.out.spots.push(Spot {
                                frame: id,
                                owner: part.owner,
                                start: from,
                                end: to,
                                area: bounds,
                                space: self.space,
                            });
                            self.highlight(id, &owner.style, &bounds, (from, to));
                            let run = &text[start as usize..end as usize];
                            let own = owner.style.color;
                            let middle = bounds.x + part.width / 2.0;
                            let tint = match own.is_clear() {
                                true => self.painted_through(part.owner, middle).unwrap_or(own),
                                false => own,
                            };
                            self.text(&owner.style, bounds.x, baseline, part.width, run, tint);
                            self.decorations(part.owner, bounds.x, baseline, part.width);
                        }
                    }
                }
            }
            self.ellipsis(line, frame.inner);
        }
    }

    fn typed_selection(&self, id: FrameId) -> Option<(Caret, Caret)> {
        let frame = self.frame(id);
        let focus = self
            .focus
            .filter(|f| Some(f.node) == frame.node && f.anchor != f.caret)?;
        let value = controls::value(self.document, focus.node);
        let element = self.document.element(focus.node)?;
        let is_hidden = element.get("type") == Some("password");
        let place = |index: usize| {
            let byte = value.char_indices().nth(index).map_or(value.len(), |(i, _)| i);
            let at = match is_hidden {
                true => index.min(value.chars().count()) * '•'.len_utf8(),
                false => Self::offset_in(&value, byte),
            };
            Caret { frame: id, at }
        };
        let (from, to) = (focus.anchor.min(focus.caret), focus.anchor.max(focus.caret));
        Some((place(from), place(to)))
    }

    fn highlight(&mut self, id: FrameId, style: &Style, bounds: &Bounds, (start, end): (usize, usize)) {
        let Some(range) = self.typed_selection(id).or(self.selection) else {
            return;
        };
        let Some((from, to)) = covered(range, id, start, end) else {
            return;
        };
        let text = self.frame(id).text();
        let width = |upto: usize| {
            let part = text.get(start..upto).unwrap_or("");
            self.fonts
                .width(font_style(style), style.font_size, style.letter_spacing, part)
        };
        let (left, right) = (width(from), width(to));
        let area = Bounds {
            x: bounds.x + left,
            width: right - left,
            ..*bounds
        };
        self.push(Item::Box {
            area: snapped(&area),
            corners: Radii::default(),
            fill: Fill::Solid(HIGHLIGHT),
        });
    }

    fn ellipsis(&mut self, line: &Line, inner: Point) {
        if let Some((owner, x)) = line.ellipsis {
            let style = &self.frame(owner).style;
            let width = self.fonts.width(font_style(style), style.font_size, 0.0, "…");
            self.text(
                style,
                inner.x + x,
                inner.y + line.y + line.baseline,
                width,
                "…",
                style.color,
            );
        }
    }

    fn control(&mut self, frame: &Frame) {
        let Some(node) = frame.node.filter(|_| !frame.anonymous) else {
            return;
        };
        let Some(element) = self.document.element(node) else {
            return;
        };
        let area = frame.bounds();
        let style = &frame.style;
        let accent = style.accent.unwrap_or(ACCENT);
        let styled = !style.background.images.is_empty();
        match controls::kind_of(element) {
            Some(ControlKind::Check | ControlKind::Radio)
                if controls::is_checked(element) && !styled && !style.bare =>
            {
                let round = controls::kind_of(element) == Some(ControlKind::Radio);
                let rect = snapped(&area);
                let corner = if round { rect.width / 2 } else { 2 };
                self.push(Item::Box {
                    area: rect,
                    corners: Radii::all(corner),
                    fill: Fill::Solid(color(accent)),
                });
                if round {
                    let inner = Rect::new(
                        rect.x + rect.width as i32 / 3,
                        rect.y + rect.height as i32 / 3,
                        rect.width - 2 * (rect.width / 3),
                        rect.height - 2 * (rect.height / 3),
                    );
                    self.push(Item::Box {
                        area: inner,
                        corners: Radii::all(inner.width / 2),
                        fill: Fill::Solid(PAPER),
                    });
                } else {
                    let mark = Style {
                        font_size: area.height.min(24.0) * 0.95,
                        font_weight: 700,
                        ..Style::initial()
                    };
                    let size = mark.font_size;
                    let step = (size / CHECK_SIZE).max(1.0);
                    for i in 0..8 {
                        let (dx, dy) = match i {
                            0..3 => (i as f32, i as f32),
                            _ => (i as f32, 4.0 - i as f32),
                        };
                        let spot = Bounds {
                            x: area.x + (2.5 + dx) * step,
                            y: area.y + (6.0 + dy) * step,
                            width: step,
                            height: 2.0 * step,
                        };
                        self.push(Item::Box {
                            area: snapped(&spot),
                            corners: Radii::default(),
                            fill: Fill::Solid(PAPER),
                        });
                    }
                }
            }
            Some(ControlKind::Select) if !styled && !style.bare => {
                let (x, y) = (area.right() - 14.0, area.y + area.height / 2.0 - 2.0);
                for row in 0..4 {
                    self.push(Item::Box {
                        area: snapped(&Bounds {
                            x: x + row as f32,
                            y: y + row as f32,
                            width: 8.0 - 2.0 * row as f32,
                            height: 1.0,
                        }),
                        corners: Radii::default(),
                        fill: Fill::Solid(color(style.color)),
                    });
                }
            }
            Some(ControlKind::Text | ControlKind::Area) => self.caret(frame, node),
            Some(ControlKind::Other) if !style.bare => match element.get("type") {
                Some(kind) if kind.eq_ignore_ascii_case("range") => {
                    let share = controls::slider_share(element, &controls::value(self.document, node));
                    self.slider(&area, share, accent);
                }
                Some(kind) if kind.eq_ignore_ascii_case("color") => {
                    let chosen = controls::value(self.document, node);
                    let tint = crate::css::color_from_text(chosen.trim()).unwrap_or(Rgba::new(0, 0, 0, 255));
                    self.push(Item::Box {
                        area: snapped(&frame.content_box()),
                        corners: Radii::default(),
                        fill: Fill::Solid(color(tint)),
                    });
                }
                _ => {}
            },
            None if matches!(element.tag.as_str(), "progress" | "meter") => {
                let number = |name: &str| element.get(name).and_then(|v| v.parse::<f32>().ok());
                let most = number("max").unwrap_or(1.0).max(1e-6);
                let part = (number("value").unwrap_or(0.0) / most).clamp(0.0, 1.0);
                let done = Bounds {
                    width: area.width * part,
                    ..area
                };
                self.push(Item::Box {
                    area: snapped(&done),
                    corners: Radii::default(),
                    fill: Fill::Solid(color(accent)),
                });
            }
            _ => {}
        }
    }

    fn slider(&mut self, area: &Bounds, share: f32, accent: Rgba) {
        let knob = area.height.min(area.width).min(16.0);
        let reach = area.width - knob;
        let track = |width: f32| Bounds {
            x: area.x,
            y: area.y + area.height / 2.0 - 2.0,
            width,
            height: 4.0,
        };
        let handle = Bounds {
            x: area.x + reach * share,
            y: area.y + (area.height - knob) / 2.0,
            width: knob,
            height: knob,
        };
        let shapes = [
            (track(area.width), Rgba::new(0xd0, 0xd0, 0xd4, 255)),
            (track(reach * share + knob / 2.0), accent),
            (handle, accent),
        ];
        for (shape, tint) in shapes {
            let shape = snapped(&shape);
            self.push(Item::Box {
                area: shape,
                corners: Radii::all(shape.height / 2),
                fill: Fill::Solid(color(tint)),
            });
        }
    }

    fn caret(&mut self, frame: &Frame, node: NodeId) {
        let Some(focus) = self.focus.filter(|f| f.node == node) else {
            return;
        };
        let element = self.document.element(node);
        let value = controls::value(self.document, node);
        let style = &frame.style;
        let (ascent, descent) = self.fonts.metrics(font_style(style), style.font_size);
        let border = style.border_widths();
        let is_input = element.is_some_and(|e| e.tag == "input");
        let mut x = frame.place.x + border[3] + style.padding_left.px;
        let mut top = match is_input {
            true => frame.place.y + (frame.height - ascent - descent) / 2.0,
            false => frame.place.y + border[0] + style.padding_top.px,
        };
        if !value.is_empty() {
            let index = value.char_indices().nth(focus.caret).map_or(value.len(), |(i, _)| i);
            let hidden = element.and_then(|e| e.get("type")) == Some("password");
            let shown = if hidden { focus.caret * '•'.len_utf8() } else { index };
            let line = match is_input {
                true => frame.placed_lines().next(),
                false => Self::line_at(frame, &value, index).map(|l| l.moved(frame.inner)),
            };
            if let Some(line) = line {
                let slide = self.caret_slide_of(frame);
                top = line.y + line.baseline - ascent;
                let limit = match is_input {
                    true => shown,
                    false => Self::offset_in(&value, index),
                };
                for part in &line.parts {
                    if let PartKind::Run { start, end, .. } = part.kind
                        && (start as usize) <= limit
                    {
                        let end = (end as usize).min(limit);
                        let own = &self.frame(part.owner).style;
                        let before = frame.text().get(start as usize..end).unwrap_or("");
                        x = part.x - slide
                            + self
                                .fonts
                                .width(font_style(own), own.font_size, own.letter_spacing, before);
                    }
                }
            }
        }
        let caret = Bounds {
            x: x.min(frame.place.x + frame.width - border[1] - 1.0),
            y: top,
            width: 1.0,
            height: ascent + descent,
        };
        self.out.caret = Some(caret);
        self.push(Item::Box {
            area: snapped(&caret),
            corners: Radii::default(),
            fill: Fill::Solid(color(style.color)),
        });
    }

    fn caret_slide_of(&self, frame: &Frame) -> f32 {
        let index = self.frames.iter().position(|f| std::ptr::eq(f, frame));
        index.map_or(0.0, |i| self.caret_slide(FrameId(i as u32)))
    }

    fn offset_in(value: &str, index: usize) -> usize {
        let newlines = value[..index].matches('\n').count();
        index - newlines
    }

    fn line_at<'f>(frame: &'f Frame, value: &str, index: usize) -> Option<&'f Line> {
        let offset = Self::offset_in(value, index);
        let newlines = value[..index].matches('\n').count();
        let mut breaks = 0;
        let mut found = frame.lines.first();
        for line in &frame.lines {
            let start = line.parts.iter().find_map(|p| match p.kind {
                PartKind::Run { start, .. } => Some(start as usize),
                _ => None,
            });
            if start.is_none_or(|s| s <= offset) && breaks <= newlines {
                found = Some(line);
            }
            let end = line.parts.iter().rev().find_map(|p| match p.kind {
                PartKind::Run { end, .. } => Some(end as usize),
                _ => None,
            });
            let consumed = end.map_or(0, |e| e + breaks);
            if end.is_none() || value.as_bytes().get(consumed) == Some(&b'\n') {
                breaks += 1;
            }
        }
        found
    }

    fn popup(&mut self, select: NodeId, viewport: f32) {
        let Some(frame) = self.frames.iter().find(|f| f.node == Some(select) && !f.anonymous) else {
            return;
        };
        let options = controls::options(self.document, select);
        let chosen = controls::selected_option(self.document, select);
        let style = Style {
            font_size: frame.style.font_size.max(12.0),
            ..Style::initial()
        };
        let face = font_style(&style);
        let labels: Vec<String> = options.iter().map(|o| controls::label(self.document, *o)).collect();
        let widest = labels
            .iter()
            .map(|l| self.fonts.width(face, style.font_size, 0.0, l))
            .fold(0.0, f32::max);
        let height = POPUP_ROW * labels.len() as f32 + 2.0;
        let limit = (viewport * 0.6).max(POPUP_ROW * 4.0);
        let outer = Bounds {
            x: frame.place.x,
            y: frame.place.y + frame.height,
            width: (widest + 24.0).max(frame.width),
            height: height.min(limit),
        };
        let rect = snapped(&outer);
        self.push(Item::Shadow {
            area: rect,
            corners: Radii::default(),
            blur: 8,
            color: Color::rgba(0, 0, 0, 90),
            hole: rect,
            hole_corners: Radii::default(),
        });
        self.push(Item::Box {
            area: rect,
            corners: Radii::default(),
            fill: Fill::Solid(PAPER),
        });
        let before = self.enter(Space::Layer(Layer::Scroller {
            id: u32::MAX,
            area: rect,
            content: height as u32,
        }));
        for (i, (option, label)) in options.iter().zip(&labels).enumerate() {
            let row = Bounds {
                x: outer.x + 1.0,
                y: outer.y + 1.0 + POPUP_ROW * i as f32,
                width: outer.width - 2.0,
                height: POPUP_ROW,
            };
            let picked = chosen == Some(*option);
            if picked {
                self.push(Item::Box {
                    area: snapped(&row),
                    corners: Radii::default(),
                    fill: Fill::Solid(color(ACCENT)),
                });
            }
            let tint = if picked { Rgba::WHITE } else { Rgba::BLACK };
            let width = self.fonts.width(face, style.font_size, 0.0, label);
            self.text(&style, row.x + 8.0, row.y + 15.5, width, label, tint);
            self.hit(row, *option, &style);
        }
        self.leave(before);
        self.ring(rect, Radii::default(), [1.0; 4], [Rgba::new(0x80, 0x80, 0x80, 255); 4]);
    }
}

impl Painted {
    pub fn to_space(
        &self,
        space: usize,
        (x, y): (f32, f32),
        top: i32,
        offsets: &dyn Fn(u32) -> i32,
    ) -> Option<(f32, f32)> {
        if space == 0 {
            return Some((x, y + top as f32));
        }
        let (parent, kind) = self.spaces[space];
        let (px, py) = self.to_space(parent, (x, y), top, offsets)?;
        match kind {
            Space::Clip(area, _) => area.contains(px as i32, py as i32).then_some((px, py)),
            Space::Moved(back) => back.map(|m| m.apply(px, py)),
            Space::Layer(Layer::Fixed) => Some((x, y)),
            Space::Layer(Layer::Sticky {
                top: stick,
                from,
                least,
                most,
            }) => {
                let shift = sticky_shift(top, stick, from, (least, most));
                Some((px, py - shift as f32))
            }
            Space::Layer(Layer::Scroller { id, area, content } | Layer::Frame { id, area, content }) => {
                let limit = content.saturating_sub(area.height) as i32;
                let inside = area.contains(px as i32, py as i32);
                inside.then(|| (px, py + offsets(id).clamp(0, limit) as f32))
            }
        }
    }

    pub fn nearest(&self, x: f32, y: f32, top: i32, offsets: &dyn Fn(u32) -> i32) -> Option<(Spot, f32)> {
        let mut known: Vec<Option<Option<(f32, f32)>>> = vec![None; self.spaces.len()];
        let outside = |at: f32, low: f32, high: f32| (low - at).max(at - high).max(0.0);
        let placed = self.spots.iter().filter_map(|spot| {
            let place = *known[spot.space].get_or_insert_with(|| self.to_space(spot.space, (x, y), top, offsets));
            let (px, py) = place?;
            let across = outside(px, spot.area.x, spot.area.right());
            let along = outside(py, spot.area.y, spot.area.bottom());
            Some(((along, across), *spot, px))
        });
        let best = placed.min_by(|a, b| a.0.0.total_cmp(&b.0.0).then(a.0.1.total_cmp(&b.0.1)));
        best.map(|(_, spot, px)| (spot, px))
    }

    pub fn find(&self, x: f32, y: f32, top: i32, offsets: &dyn Fn(u32) -> i32) -> Option<(NodeId, f32, f32)> {
        self.stack_at(x, y, top, offsets).next()
    }

    pub fn stack_at<'a>(
        &'a self,
        x: f32,
        y: f32,
        top: i32,
        offsets: &'a dyn Fn(u32) -> i32,
    ) -> impl Iterator<Item = (NodeId, f32, f32)> + 'a {
        let mut known: Vec<Option<Option<(f32, f32)>>> = vec![None; self.spaces.len()];
        self.hits.iter().rev().filter_map(move |hit| {
            let place = *known[hit.space].get_or_insert_with(|| self.to_space(hit.space, (x, y), top, offsets));
            let (px, py) = place?;
            (!hit.inert && hit.area.contains(px, py)).then_some((hit.node, px, py))
        })
    }
}
