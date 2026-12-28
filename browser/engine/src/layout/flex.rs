use super::Layouter;
use super::frame::FrameId;
use super::sizing::{HUGE, insets};
use crate::css::{Align, FlexDirection, FlexWrap, Overflow, Size};

struct Item {
    id: FrameId,
    base: f32,
    min: f32,
    max: f32,
    main: f32,
    cross: f32,
    grow: f32,
    shrink: f32,
    main_margins: f32,
    cross_margins: f32,
    frozen: bool,
    align: Align,
}

pub fn distribute(align: Align, free: f32, count: usize) -> (f32, f32) {
    let n = count.max(1) as f32;
    match align {
        Align::End | Align::FlexEnd | Align::Right | Align::SelfEnd => (free, 0.0),
        Align::Center => (free / 2.0, 0.0),
        Align::Between if free > 0.0 && count > 1 => (0.0, free / (n - 1.0)),
        Align::Around if free > 0.0 => (free / n / 2.0, free / n),
        Align::Evenly if free > 0.0 => (free / (n + 1.0), free / (n + 1.0)),
        _ => (0.0, 0.0),
    }
}

impl Layouter<'_> {
    pub(super) fn flex_intrinsic(&mut self, id: FrameId) -> (f32, f32) {
        let style = self.frame(id).style.clone();
        let column = matches!(
            style.flex_direction,
            FlexDirection::Column | FlexDirection::ColumnReverse
        );
        let wraps = style.flex_wrap != FlexWrap::NoWrap;
        let gap = style.column_gap.map_or(0.0, |g| g.px);
        let (mut min, mut max, mut count) = (0f32, 0f32, 0);
        for child in self.frame(id).children.clone() {
            if self.frame(child).style.is_out_of_flow() {
                continue;
            }
            let (mut low, mut high) = self.outer_intrinsic(child);
            let child_style = self.frame(child).style.clone();
            if !column
                && let Size::Fixed(basis) = child_style.flex_basis
                && !basis.is_relative()
                && basis.px > 0.0
            {
                high = high.max(basis.px);
            }
            if child_style.flex_shrink == 0.0 && !column {
                low = high;
            }
            count += 1;
            match column {
                true => (min, max) = (min.max(low), max.max(high)),
                false => {
                    min = if wraps { min.max(low) } else { min + low };
                    max += high;
                }
            }
        }
        let gaps = if column {
            0.0
        } else {
            gap * (count as f32 - 1.0).max(0.0)
        };
        (if wraps { min } else { min + gaps }, max + gaps)
    }

    fn lay_item(&mut self, id: FrameId, column: bool, main: f32, cross: Option<f32>, basis: Option<f32>) {
        match column {
            true => self.lay(id, cross.unwrap_or(0.0), Some(main), basis),
            false => self.lay(id, main, cross, basis),
        }
    }

    pub(super) fn lay(&mut self, id: FrameId, width: f32, height: Option<f32>, basis: Option<f32>) {
        if self.frame(id).is_replaced() {
            let natural = self.replaced_size(id, width, basis);
            let height = height.unwrap_or_else(|| {
                let frame = self.frame(id);
                match frame.style.height == Size::Auto && natural.0 > 0.0 && (natural.0 - width).abs() > 0.5 {
                    true => natural.1 * width / natural.0,
                    false => natural.1,
                }
            });
            let frame = self.frame_mut(id);
            (frame.width, frame.height) = (width, height);
            return;
        }
        self.independent(id, width, height, basis);
    }

    fn cross_width(&mut self, id: FrameId, align: Align, room: f32) -> f32 {
        let style = self.frame(id).style.clone();
        if self.frame(id).is_replaced() {
            return self.replaced_size(id, room, None).0;
        }
        let open = room - self.side_margins(id, room);
        let width = match self.size_width(id, style.width, room) {
            Some(width) => width,
            None => {
                let has_auto = style.margin_left == Size::Auto || style.margin_right == Size::Auto;
                match matches!(align, Align::Stretch | Align::Normal) && !has_auto {
                    true => open,
                    false => self.fit_width(id, open, room),
                }
            }
        };
        self.clamp_width(id, width, room)
    }

    fn flex_item(&mut self, id: FrameId, column: bool, room: f32, inner: Option<f32>, align: Align) -> Item {
        let style = self.frame(id).style.clone();
        let own = if style.align_self == Align::Auto {
            align
        } else {
            style.align_self
        };
        let (side, end) = (self.side_margins(id, room), self.end_margins(id, room));
        let is_replaced = self.frame(id).is_replaced();
        let clips = |o: Overflow| !matches!(o, Overflow::Visible | Overflow::Clip);
        let (base, min, max, cross) = if column {
            let width = self.cross_width(id, own, room);
            let content = |this: &mut Self| {
                this.lay(id, width, None, inner);
                this.frame(id).height
            };
            let basis = match style.flex_basis {
                Size::Auto => style.height,
                basis => basis,
            };
            let content_height = match self.size_height(id, basis, width, inner) {
                Some(height) if clips(style.overflow_y) => (height, 0.0),
                Some(height) => {
                    let natural = content(self);
                    (
                        height,
                        natural.min(self.size_height(id, style.height, width, inner).unwrap_or(natural)),
                    )
                }
                None => {
                    let natural = content(self);
                    (natural, if clips(style.overflow_y) { 0.0 } else { natural })
                }
            };
            let min = self
                .size_height(id, style.min_height, width, inner)
                .unwrap_or(content_height.1);
            let max = self.size_height(id, style.max_height, width, inner).unwrap_or(HUGE);
            (content_height.0, min, max, width)
        } else {
            let basis = match style.flex_basis {
                Size::Auto => style.width,
                basis => basis,
            };
            let base = match basis {
                Size::Auto if is_replaced => self.replaced_size(id, room, inner).0,
                Size::Auto | Size::MaxContent | Size::FitContent => self.content_intrinsic(id).1,
                basis => self.size_width(id, basis, room).unwrap_or(0.0),
            };
            let min = match self.size_width(id, style.min_width, room) {
                Some(min) => min,
                None if clips(style.overflow_x) => insets(&style, room).across(),
                None if is_replaced => self.replaced_size(id, room, inner).0.min(base),
                None => {
                    let content = self.content_intrinsic(id).0;
                    self.size_width(id, style.width, room)
                        .map_or(content, |w| w.min(content))
                }
            };
            let max = self.size_width(id, style.max_width, room).unwrap_or(HUGE);
            (base, min.min(max), max, 0.0)
        };
        Item {
            id,
            base,
            min,
            max: max.max(min),
            main: base.clamp(min, max.max(min)),
            cross,
            grow: style.flex_grow,
            shrink: style.flex_shrink,
            main_margins: if column { end } else { side },
            cross_margins: if column { side } else { end },
            frozen: false,
            align: own,
        }
    }

    pub(super) fn flex_flow(&mut self, id: FrameId, width: f32, inner: Option<f32>) -> f32 {
        let style = self.frame(id).style.clone();
        let space = self.own_insets(id, width);
        let room = (width - space.across()).max(0.0);
        let column = matches!(
            style.flex_direction,
            FlexDirection::Column | FlexDirection::ColumnReverse
        );
        let reversed = matches!(
            style.flex_direction,
            FlexDirection::RowReverse | FlexDirection::ColumnReverse
        );
        let across_gap = style.column_gap.map_or(0.0, |g| g.of(room));
        let along_gap = style.row_gap.of(inner.unwrap_or(0.0));
        let (main_gap, cross_gap) = if column {
            (along_gap, across_gap)
        } else {
            (across_gap, along_gap)
        };
        let mut children = Vec::new();
        for child in self.frame(id).children.clone() {
            if self.frame(child).style.is_out_of_flow() {
                let frame = self.frame_mut(child);
                (frame.x, frame.y) = (space.left, space.top);
                continue;
            }
            children.push(child);
        }
        children.sort_by_key(|c| self.frame(*c).style.order);
        let mut items: Vec<Item> = Vec::with_capacity(children.len());
        for child in children {
            items.push(self.flex_item(child, column, room, inner, style.align_items));
        }
        let limit = match column {
            true => inner,
            false => Some(room),
        };
        let mut lines: Vec<Vec<Item>> = vec![Vec::new()];
        let mut used = 0.0;
        for item in items {
            let size = item.main + item.main_margins;
            let full = style.flex_wrap != FlexWrap::NoWrap && limit.is_some_and(|l| used + size > l + 0.02);
            let line = lines.last_mut().filter(|l| l.is_empty() || !full);
            match line {
                Some(line) => {
                    line.push(item);
                    used += size + main_gap;
                }
                None => {
                    lines.push(vec![item]);
                    used = size + main_gap;
                }
            }
        }
        let mut crosses = Vec::with_capacity(lines.len());
        let mut longest = 0f32;
        for line in &mut lines {
            let gaps = main_gap * line.len().saturating_sub(1) as f32;
            if let Some(limit) = limit {
                resolve_lengths(line, limit - gaps);
            }
            let mut cross = 0f32;
            for item in line.iter_mut() {
                let height = match column {
                    true => Some(item.cross),
                    false => self.own_height(item.id, item.main, inner),
                };
                self.lay_item(item.id, column, item.main, height, inner);
                item.cross = if column { item.cross } else { self.frame(item.id).height };
                cross = cross.max(item.cross + item.cross_margins);
            }
            longest = longest.max(line.iter().map(|i| i.main + i.main_margins).sum::<f32>() + gaps);
            crosses.push(cross);
        }
        let container_cross = if column { Some(room) } else { inner };
        let single = style.flex_wrap == FlexWrap::NoWrap;
        let gaps = cross_gap * lines.len().saturating_sub(1) as f32;
        let total: f32 = crosses.iter().sum::<f32>() + gaps;
        let (mut cross_at, mut between) = (0.0, 0.0);
        if let Some(whole) = container_cross {
            match single {
                true => crosses[0] = whole,
                false => {
                    let free = whole - total;
                    if matches!(style.align_content, Align::Normal | Align::Stretch) && free > 0.0 {
                        let share = free / crosses.len() as f32;
                        crosses.iter_mut().for_each(|c| *c += share);
                    } else {
                        (cross_at, between) = distribute(style.align_content, free, crosses.len());
                    }
                }
            }
        }
        let whole_main = limit.unwrap_or(longest);
        let whole_cross = container_cross.unwrap_or(total);
        for (line, cross) in lines.iter().zip(&crosses) {
            let sum: f32 = line.iter().map(|i| i.main + i.main_margins).sum();
            let free = whole_main - sum - main_gap * line.len().saturating_sub(1) as f32;
            let auto = |s: Size| usize::from(s == Size::Auto);
            let autos: usize = line
                .iter()
                .map(|i| {
                    let s = &self.frame(i.id).style;
                    match column {
                        true => auto(s.margin_top) + auto(s.margin_bottom),
                        false => auto(s.margin_left) + auto(s.margin_right),
                    }
                })
                .sum();
            let share = if autos > 0 { free.max(0.0) / autos as f32 } else { 0.0 };
            let (mut at, spread) = match autos {
                0 => distribute(style.justify_content, free, line.len()),
                _ => (0.0, 0.0),
            };
            let line_baseline = line
                .iter()
                .filter(|i| i.align == Align::Baseline && !column)
                .filter_map(|i| self.frame(i.id).baseline)
                .fold(0.0, f32::max);
            for item in line {
                let s = self.frame(item.id).style.clone();
                let (before, after, cross_before, cross_after) = match column {
                    true => (s.margin_top, s.margin_bottom, s.margin_left, s.margin_right),
                    false => (s.margin_left, s.margin_right, s.margin_top, s.margin_bottom),
                };
                let auto_or = |size: Size| size.of(room).unwrap_or(share);
                at += auto_or(before);
                let free = cross - item.cross - item.cross_margins;
                let has_auto = cross_before == Size::Auto || cross_after == Size::Auto;
                let start = cross_before.of(room).unwrap_or(0.0);
                let stretches = matches!(item.align, Align::Stretch | Align::Normal) && !has_auto;
                let offset = match (cross_before == Size::Auto, cross_after == Size::Auto) {
                    (true, true) => (free / 2.0).max(0.0),
                    (true, false) => free.max(0.0),
                    (false, true) => 0.0,
                    _ if stretches => 0.0,
                    _ if item.align == Align::Baseline => {
                        line_baseline - self.frame(item.id).baseline.unwrap_or(line_baseline)
                    }
                    _ => distribute(item.align, free, 1).0,
                };
                if stretches && !column && s.height == Size::Auto && !self.frame(item.id).is_replaced() {
                    let height = self.clamp_height(item.id, cross - item.cross_margins, item.main, inner);
                    self.lay(item.id, item.main, Some(height), inner);
                }
                let mut main_at = at;
                if reversed {
                    main_at = whole_main - at - item.main;
                }
                let mut cross_place = cross_at + start + offset;
                if style.flex_wrap == FlexWrap::Reverse {
                    cross_place = whole_cross - cross_place - item.cross;
                }
                let frame = self.frame_mut(item.id);
                (frame.x, frame.y) = match column {
                    true => (space.left + cross_place, space.top + main_at),
                    false => (space.left + main_at, space.top + cross_place),
                };
                at += item.main + auto_or(after) + main_gap + spread;
            }
            cross_at += cross + cross_gap + between;
        }
        match column {
            true => longest,
            false => total.max(crosses.iter().sum::<f32>() + gaps),
        }
    }
}

fn resolve_lengths(line: &mut [Item], room: f32) {
    let hypothetical: f32 = line.iter().map(|i| i.main + i.main_margins).sum();
    let growing = hypothetical < room;
    for item in line.iter_mut() {
        let factor = if growing { item.grow } else { item.shrink };
        item.frozen = factor == 0.0 || (growing && item.base > item.main) || (!growing && item.base < item.main);
        if !item.frozen {
            item.main = item.base;
        }
    }
    for _ in 0..=line.len() {
        let free = room
            - line
                .iter()
                .map(|i| i.main_margins + if i.frozen { i.main } else { i.base })
                .sum::<f32>();
        let open = line.iter().filter(|i| !i.frozen);
        let factors: f32 = match growing {
            true => open.map(|i| i.grow).sum(),
            false => open.map(|i| i.shrink * i.base).sum(),
        };
        if factors <= 0.0 {
            return;
        }
        let share = if growing {
            free * factors.min(1.0)
        } else {
            free.min(0.0)
        };
        let mut violation = 0.0;
        let mut targets = Vec::with_capacity(line.len());
        for item in line.iter() {
            let weight = if growing { item.grow } else { item.shrink * item.base };
            let target = match item.frozen {
                true => item.main,
                false => item.base + share.max(if growing { 0.0 } else { f32::MIN }) * weight / factors,
            };
            let clamped = if item.frozen {
                target
            } else {
                target.clamp(item.min, item.max)
            };
            violation += clamped - target;
            targets.push((target, clamped));
        }
        for (item, (target, clamped)) in line.iter_mut().zip(targets) {
            if item.frozen {
                continue;
            }
            item.main = clamped;
            item.frozen = match violation {
                v if v > 0.01 => clamped > target,
                v if v < -0.01 => clamped < target,
                _ => true,
            };
        }
        if line.iter().all(|i| i.frozen) {
            return;
        }
    }
}
