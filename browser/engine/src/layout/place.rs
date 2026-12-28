use super::Layouter;
use super::flex::distribute;
use super::frame::{Bounds, FrameId, Point};
use super::inline::PartKind;
use crate::css::{Align, Display, FlexDirection, Position, Size};

impl Layouter<'_> {
    fn containing(&self, holder: FrameId, root: FrameId, fixed: bool) -> Bounds {
        if fixed || holder == root {
            return Bounds {
                x: 0.0,
                y: 0.0,
                width: self.viewport.0,
                height: self.viewport.1,
            };
        }
        let frame = self.frame(holder);
        let [top, right, bottom, left] = frame.style.border_widths();
        Bounds {
            x: frame.place.x + left,
            y: frame.place.y + top,
            width: (frame.width - left - right).max(0.0),
            height: (frame.height - top - bottom).max(0.0),
        }
    }

    fn flex_offset(&self, id: FrameId) -> (f32, f32) {
        let frame = self.frame(id);
        let Some(parent) = frame.parent.filter(|p| self.frame(*p).is_flex()) else {
            return (0.0, 0.0);
        };
        let holder = &self.frame(parent).style;
        let insets = self.own_insets(parent, self.frame(parent).width);
        let room = (
            self.frame(parent).width - insets.across() - frame.width,
            self.frame(parent).height - insets.along() - frame.height,
        );
        let align = match frame.style.align_self {
            Align::Auto => holder.align_items,
            own => own,
        };
        let column = matches!(
            holder.flex_direction,
            FlexDirection::Column | FlexDirection::ColumnReverse
        );
        let along = |free: f32| distribute(holder.justify_content, free, 1).0;
        let across = |free: f32| match align {
            Align::Center => free / 2.0,
            Align::End | Align::FlexEnd | Align::SelfEnd => free,
            _ => 0.0,
        };
        match column {
            true => (across(room.0), along(room.1)),
            false => (along(room.0), across(room.1)),
        }
    }

    fn place_absolute(&mut self, id: FrameId, origin: Point, holder: FrameId, root: FrameId) {
        let style = self.frame(id).style.clone();
        let fixed = style.position == Position::Fixed;
        let area = self.containing(holder, root, fixed);
        let area = match &self.frame(holder).grid {
            Some(lines) if !fixed && holder != root => {
                let holder = self.frame(holder);
                let padded = (
                    area.x - holder.place.x,
                    area.y - holder.place.y,
                    area.width,
                    area.height,
                );
                let (x, y, width, height) = lines.area(&style, padded);
                Bounds {
                    x: holder.place.x + x,
                    y: holder.place.y + y,
                    width,
                    height,
                }
            }
            _ => area,
        };
        let (w, h) = (area.width, area.height);
        let (left, right) = (style.left.of(w), style.right.of(w));
        let (top, bottom) = (style.top.of(h), style.bottom.of(h));
        let still = {
            let frame = self.frame(id);
            Point {
                x: origin.x + frame.x,
                y: origin.y + frame.y,
            }
        };
        self.frame_mut(id).padding_basis = Some(w);
        let margins = self.side_margins(id, w);
        let (is_replaced, is_table) = (self.frame(id).is_replaced(), self.frame(id).is_table());
        let width = match (self.size_width(id, style.width, w), left, right) {
            _ if is_replaced => self.replaced_size(id, w, Some(h)).0,
            (Some(width), ..) => self.clamp_width(id, width, w),
            (None, Some(left), Some(right)) if !is_table => {
                self.clamp_width(id, (w - left - right - margins).max(0.0), w)
            }
            _ => {
                let from = left.or(right).unwrap_or((still.x - area.x).max(0.0));
                self.fit_width(id, (w - from - margins).max(0.0), w)
            }
        };
        let ends = self.end_margins(id, w);
        let height = match (self.own_height(id, width, Some(h)), top, bottom) {
            _ if is_replaced => Some(self.replaced_size(id, w, Some(h)).1),
            (Some(height), ..) => Some(height),
            (None, Some(top), Some(bottom)) if style.height == Size::Auto => {
                let height = (h - top - bottom - ends).max(0.0);
                Some(self.clamp_height(id, height, width, Some(h)))
            }
            _ => None,
        };
        self.lay(id, width, height, Some(h));
        let tall = self.frame(id).height;
        let (margin_left, margin_top) = (self.margin(style.margin_left, w), self.margin(style.margin_top, w));
        let centers = |a: Size, b: Size| a == Size::Auto && b == Size::Auto;
        let aligned = self.flex_offset(id);
        let x = match (left, right) {
            (Some(left), Some(right)) if centers(style.margin_left, style.margin_right) => {
                area.x + left + ((w - left - right - width) / 2.0).max(0.0)
            }
            (Some(left), _) => area.x + left + margin_left,
            (None, Some(right)) => area.right() - right - width - self.margin(style.margin_right, w),
            _ => still.x + aligned.0 + margin_left,
        };
        let y = match (top, bottom) {
            (Some(top), Some(bottom)) if centers(style.margin_top, style.margin_bottom) => {
                area.y + top + ((h - top - bottom - tall) / 2.0).max(0.0)
            }
            (Some(top), _) => area.y + top + margin_top,
            (None, Some(bottom)) => area.bottom() - bottom - tall - self.margin(style.margin_bottom, w),
            _ => still.y + aligned.1 + margin_top,
        };
        let frame = self.frame_mut(id);
        (frame.x, frame.y) = (x - origin.x, y - origin.y);
    }

    pub(super) fn place(&mut self, id: FrameId, origin: Point, holder: FrameId) {
        self.place_within(id, origin, holder, FrameId(0));
    }

    fn place_within(&mut self, id: FrameId, origin: Point, holder: FrameId, root: FrameId) {
        if self.frame(id).style.is_out_of_flow() {
            self.place_absolute(id, origin, holder, root);
        }
        let frame = self.frame(id);
        let style = frame.style.clone();
        let mut at = Point {
            x: origin.x + frame.x,
            y: origin.y + frame.y,
        };
        if style.position == Position::Relative && id != root {
            let area = frame.parent.map(|p| self.frame(p)).map(|p| (p.width, p.height));
            let (w, h) = area.unwrap_or((0.0, 0.0));
            let (dx, dy) = self.relative_offset(id, w, Some(h));
            (at.x, at.y) = (at.x + dx, at.y + dy);
        }
        let shift = match style.display == Display::TableCell {
            true => frame.place.y,
            false => 0.0,
        };
        self.frame_mut(id).place = at;
        let moved = style.position != Position::Static || style.is_transformed();
        let holder = if moved { id } else { holder };
        let inner = Point {
            x: at.x,
            y: at.y + shift,
        };
        if self.frame(id).holds_inline {
            self.place_inline(id, inner, holder, root);
            return;
        }
        for child in self.frame(id).children.clone() {
            self.place_within(child, inner, holder, root);
        }
    }

    fn place_inline(&mut self, id: FrameId, at: Point, holder: FrameId, root: FrameId) {
        let mut spans: Vec<(FrameId, Bounds)> = Vec::new();
        let frame = self.frame_mut(id);
        for line in &mut frame.lines {
            line.y += at.y;
            for part in &mut line.parts {
                part.x += at.x;
                part.y += at.y;
                if let PartKind::Run { baseline, .. } = &mut part.kind {
                    *baseline += at.y;
                }
                if !matches!(part.kind, PartKind::Atom) {
                    let bounds = Bounds {
                        x: part.x,
                        y: part.y,
                        width: part.width,
                        height: part.height,
                    };
                    match spans.iter_mut().rev().take(16).find(|(owner, _)| *owner == part.owner) {
                        Some((_, known)) => *known = known.union(&bounds),
                        None => spans.push((part.owner, bounds)),
                    }
                }
            }
            if let Some((_, x)) = &mut line.ellipsis {
                *x += at.x;
            }
        }
        for (owner, bounds) in spans {
            let frame = self.frame_mut(owner);
            frame.place = Point {
                x: bounds.x,
                y: bounds.y,
            };
            (frame.width, frame.height) = (bounds.width, bounds.height);
        }
        for child in self.frame(id).atoms() {
            let mut near = holder;
            let mut up = self.frame(child).parent;
            while let Some(parent) = up.filter(|p| *p != id) {
                if self.frame(parent).style.position != Position::Static {
                    near = parent;
                    break;
                }
                up = self.frame(parent).parent;
            }
            self.place_within(child, at, near, root);
        }
    }

    pub fn content_bounds(&self, id: FrameId) -> Bounds {
        let frame = self.frame(id);
        let space = self.own_insets(id, frame.width);
        Bounds {
            x: frame.place.x + space.left,
            y: frame.place.y + space.top,
            width: (frame.width - space.across()).max(0.0),
            height: (frame.height - space.along()).max(0.0),
        }
    }
}
