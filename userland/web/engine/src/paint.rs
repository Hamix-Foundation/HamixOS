use std::rc::Rc;

use hxdraw::{Color, Rect};
use nook_scene::{Fill, Item, Layer, Scene, Stop, TextRun};

use crate::controls::{self, ControlKind};
use crate::css::{
    BackgroundSize, Extent, Gradient, Image, LineStyle, ObjectFit, Overflow, Position, Repeat, Rgba, Size, Style,
    Visibility,
};
use crate::dom::{Document, NodeId};
use crate::html::outer_html;
use crate::layout::{Bounds, Fonts, Frame, FrameId, Kind, Line, Marker, PartKind, Replaced, Source, font_style};
use crate::pictures::{PictureKey, PictureSource, Pictures};
use crate::resources::Resources;

const PAPER: Color = Color(0xffff_ffff);
const MAX_TILES: i32 = 2000;
const MARKER_GAP: f32 = 7.0;
const CHECK_SIZE: f32 = 13.0;
const POPUP_ROW: f32 = 22.0;
const ACCENT: Rgba = Rgba::new(0x2f, 0x6f, 0xd0, 255);

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Space {
    Clip(Rect),
    Layer(Layer),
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
    pub popup: bool,
}

#[derive(Default)]
pub struct Painted {
    pub scene: Scene,
    pub hits: Vec<Hit>,
    pub spaces: Vec<(usize, Space)>,
    pub caret: Option<Bounds>,
}

pub struct Canvas<'a> {
    pub document: &'a Document,
    pub frames: &'a [Frame],
    pub fonts: &'a Fonts,
    pub resources: &'a Resources,
    pub pictures: &'a mut Pictures,
    pub focus: Option<Focus>,
    pub root: FrameId,
    out: Painted,
    space: usize,
    clips: usize,
    fixed: usize,
    extent: f32,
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

fn digest(text: &str) -> u64 {
    text.bytes().fold(0xcbf2_9ce4_8422_2325, |h, b| {
        (h ^ u64::from(b)).wrapping_mul(0x100_0000_01b3)
    })
}

fn radius(style: &Style, width: f32, height: f32) -> u32 {
    let corners = [
        style.radius_top_left,
        style.radius_top_right,
        style.radius_bottom_right,
        style.radius_bottom_left,
    ];
    let least = corners.iter().map(|c: &Extent| c.of(width)).fold(f32::MAX, f32::min);
    least.min(width / 2.0).min(height / 2.0).max(0.0).round() as u32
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
    ) -> Self {
        Self {
            document,
            frames,
            fonts,
            resources,
            pictures,
            focus,
            root,
            out: Painted::default(),
            space: 0,
            clips: 0,
            fixed: 0,
            extent: 0.0,
            canvas_source: None,
        }
    }

    fn frame(&self, id: FrameId) -> &'a Frame {
        &self.frames[id.0 as usize]
    }

    pub fn run(mut self, width: f32, height: f32) -> Painted {
        self.out.spaces.push((0, Space::Clip(Rect::default())));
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
            if !style.background_color.is_clear() || !style.background_image.is_empty() {
                if style.background_image.is_empty() {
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
            Space::Clip(area) => {
                self.clips += 1;
                self.push(Item::PushClip(area));
            }
            Space::Layer(layer) => {
                self.fixed += usize::from(layer == Layer::Fixed);
                self.clips += usize::from(matches!(layer, Layer::Scroller { .. }));
                self.push(Item::PushLayer(layer));
            }
        }
        before
    }

    fn leave(&mut self, before: usize) {
        match self.out.spaces[self.space].1 {
            Space::Clip(_) => self.clips -= 1,
            Space::Layer(layer) => {
                self.fixed -= usize::from(layer == Layer::Fixed);
                self.clips -= usize::from(matches!(layer, Layer::Scroller { .. }));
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
        let style = &frame.style;
        let [top, right, bottom, left] = style.border_widths();
        let area = Bounds {
            x: frame.place.x + left,
            y: frame.place.y + top,
            width: (frame.width - left - right).max(0.0),
            height: (frame.height - top - bottom).max(0.0),
        };
        let content = frame.content_height + style.padding_top.px + style.padding_bottom.px;
        if style.scrolls() && content > area.height + 1.0 && area.height > 0.0 {
            let node = frame.node?;
            return Some(Space::Layer(Layer::Scroller {
                id: node.0,
                area: snapped(&area),
                content: content.ceil() as u32,
            }));
        }
        let mut area = area;
        if style.overflow_x == Overflow::Visible {
            (area.x, area.width) = (-1e6, 2e6);
        }
        if style.overflow_y == Overflow::Visible {
            (area.y, area.height) = (-1e6, 2e7);
        }
        if frame.holds_inline && style.height == Size::Auto {
            let (ascent, descent) = {
                let face = self.fonts.face(font_style(style));
                (face.ascent(style.font_size), face.descent(style.font_size))
            };
            area.height += ((ascent + descent - style.line_height_px()) / 2.0).max(0.0);
        }
        Some(Space::Clip(snapped(&area)))
    }

    fn sticky_of(&self, frame: &Frame) -> Option<Space> {
        let Size::Fixed(top) = frame.style.top else {
            return None;
        };
        let parent = self.frame(frame.parent?);
        let limit = parent.place.y + parent.height - frame.place.y - frame.height;
        (limit > 0.5).then_some(Space::Layer(Layer::Sticky {
            top: top.px.round() as i32,
            from: frame.place.y.round() as i32,
            limit: limit.round() as i32,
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
            || style.translate_x != Extent::ZERO
            || style.translate_y != Extent::ZERO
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

    fn context(&mut self, id: FrameId) {
        let frame = self.frame(id);
        let opacity = frame.style.opacity;
        if opacity <= 0.0 || (frame.style.clipped && frame.style.is_out_of_flow()) {
            return;
        }
        if opacity < 1.0 {
            self.out
                .scene
                .items
                .push(Item::PushOpacity((opacity * 255.0).round() as u8));
        }
        let outer = match frame.style.position {
            Position::Fixed => Some(self.enter(Space::Layer(Layer::Fixed))),
            Position::Sticky => self.sticky_of(frame).map(|s| self.enter(s)),
            _ => None,
        };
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
        if let Some(before) = outer {
            self.leave(before);
        }
        if opacity < 1.0 {
            self.out.scene.items.push(Item::Pop);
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
        let items = frame.is_flex() || frame.is_grid();
        let mut children: Vec<FrameId> = frame.children.clone();
        if items {
            children.sort_by_key(|c| self.frame(*c).style.order);
        }
        for child in children {
            let child_frame = self.frame(child);
            if self.is_deferred(child_frame) || child_frame.is_floating() {
                continue;
            }
            match items {
                true => self.layer(child),
                false if self.is_atomic(child_frame) => {}
                false => self.inlines(child),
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
            self.surface(id, &area, (true, true));
        }
        if let Kind::Replaced(replaced) = &frame.kind {
            self.replaced(frame, replaced);
        }
        self.control(frame);
    }

    fn surface(&mut self, id: FrameId, area: &Bounds, (first, last): (bool, bool)) {
        let frame = self.frame(id);
        let style = &frame.style;
        let corner = radius(style, area.width, area.height);
        let rect = snapped(area);
        for shadow in style.shadow.iter().rev() {
            let tint = shadow.color.unwrap_or(style.color);
            if tint.is_clear() {
                continue;
            }
            if shadow.inset {
                if shadow.blur == 0.0 && shadow.spread > 0.0 {
                    self.ring(rect, corner, [shadow.spread; 4], [tint; 4]);
                }
                continue;
            }
            let grown = Bounds {
                x: area.x + shadow.x - shadow.spread,
                y: area.y + shadow.y - shadow.spread,
                width: (area.width + 2.0 * shadow.spread).max(0.0),
                height: (area.height + 2.0 * shadow.spread).max(0.0),
            };
            let radius = corner + shadow.spread.max(0.0) as u32;
            self.push(Item::Shadow {
                area: snapped(&grown),
                radius,
                blur: shadow.blur.min(200.0) as u32,
                color: color(tint),
                hole: rect,
            });
        }
        let masked = style.mask_image.is_some();
        if let Some(mask) = &style.mask_image {
            self.mask(style, mask, area);
        }
        if !masked && !style.background_color.is_clear() && self.canvas_source != Some(id) {
            self.push(Item::Box {
                area: rect,
                radius: corner,
                fill: Fill::Solid(color(style.background_color)),
            });
        }
        if !masked {
            for image in style.background_image.iter().rev() {
                self.background(style, image, area, corner);
            }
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
            self.ring(rect, corner, widths, colors);
        }
    }

    fn ring(&mut self, area: Rect, radius: u32, widths: [f32; 4], colors: [Rgba; 4]) {
        let visible = widths.iter().zip(&colors).any(|(w, c)| *w > 0.0 && !c.is_clear());
        if visible {
            self.push(Item::Ring {
                area,
                radius,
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

    fn mask(&mut self, style: &Style, url: &Rc<str>, area: &Bounds) {
        let url = self.resources.resolve(url);
        let Some(natural) = self.resources.size(&url) else {
            return;
        };
        let (w, h) = self.artwork_size(style.mask_size, natural, area);
        let place = Bounds {
            x: area.x + style.mask_position_x.px + (area.width - w) * style.mask_position_x.percent / 100.0,
            y: area.y + style.mask_position_y.px + (area.height - h) * style.mask_position_y.percent / 100.0,
            width: w,
            height: h,
        };
        let key = PictureKey {
            source: PictureSource::Url(url),
            width: w.round() as u32,
            height: h.round() as u32,
            tint: Some(style.background_color),
        };
        if !style.background_color.is_clear() {
            self.clipped_picture(key, &place, area, 0);
        }
    }

    fn clipped_picture(&mut self, key: PictureKey, place: &Bounds, area: &Bounds, radius: u32) {
        let (width, height) = (key.width, key.height);
        let Some(image) = self.pictures.request(key) else {
            return;
        };
        let (clip, at) = (snapped(area), snapped(place));
        let picture = Item::Picture {
            area: Rect::new(at.x, at.y, width, height),
            radius,
            image,
        };
        let inside = at.intersect(&clip) == at;
        if !inside {
            self.clips += 1;
            self.push(Item::PushClip(clip));
        }
        self.push(picture);
        if !inside {
            self.push(Item::Pop);
            self.clips -= 1;
        }
    }

    fn gradient(&mut self, style: &Style, gradient: &Gradient, area: Rect, radius: u32) {
        let (sin, cos) = gradient.angle.to_radians().sin_cos();
        let length = (area.width as f32 * sin.abs() + area.height as f32 * cos.abs()).max(1.0);
        let shade = |c: Option<Rgba>| color(c.unwrap_or(style.color));
        let count = gradient.stops.len();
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
        for (i, (_, tint)) in gradient.stops.iter().enumerate().take(64) {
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
        let fill = match gradient.radial {
            true => Fill::Solid(shade(gradient.stops[count - 1].1)),
            false => Fill::Linear { x: sin, y: -cos, stops },
        };
        self.push(Item::Box { area, radius, fill });
    }

    fn background(&mut self, style: &Style, image: &Image, area: &Bounds, corner: u32) {
        let inner = Self::padding_area(style, area);
        let url = match image {
            Image::Url(url) => self.resources.resolve(url),
            Image::Gradient(gradient) => {
                let (w, h) = self.artwork_size(style.background_size, (inner.width, inner.height), &inner);
                let place = Bounds {
                    x: inner.x
                        + style.background_position_x.px
                        + (inner.width - w) * style.background_position_x.percent / 100.0,
                    y: inner.y
                        + style.background_position_y.px
                        + (inner.height - h) * style.background_position_y.percent / 100.0,
                    width: w,
                    height: h,
                };
                return self.gradient(style, gradient, snapped(&place), corner);
            }
        };
        let Some(natural) = self.resources.size(&url) else {
            return;
        };
        let (w, h) = self.artwork_size(style.background_size, natural, &inner);
        let (width, height) = (w.round().max(1.0), h.round().max(1.0));
        let x =
            inner.x + style.background_position_x.px + (inner.width - w) * style.background_position_x.percent / 100.0;
        let y =
            inner.y + style.background_position_y.px + (inner.height - h) * style.background_position_y.percent / 100.0;
        let key = PictureKey {
            source: PictureSource::Url(url),
            width: width as u32,
            height: height as u32,
            tint: None,
        };
        let repeats = style.background_repeat;
        let (across, along) = (
            matches!(repeats, Repeat::Both | Repeat::X | Repeat::Round | Repeat::Space),
            matches!(repeats, Repeat::Both | Repeat::Y | Repeat::Round | Repeat::Space),
        );
        let place = Bounds { x, y, width, height };
        if !across && !along {
            return self.clipped_picture(key, &place, area, 0);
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
        self.push(Item::PushClip(snapped(area)));
        for row in y0..y1 {
            for column in x0..x1 {
                let (tx, ty) = (x + column as f32 * width, y + row as f32 * height);
                self.push(Item::Picture {
                    area: Rect::new(tx.round() as i32, ty.round() as i32, width as u32, height as u32),
                    radius: 0,
                    image: id,
                });
            }
        }
        self.push(Item::Pop);
        self.clips -= 1;
    }

    fn replaced(&mut self, frame: &Frame, replaced: &Replaced) {
        let style = &frame.style;
        let outer = frame.bounds();
        let border = style.border_widths();
        let area = Bounds {
            x: outer.x + border[3] + style.padding_left.px,
            y: outer.y + border[0] + style.padding_top.px,
            width: (outer.width - border[1] - border[3] - style.padding_left.px - style.padding_right.px).max(0.0),
            height: (outer.height - border[0] - border[2] - style.padding_top.px - style.padding_bottom.px).max(0.0),
        };
        if area.width < 1.0 || area.height < 1.0 {
            return;
        }
        let source = match &replaced.source {
            Source::Image(url) if self.resources.get(url).is_some() => PictureSource::Url(url.clone()),
            Source::Image(_) | Source::Blank => return,
            Source::Svg(node) => PictureSource::Inline {
                node: *node,
                digest: digest(&outer_html(self.document, *node)),
                color: style.color,
                fill: style.fill,
            },
        };
        let is_vector = matches!(source, PictureSource::Inline { .. });
        let natural = (
            replaced.width.unwrap_or(area.width).max(1.0),
            replaced.height.unwrap_or(area.height).max(1.0),
        );
        let (across, along) = (area.width / natural.0, area.height / natural.1);
        let scale = match style.object_fit {
            _ if is_vector => None,
            ObjectFit::Fill => None,
            ObjectFit::Contain => Some(across.min(along)),
            ObjectFit::Cover => Some(across.max(along)),
            ObjectFit::None => Some(1.0),
            ObjectFit::ScaleDown => Some(across.min(along).min(1.0)),
        };
        let (w, h) = scale.map_or((area.width, area.height), |s| (natural.0 * s, natural.1 * s));
        let place = Bounds {
            x: area.x + (area.width - w) / 2.0,
            y: area.y + (area.height - h) / 2.0,
            width: w,
            height: h,
        };
        let rect = snapped(&place);
        let key = PictureKey {
            source,
            width: rect.width,
            height: rect.height,
            tint: None,
        };
        self.clipped_picture(key, &place, &area, radius(style, area.width, area.height));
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
                + self.fonts.face(font_style(style)).ascent(style.font_size),
        );
        let size = style.font_size;
        let edge = match style.list_inside {
            true => frame.place.x + size,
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
                radius: area.width / 2,
                fill: Fill::Solid(tint),
            }),
            Marker::Square => self.push(Item::Box {
                area,
                radius: 0,
                fill: Fill::Solid(tint),
            }),
            Marker::Circle => self.push(Item::Ring {
                area,
                radius: area.width / 2,
                widths: [1; 4],
                colors: [tint; 4],
            }),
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
                    self.clipped_picture(key, &place, &place, 0);
                }
            }
        }
    }

    fn first_line(&self, id: FrameId) -> Option<f32> {
        let frame = self.frame(id);
        if frame.holds_inline {
            return frame.lines.first().map(|l| l.y + l.baseline);
        }
        let mut children = frame.children.iter().filter(|c| !self.frame(**c).is_out());
        children.next().and_then(|c| self.first_line(*c))
    }

    fn text(&mut self, style: &Style, x: f32, baseline: f32, width: f32, text: &str, tint: Rgba) {
        if tint.is_clear() || !(1.0..=500.0).contains(&style.font_size) || text.trim().is_empty() {
            return;
        }
        self.push(Item::Text(TextRun {
            x,
            baseline,
            width: width.max(0.0),
            size: style.font_size,
            spacing: style.letter_spacing,
            style: font_style(style),
            color: color(tint),
            text: text.into(),
        }));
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
        let thickness = (self.frame(owner).style.font_size / 16.0).round().max(1.0);
        let line = |this: &mut Self, style: &Style, y: f32| {
            let tint = style.decoration_color.unwrap_or(style.color);
            this.push(Item::Box {
                area: snapped(&Bounds {
                    x,
                    y: y.round(),
                    width,
                    height: thickness,
                }),
                radius: 0,
                fill: Fill::Solid(color(tint)),
            });
        };
        while let Some(frame) = at.map(|i| self.frame(i)) {
            let style = &frame.style;
            if style.underline {
                line(self, style, baseline + (style.font_size * 0.12).max(1.0));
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
            for part in &line.parts {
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
                            let run = &text[start as usize..end as usize];
                            self.text(&owner.style, bounds.x, baseline, part.width, run, owner.style.color);
                            self.decorations(part.owner, bounds.x, baseline, part.width);
                        }
                    }
                }
            }
            self.ellipsis(line);
        }
    }

    fn ellipsis(&mut self, line: &Line) {
        if let Some((owner, x)) = line.ellipsis {
            let style = &self.frame(owner).style;
            let width = self.fonts.width(font_style(style), style.font_size, 0.0, "…");
            self.text(style, x, line.y + line.baseline, width, "…", style.color);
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
        let styled = !style.background_image.is_empty();
        match controls::kind_of(element) {
            Some(ControlKind::Check | ControlKind::Radio)
                if controls::is_checked(element) && !styled && !style.bare =>
            {
                let round = controls::kind_of(element) == Some(ControlKind::Radio);
                let rect = snapped(&area);
                let corner = if round { rect.width / 2 } else { 2 };
                self.push(Item::Box {
                    area: rect,
                    radius: corner,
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
                        radius: inner.width / 2,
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
                            radius: 0,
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
                        radius: 0,
                        fill: Fill::Solid(color(style.color)),
                    });
                }
            }
            Some(ControlKind::Text | ControlKind::Area) => self.caret(frame, node),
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
                    radius: 0,
                    fill: Fill::Solid(color(accent)),
                });
            }
            _ => {}
        }
        let shows_focus = matches!(
            controls::kind_of(element),
            Some(ControlKind::Text | ControlKind::Area | ControlKind::Select)
        );
        if shows_focus && self.focus.is_some_and(|f| f.node == node) && !style.border_widths().iter().all(|w| *w == 0.0)
        {
            self.ring(
                snapped(&area),
                radius(style, area.width, area.height),
                [1.0; 4],
                [accent; 4],
            );
        }
    }

    fn caret(&mut self, frame: &Frame, node: NodeId) {
        let Some(focus) = self.focus.filter(|f| f.node == node) else {
            return;
        };
        let element = self.document.element(node);
        let value = controls::value(self.document, node);
        let style = &frame.style;
        let (ascent, descent) = {
            let face = self.fonts.face(font_style(style));
            (face.ascent(style.font_size), face.descent(style.font_size))
        };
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
                true => frame.lines.first(),
                false => Self::line_at(frame, &value, index),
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
            radius: 0,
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
            radius: 0,
            blur: 8,
            color: Color::rgba(0, 0, 0, 90),
            hole: rect,
        });
        self.push(Item::Box {
            area: rect,
            radius: 0,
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
                    radius: 0,
                    fill: Fill::Solid(color(ACCENT)),
                });
            }
            let tint = if picked { Rgba::WHITE } else { Rgba::BLACK };
            let width = self.fonts.width(face, style.font_size, 0.0, label);
            self.text(&style, row.x + 8.0, row.y + 15.5, width, label, tint);
            self.hit(row, *option, &style);
        }
        self.leave(before);
        self.ring(rect, 0, [1.0; 4], [Rgba::new(0x80, 0x80, 0x80, 255); 4]);
    }
}

impl Painted {
    fn to_space(&self, space: usize, (x, y): (f32, f32), top: i32, offsets: &dyn Fn(u32) -> i32) -> Option<(f32, f32)> {
        if space == 0 {
            return Some((x, y + top as f32));
        }
        let (parent, kind) = self.spaces[space];
        let (px, py) = self.to_space(parent, (x, y), top, offsets)?;
        match kind {
            Space::Clip(area) => area.contains(px as i32, py as i32).then_some((px, py)),
            Space::Layer(Layer::Fixed) => Some((x, y)),
            Space::Layer(Layer::Sticky {
                top: stick,
                from,
                limit,
            }) => {
                let shift = (top + stick - from).clamp(0, limit);
                Some((px, py - shift as f32))
            }
            Space::Layer(Layer::Scroller { id, area, content }) => {
                let limit = content.saturating_sub(area.height) as i32;
                let inside = area.contains(px as i32, py as i32);
                inside.then(|| (px, py + offsets(id).clamp(0, limit) as f32))
            }
        }
    }

    pub fn find(&self, x: f32, y: f32, top: i32, offsets: &dyn Fn(u32) -> i32) -> Option<(NodeId, f32, f32)> {
        let mut known: Vec<Option<Option<(f32, f32)>>> = vec![None; self.spaces.len()];
        for hit in self.hits.iter().rev() {
            let place = *known[hit.space].get_or_insert_with(|| self.to_space(hit.space, (x, y), top, offsets));
            if let Some((px, py)) = place
                && !hit.inert
                && hit.area.contains(px, py)
            {
                return Some((hit.node, px, py));
            }
        }
        None
    }
}
