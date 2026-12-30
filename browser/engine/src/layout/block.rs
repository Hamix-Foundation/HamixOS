use super::frame::{FrameId, Laid};
use super::sizing::insets;
use super::{Floats, Layouter};
use crate::css::{Clear, Float, LineHeight, Size, TextAlign};

const PROBE: f32 = 100.0;

#[derive(Clone, Copy, Debug, Default)]
pub struct Margin {
    positive: f32,
    negative: f32,
}

impl Margin {
    fn join(&mut self, value: f32) {
        self.positive = self.positive.max(value);
        self.negative = self.negative.min(value);
    }

    fn merge(&mut self, other: Self) {
        self.join(other.positive);
        self.join(other.negative);
    }

    const fn value(self) -> f32 {
        self.positive + self.negative
    }
}

impl Layouter<'_> {
    fn is_empty_through(&mut self, id: FrameId) -> bool {
        if let Some(known) = self.frame(id).hollow {
            return known;
        }
        let hollow = self.measure_hollow(id);
        self.frame_mut(id).hollow = Some(hollow);
        hollow
    }

    fn measure_hollow(&mut self, id: FrameId) -> bool {
        let frame = self.frame(id);
        if frame.is_independent() || frame.marker.is_some() {
            return false;
        }
        let style = &frame.style;
        let flat = |s: Size| matches!(s, Size::Auto) || matches!(s, Size::Fixed(e) if e.px == 0.0);
        let space = insets(style, PROBE);
        let is_shaped = style.aspect_ratio.is_some() && style.height == Size::Auto;
        if space.along() > 0.0 || is_shaped || !flat(style.height) || !flat(style.min_height) {
            return false;
        }
        if frame.holds_inline {
            return !self.has_inline_content(id);
        }
        let children = frame.children.clone();
        children
            .into_iter()
            .all(|c| self.frame(c).is_out() || self.is_empty_through(c))
    }

    fn opens_top(&self, id: FrameId) -> bool {
        let frame = self.frame(id);
        !frame.is_independent() && insets(&frame.style, PROBE).top == 0.0
    }

    fn top_margin(&mut self, id: FrameId, basis: f32) -> Margin {
        if let Some((_, margin)) = self.frame(id).opening.filter(|o| o.0 == basis) {
            return margin;
        }
        let margin = self.measure_top_margin(id, basis);
        self.frame_mut(id).opening = Some((basis, margin));
        margin
    }

    fn measure_top_margin(&mut self, id: FrameId, basis: f32) -> Margin {
        let mut margin = Margin::default();
        margin.join(self.margin(self.frame(id).style.margin_top, basis));
        if !self.opens_top(id) || self.frame(id).holds_inline {
            return margin;
        }
        for child in self.frame(id).children.clone() {
            if self.frame(child).is_out() {
                continue;
            }
            if self.frame(child).style.clear != Clear::None {
                break;
            }
            margin.merge(self.top_margin(child, basis));
            if !self.is_empty_through(child) {
                break;
            }
            margin.join(self.margin(self.frame(child).style.margin_bottom, basis));
        }
        margin
    }

    pub(super) fn block_width(&mut self, id: FrameId, room: f32) -> f32 {
        let frame = self.frame(id);
        if frame.is_replaced() {
            return self.replaced_size(id, room, None).0;
        }
        let (style, is_table) = (frame.style.clone(), frame.is_table());
        let open = room - self.side_margins(id, room);
        let width = match self.size_width(id, style.width, room) {
            Some(width) if is_table => width.max(self.content_intrinsic(id).0),
            Some(width) => width,
            None if is_table => return self.fit_width(id, open, room),
            None => open.max(insets(&style, room).across()),
        };
        self.clamp_width(id, width, room)
    }

    fn left_of(&self, id: FrameId, width: f32, room: f32, centered: bool) -> f32 {
        let style = &self.frame(id).style;
        let free = room - width;
        let (left, right) = (style.margin_left.of(room), style.margin_right.of(room));
        match (left, right) {
            (None, None) => (free / 2.0).max(0.0),
            (None, Some(right)) => (free - right).max(0.0),
            (Some(left), Some(right)) if centered && free > left + right => (free + left - right) / 2.0,
            (Some(left), _) => left,
        }
    }

    pub(super) fn place_float(&mut self, id: FrameId, (left, y): (f32, f32), width: f32, origin: (f32, f32)) {
        let frame = self.frame(id);
        let style = frame.style.clone();
        let is_left = style.float == Float::Left;
        let outer = (
            frame.width + self.side_margins(id, width),
            frame.height + self.end_margins(id, width),
        );
        let from = origin.0 + left;
        let mut top = origin.1 + y;
        if let Some(bottom) = self.floats().cleared(style.clear) {
            top = top.max(bottom);
        }
        let (fx, fy) = self.floats().find(is_left, top, outer, (from, from + width));
        if let Some(floats) = self.floats.last_mut() {
            floats.add(is_left, (fx, fy), outer);
        }
        let (dx, dy) = (
            self.margin(style.margin_left, width),
            self.margin(style.margin_top, width),
        );
        let frame = self.frame_mut(id);
        frame.x = fx - origin.0 + dx;
        frame.y = fy - origin.1 + dy;
    }

    pub(super) fn inside(
        &mut self,
        id: FrameId,
        width: f32,
        height: Option<f32>,
        basis: Option<f32>,
        origin: (f32, f32),
        in_flow: bool,
    ) -> Margin {
        let frame = self.frame(id);
        let style = frame.style.clone();
        let space = self.own_insets(id, width);
        if frame.is_replaced() {
            let size = self.replaced_size(id, width, basis);
            let frame = self.frame_mut(id);
            (frame.width, frame.height) = (width, height.unwrap_or(size.1));
            return Margin::default();
        }
        let (table, flex, grid, columns) = (frame.is_table(), frame.is_flex(), frame.is_grid(), frame.has_columns());
        let inner = height.map(|h| (h - space.along()).max(0.0));
        let passed_on = basis.filter(|_| frame.node.is_none() && frame.holds_inline);
        let mut after = Margin::default();
        self.frame_mut(id).width = width;
        let content = if table {
            self.table_flow(id, width, inner)
        } else if flex {
            self.flex_flow(id, width, inner)
        } else if grid {
            self.grid_flow(id, width, inner)
        } else if columns {
            self.columns_flow(id, width)
        } else {
            let flows_in = in_flow && height.is_none();
            let (content, margin) = self.flow(id, width, (inner, inner.or(passed_on)), origin, flows_in);
            after = margin;
            content
        };
        let natural = self.rows_height(id).unwrap_or(content) + space.along();
        let from_ratio = style
            .aspect_ratio
            .filter(|_| style.height == Size::Auto)
            .map(|ratio| (width / ratio).max(natural));
        let full = match height {
            Some(height) => height,
            None => {
                let limited = self.clamp_height(id, from_ratio.unwrap_or(natural), width, basis);
                if limited != natural {
                    after = Margin::default();
                }
                if limited > natural + 0.01 && (flex || grid) {
                    let inner = Some(limited - space.along());
                    match flex {
                        true => self.flex_flow(id, width, inner),
                        false => self.grid_flow(id, width, inner),
                    };
                }
                limited
            }
        };
        let frame = self.frame_mut(id);
        frame.height = full;
        frame.content_height = content;
        self.center_control(id, content);
        self.find_baseline(id);
        after
    }

    fn in_flow(
        &mut self,
        id: FrameId,
        width: f32,
        height: Option<f32>,
        basis: Option<f32>,
        origin: (f32, f32),
    ) -> Margin {
        let has_floats = !self.floats().is_empty();
        let asked = self.asked(id, width, height, basis);
        if !has_floats && let Some(known) = self.frame(id).flowed.filter(|f| f.asked == asked) {
            let frame = self.frame_mut(id);
            (frame.width, frame.height) = (width, known.height);
            return known.after;
        }
        let after = self.inside(id, width, height, basis, origin, true);
        let is_repeatable = !has_floats && self.floats().is_empty();
        let frame = self.frame_mut(id);
        frame.flowed = is_repeatable.then_some(Laid {
            asked,
            height: frame.height,
            after,
            is_inherited: false,
        });
        after
    }

    fn rows_height(&self, id: FrameId) -> Option<f32> {
        let frame = self.frame(id);
        let element = self.document.element(frame.node?).filter(|e| e.tag == "textarea")?;
        let rows = element.get("rows").and_then(|v| v.trim().parse().ok()).unwrap_or(2u16);
        Some(f32::from(rows.clamp(1, 1000)) * frame.style.line_height_px())
    }

    pub(super) fn is_control(&self, id: FrameId) -> bool {
        let node = self.frame(id).node;
        node.is_some_and(|n| matches!(self.document.tag(n), "button" | "input" | "select"))
    }

    fn center_control(&mut self, id: FrameId, content: f32) {
        let frame = self.frame(id);
        if !self.is_control(id) || frame.is_flex() || frame.is_grid() {
            return;
        }
        let room = frame.height - self.own_insets(id, frame.width).along() - content;
        let is_button = frame.node.is_some_and(|n| self.document.is(n, "button"));
        let shift = if is_button { room.max(0.0) } else { room } / 2.0;
        if shift.abs() < 0.01 {
            return;
        }
        let atoms = frame.atoms();
        let children = if frame.holds_inline {
            atoms
        } else {
            frame.children.clone()
        };
        for line in &mut self.frame_mut(id).lines {
            line.y += shift;
            line.parts.iter_mut().for_each(|part| {
                part.y += shift;
                if let super::PartKind::Run { baseline, .. } = &mut part.kind {
                    *baseline += shift;
                }
            });
        }
        for child in children {
            self.frame_mut(child).y += shift;
        }
    }

    fn find_baseline(&mut self, id: FrameId) {
        let frame = self.frame(id);
        let is_inline_block = frame.style.display == crate::css::Display::InlineBlock;
        let baseline = match frame.holds_inline {
            true if is_inline_block => frame.lines.last().map(|l| l.y + l.baseline),
            true => frame.lines.first().map(|l| l.y + l.baseline),
            false => {
                let from_child = |c: &FrameId| {
                    let child = self.frame(*c);
                    match child.is_out() {
                        true => None,
                        false => child.baseline.map(|b| b + child.y),
                    }
                };
                match is_inline_block {
                    true => frame.children.iter().rev().find_map(from_child),
                    false => frame.children.iter().find_map(from_child),
                }
            }
        };
        let empty_control = frame.children.is_empty()
            && frame
                .node
                .is_some_and(|n| matches!(self.document.tag(n), "input" | "select" | "textarea"));
        let baseline = baseline.or_else(|| {
            empty_control.then(|| {
                let (ascent, descent) = self.text_metrics(&frame.style);
                frame.height / 2.0 + (ascent - descent) / 2.0
            })
        });
        self.frame_mut(id).baseline = baseline;
    }

    fn flow(
        &mut self,
        id: FrameId,
        width: f32,
        (inner, percent_of): (Option<f32>, Option<f32>),
        origin: (f32, f32),
        in_flow: bool,
    ) -> (f32, Margin) {
        let frame = self.frame(id);
        let style = frame.style.clone();
        let independent = !in_flow || frame.is_independent();
        let own_floats = frame.is_independent() || origin == (0.0, 0.0) && !in_flow;
        let space = self.own_insets(id, width);
        let room = (width - space.across()).max(0.0);
        if frame.holds_inline {
            let mut height = self.inline_flow(id, (space.left, space.top), room, origin, percent_of);
            if own_floats {
                height = height.max(self.floats().bottom() - origin.1 - space.top);
            }
            return (height, Margin::default());
        }
        let centered = style.text_align == TextAlign::LegacyCenter;
        let mut leading = !independent && space.top == 0.0;
        let (legend, children) = (frame.legend, frame.children.clone());
        let mut cursor = space.top;
        let mut pending = Margin::default();
        if let Some(legend) = legend {
            leading = false;
            cursor = self.place_legend(legend, &style, space.left, room, inner);
        }
        for child in children.into_iter().filter(|c| Some(*c) != legend) {
            let child_frame = self.frame(child);
            let child_style = child_frame.style.clone();
            if child_style.is_out_of_flow() {
                let frame = self.frame_mut(child);
                (frame.x, frame.y) = (space.left, cursor + pending.value());
                continue;
            }
            if child_frame.is_floating() {
                self.size_float(child, room, inner);
                let y = cursor + if leading { 0.0 } else { pending.value() };
                self.place_float(child, (space.left, y), room, origin);
                continue;
            }
            let through = self.is_empty_through(child);
            let top = self.top_margin(child, room);
            if !leading {
                pending.merge(top);
            }
            let mut y = cursor + pending.value();
            if let Some(bottom) = self.floats().cleared(child_style.clear) {
                let bottom = bottom - origin.1;
                if bottom > y {
                    y = bottom;
                    leading = false;
                    pending = Margin::default();
                    cursor = y;
                }
            }
            let alone = self.frame(child).is_independent();
            let mut child_width = self.block_width(child, room);
            let mut x = space.left + self.left_of(child, child_width, room, centered);
            if alone && !self.floats().is_empty() {
                let (from, to) = (origin.0 + space.left, origin.0 + space.left + room);
                let shrinks = child_style.width == Size::Auto && !self.frame(child).is_replaced();
                let least = match shrinks {
                    true => self.outer_intrinsic(child).0.min(room),
                    false => child_width + self.side_margins(child, room),
                };
                let (_, found) = self.floats().find(true, origin.1 + y, (least, 1.0), (from, to));
                let (l, r) = self.floats().edges(found, 1.0, from, to);
                if found > origin.1 + y {
                    y = found - origin.1;
                }
                if l > from || r < to {
                    let open = r - l;
                    if shrinks && child_width > open {
                        child_width = self.clamp_width(child, open - self.side_margins(child, room), room);
                    }
                    x = l - origin.0 + self.left_of(child, child_width, open, centered);
                }
            }
            let height = self.own_height(child, child_width, inner);
            let after = match alone {
                true => {
                    self.independent(child, child_width, height, inner);
                    Margin::default()
                }
                false => {
                    let at = (origin.0 + x, origin.1 + y);
                    self.in_flow(child, child_width, height, inner, at)
                }
            };
            let frame = self.frame_mut(child);
            (frame.x, frame.y) = (x, y);
            let child_height = frame.height;
            let bottom = self.margin(child_style.margin_bottom, room);
            if through {
                pending.merge(after);
                pending.join(bottom);
                if leading {
                    pending = Margin::default();
                }
                continue;
            }
            leading = false;
            cursor = y + child_height;
            pending = after;
            pending.join(bottom);
        }
        let closed = independent
            || space.bottom > 0.0
            || inner.is_some()
            || style.min_height != Size::ZERO && style.min_height != Size::Auto;
        let (mut bottom, after) = match closed {
            true => (cursor + pending.value().max(space.top - cursor), Margin::default()),
            false => (cursor, pending),
        };
        if own_floats {
            bottom = bottom.max(self.floats().bottom() - origin.1);
        }
        let mut height = bottom - space.top;
        if self.frame(id).marker.is_some() && height == 0.0 && style.line_height != LineHeight::Px(0.0) {
            height = style.line_height_px();
        }
        (height, after)
    }

    fn place_legend(
        &mut self,
        legend: FrameId,
        around: &crate::css::Style,
        left: f32,
        room: f32,
        inner: Option<f32>,
    ) -> f32 {
        let width = self.fit_width(legend, room, room);
        let height = self.own_height(legend, width, inner);
        self.independent(legend, width, height, inner);
        let frame = self.frame_mut(legend);
        (frame.x, frame.y) = (left, 0.0);
        let border = around.border_widths()[0];
        frame.height.max(border) + around.padding_top.of(room)
    }

    pub(super) fn fresh_flow(&mut self, id: FrameId, width: f32) -> f32 {
        self.floats.push(Floats::default());
        let (height, _) = self.flow(id, width, (None, None), (0.0, 0.0), false);
        self.floats.pop();
        height
    }
}
