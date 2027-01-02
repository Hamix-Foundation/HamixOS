use hxdraw::{Axis, Color, ImageMut, Radii, Rect, Shape};

use crate::colors::paint_tint;
use crate::edit::row_column;
use crate::fonts::Text;
use crate::icons::{self, Icon};
use crate::style::{Ramp, Shadow, Style, TextAlign};
use crate::svg::Paint;
use crate::ui::{Direction, ICON_GAP, NodeId, Role, Ui, frame_edges, shrink};
use alloc::borrow::Cow;
use alloc::string::String;

const MASK: char = '•';
const SCROLLBAR_WIDTH: u32 = 8;
const SCROLLBAR_MARGIN: u32 = 2;
const MIN_THUMB: u32 = 16;
const CARET_WIDTH: u32 = 1;
const SELECTION_ALPHA: u32 = 70;
const SELECTION_NEWLINE: u32 = 4;
const PLACEHOLDER_ALPHA: u32 = 120;

fn grow_rect(rect: Rect, by: i32) -> Rect {
    let twice = by.saturating_mul(2);
    Rect::new(
        rect.x.saturating_sub(by),
        rect.y.saturating_sub(by),
        (rect.width as i64 + i64::from(twice)).max(0) as u32,
        (rect.height as i64 + i64::from(twice)).max(0) as u32,
    )
}

pub(crate) fn reach(style: &Style, frame: Rect) -> Rect {
    let shadows = style.shadows.iter().filter(|s| !s.inset);
    let outer = shadows
        .map(|s| s.blur as i32 + s.spread.max(0) + s.dx.abs().max(s.dy.abs()))
        .max()
        .unwrap_or(0);
    let ring = match style.outline.width {
        0 => 0,
        width => width as i32 + style.outline_offset.max(0),
    };
    grow_rect(frame, outer.max(ring))
}

const SOFT_OFFSETS: [(i32, i32); 13] = [
    (0, 0),
    (-1, 0),
    (1, 0),
    (0, -1),
    (0, 1),
    (-1, -1),
    (1, -1),
    (-1, 1),
    (1, 1),
    (-2, 0),
    (2, 0),
    (0, -2),
    (0, 2),
];
const SOFT_SHARE: u32 = 72;

fn cast_shadow(shadow: Shadow, mut draw: impl FnMut(i32, i32, Color)) {
    match shadow.blur {
        0 => draw(shadow.dx, shadow.dy, shadow.color),
        _ => {
            for (x, y) in SOFT_OFFSETS {
                draw(shadow.dx + x, shadow.dy + y, shadow.color.fade(SOFT_SHARE));
            }
        }
    }
}

fn paint_inset(target: &mut ImageMut, inside: Rect, dx: i32, dy: i32, blur: u32, color: Color) {
    let band = |offset: i32, takes: bool| match takes {
        true => offset.unsigned_abs() + blur,
        false => 0,
    };
    let top = band(dy, dy > 0 || (dy == 0 && blur > 0));
    let bottom = band(dy, dy < 0 || (dy == 0 && blur > 0));
    let left = band(dx, dx > 0 || (dx == 0 && blur > 0 && dy == 0));
    let right = band(dx, dx < 0 || (dx == 0 && blur > 0 && dy == 0));
    let (x, y, w, h) = (inside.x, inside.y, inside.width, inside.height);
    for step in 0..top.max(bottom).max(left).max(right) {
        let shade = |size: u32| match step < size {
            true => Some(color.fade(255 * (size - step) / size)),
            false => None,
        };
        let at = step as i32;
        if let Some(c) = shade(top) {
            target.fill(Rect::new(x, y + at, w, 1), c);
        }
        if let Some(c) = shade(bottom) {
            target.fill(Rect::new(x, y + h as i32 - 1 - at, w, 1), c);
        }
        if let Some(c) = shade(left) {
            target.fill(Rect::new(x + at, y, 1, h), c);
        }
        if let Some(c) = shade(right) {
            target.fill(Rect::new(x + w as i32 - 1 - at, y, 1, h), c);
        }
    }
}

const INSET_LAYERS: u32 = 6;

fn fill_color(fill: &crate::style::Fill, frame: Rect) -> Option<impl Fn(i32, i32) -> Color + use<>> {
    let (ramp, axis) = match *fill {
        crate::style::Fill::None => return None,
        crate::style::Fill::Solid(c) => (Ramp::solid(c), Axis::Vertical),
        crate::style::Fill::Gradient { ramp, axis } => (ramp, axis),
    };
    Some(move |x: i32, y: i32| {
        let (offset, span) = match axis {
            Axis::Vertical => (y - frame.y, frame.height),
            Axis::Horizontal => (x - frame.x, frame.width),
        };
        let weight = (i64::from(offset.max(0)) * 256 / i64::from(span.max(2) - 1)).clamp(0, 256);
        ramp.at(weight as u32)
    })
}

fn rounded_shadow(target: &mut ImageMut, area: Rect, radii: Radii, blur: u32, color: Color, hole: Shape) {
    if blur == 0 {
        target.fill_shape(Shape::new(area, radii), Some(hole), |_, _| color);
        return;
    }
    target.soft_shadow(Shape::new(area, radii), blur, color, hole);
}

fn rounded_inset(target: &mut ImageMut, inside: Shape, dx: i32, dy: i32, spread: u32, blur: u32, color: Color) {
    let layers = INSET_LAYERS.min(blur);
    let step = if layers == 0 { 0 } else { blur.div_ceil(layers) };
    let share = if layers == 0 {
        color
    } else {
        color.fade(255 / (layers + 1))
    };
    for layer in 0..=layers {
        let depth = spread + layer * step;
        let a = inside.area;
        let hole_area = Rect::new(
            a.x + dx + depth as i32,
            a.y + dy + depth as i32,
            a.width.saturating_sub(2 * depth),
            a.height.saturating_sub(2 * depth),
        );
        let hole = Shape::new(hole_area, inside.radii.shrink(depth));
        target.fill_shape(inside, Some(hole), |_, _| share);
    }
}

fn fill_square(target: &mut ImageMut, fill: &crate::style::Fill, area: Rect, frame: Rect) {
    let outside = target.set_clip(area.intersect(&target.clip()));
    match *fill {
        crate::style::Fill::None => {}
        crate::style::Fill::Solid(c) => target.fill(frame, c),
        crate::style::Fill::Gradient { ramp, axis } => target.shade(frame, axis, |weight| ramp.at(weight)),
    }
    target.set_clip(outside);
}

fn fill_rounded(target: &mut ImageMut, fill: &crate::style::Fill, outline: Shape) {
    let Some(color_at) = fill_color(fill, outline.area) else {
        return;
    };
    let frame = outline.area;
    let r = outline.radii;
    let top = r.top_left.max(r.top_right).min(frame.height);
    let bottom = r.bottom_left.max(r.bottom_right).min(frame.height - top);
    let body = Rect::new(frame.x, frame.y + top as i32, frame.width, frame.height - top - bottom);
    fill_square(target, fill, body, frame);
    for band in [
        Rect::new(frame.x, frame.y, frame.width, top),
        Rect::new(frame.x, body.y + body.height as i32, frame.width, bottom),
    ] {
        let outside = target.set_clip(band.intersect(&target.clip()));
        target.fill_shape(outline, None, &color_at);
        target.set_clip(outside);
    }
}

fn paint_rounded(target: &mut ImageMut, style: &Style, frame: Rect) {
    let radii = style.radii.fit(frame);
    let outline = Shape::new(frame, radii);
    for s in style.shadows.iter().filter(|s| !s.inset) {
        let spread = s.spread.max(0) as u32;
        let area = Rect::new(
            frame.x + s.dx - s.spread.max(0),
            frame.y + s.dy - s.spread.max(0),
            frame.width + 2 * spread,
            frame.height + 2 * spread,
        );
        rounded_shadow(target, area, radii.grow(spread), s.blur, s.color, outline);
    }
    fill_rounded(target, &style.fill, outline);
    let b = style.borders;
    let inner = shrink(frame, b.widths());
    let thinnest_side = [b.top.width, b.right.width, b.bottom.width, b.left.width]
        .into_iter()
        .min()
        .unwrap_or(0);
    let inside = Shape::new(inner, radii.shrink(thinnest_side));
    for s in style.shadows.iter().filter(|s| s.inset) {
        rounded_inset(target, inside, s.dx, s.dy, s.spread.max(0) as u32, s.blur, s.color);
    }
    if inner == frame {
        return;
    }
    let thinnest = [b.top.width, b.right.width, b.bottom.width, b.left.width]
        .into_iter()
        .min()
        .unwrap_or(0);
    let hole = Shape::new(inner, radii.shrink(thinnest.max(1)));
    target.fill_shape(outline, Some(hole), |x, y| {
        if y < inner.y {
            b.top.color
        } else if i64::from(y) >= inner.bottom() {
            b.bottom.color
        } else if x < inner.x {
            b.left.color
        } else {
            b.right.color
        }
    });
}

pub(crate) fn paint_box(target: &mut ImageMut, style: &Style, frame: Rect) {
    if !style.radii.is_square() {
        paint_rounded(target, style, frame);
        return;
    }
    for s in style.shadows.iter().filter(|s| !s.inset) {
        let area = grow_rect(frame.offset(s.dx, s.dy), s.spread);
        match s.blur {
            0 => target.fill(area, s.color),
            blur => target.shadow_around(area, blur, s.color, frame),
        }
    }
    match style.fill {
        crate::style::Fill::None => {}
        crate::style::Fill::Solid(c) => target.fill(frame, c),
        crate::style::Fill::Gradient { ramp, axis } => target.shade(frame, axis, |weight| ramp.at(weight)),
    }
    let inside = shrink(frame, style.borders.widths());
    let outer_clip = target.set_clip(inside.intersect(&target.clip()));
    for s in style.shadows.iter().filter(|s| s.inset) {
        paint_inset(target, inside, s.dx, s.dy, s.blur, s.color);
    }
    target.set_clip(outer_clip);
    let b = style.borders;
    let (x, y, w, h) = (frame.x, frame.y, frame.width, frame.height);
    target.fill(Rect::new(x, y, w, b.top.width), b.top.color);
    target.fill(
        Rect::new(x, y + h.saturating_sub(b.bottom.width) as i32, w, b.bottom.width),
        b.bottom.color,
    );
    target.fill(Rect::new(x, y, b.left.width, h), b.left.color);
    target.fill(
        Rect::new(x + w.saturating_sub(b.right.width) as i32, y, b.right.width, h),
        b.right.color,
    );
}

impl Ui {
    pub(crate) fn paint_icon(&self, target: &mut ImageMut, icon: &Icon, size: u32, x: i32, y: i32, color: Color) {
        let mut cache = self.icons.borrow_mut();
        let key = (String::from(icon.name.as_ref()), size);
        let layers = cache.entry(key).or_insert_with(|| match self.theme.icon(&icon.name) {
            Some(svg) => icons::render(
                &Icon {
                    name: icon.name.clone(),
                    svg: alloc::borrow::Cow::Owned(String::from(svg)),
                },
                size,
            ),
            None => icons::render(icon, size),
        });
        for layer in layers.iter() {
            let base = match layer.paint {
                Paint::None => continue,
                Paint::Current => color,
                Paint::Solid(c) => c,
            };
            target.draw_mask(&layer.mask, x, y, base.fade(u32::from(layer.alpha)));
        }
    }

    fn paint_content(&self, target: &mut ImageMut, id: NodeId, content: Rect) {
        let node = &self.nodes[id];
        let style = &self.styles[id];
        let text = Text::of(&self.fonts, style, &node.spec.text);
        let align = style.text_align.unwrap_or(match node.spec.role {
            Role::Button => TextAlign::Center,
            _ => TextAlign::Start,
        });
        let icon_width = match (&node.spec.icon, node.spec.text.is_empty()) {
            (None, _) => 0,
            (Some(_), true) => style.icon_size,
            (Some(_), false) => style.icon_size + ICON_GAP,
        };
        let room = content.width.saturating_sub(icon_width);
        let lines = match (node.spec.text.is_empty(), node.spec.wrap) {
            (true, _) => alloc::vec::Vec::new(),
            (false, true) => text.wrap(room),
            (false, false) => alloc::vec![text.fitted(room)],
        };
        let block = lines.iter().map(|l| text.width_of(l)).max().unwrap_or(0) + icon_width;
        let left = match align {
            TextAlign::Start => content.x,
            TextAlign::Center => content.x + (content.width.saturating_sub(block) / 2) as i32,
            TextAlign::End => content.x + content.width.saturating_sub(block) as i32,
        };
        let clip = target.set_clip(content.intersect(&target.clip()));
        if let Some(icon) = &node.spec.icon {
            let size = style.icon_size;
            let y = content.y + (content.height.saturating_sub(size) / 2) as i32;
            if let Some(shadow) = style.text_shadow {
                cast_shadow(shadow, |dx, dy, color| {
                    self.paint_icon(target, icon, size, left + dx, y + dy, color);
                });
            }
            self.paint_icon(target, icon, size, left, y, style.icon_color.unwrap_or(style.color));
        }
        let height = text.wrapped_height(lines.len());
        let mut y = content.y + (content.height.saturating_sub(height) / 2) as i32;
        for line in &lines {
            let x = match align {
                TextAlign::End => content.x + content.width.saturating_sub(text.width_of(line)) as i32,
                TextAlign::Center if icon_width == 0 => {
                    content.x + (content.width.saturating_sub(text.width_of(line)) / 2) as i32
                }
                _ => left + icon_width as i32,
            };
            if let Some(shadow) = style.text_shadow {
                cast_shadow(shadow, |dx, dy, color| {
                    text.draw(target, x + dx, y + dy, line, color);
                });
            }
            text.draw(target, x, y, line, style.color);
            y += text.line_step() as i32;
        }
        target.set_clip(clip);
    }

    fn paint_editor(&self, target: &mut ImageMut, id: NodeId, content: Rect) {
        let node = &self.nodes[id];
        let style = &self.styles[id];
        let text = Text::of(&self.fonts, style, &node.spec.text);
        let shown: Cow<str> = match node.spec.masked {
            true => node.spec.text.chars().map(|_| MASK).collect::<String>().into(),
            false => node.spec.text.as_str().into(),
        };
        let shown_at = |index: usize| match node.spec.masked {
            true => node.spec.text[..index].chars().count() * MASK.len_utf8(),
            false => index,
        };
        let step = text.line_step().max(1);
        let clip = target.set_clip(content.intersect(&target.clip()));
        let first = (node.scroll / step) as usize;
        let visible = (content.height / step) as usize + 2;
        if let (Some((start, end)), Some(Some(selection))) = (node.caret.selection(), self.selections.get(id)) {
            let highlight = match selection.fill {
                crate::style::Fill::Solid(c) => c,
                _ => style.color.fade(SELECTION_ALPHA),
            };
            let (first_row, first_column) = row_column(&shown, shown_at(start));
            let (last_row, last_column) = row_column(&shown, shown_at(end));
            for (row, line) in shown.split('\n').enumerate().skip(first).take(visible) {
                if row < first_row || row > last_row {
                    continue;
                }
                let from = if row == first_row { first_column } else { 0 };
                let to = if row == last_row {
                    last_column
                } else {
                    line.chars().count()
                };
                let x = content.x + text.offset_of(line, from) as i32;
                let width = text.offset_of(line, to).saturating_sub(text.offset_of(line, from));
                let trailing = if row == last_row { 0 } else { SELECTION_NEWLINE };
                let y = content.y + (row as u32 * step) as i32 - node.offset();
                target.fill(Rect::new(x, y, width + trailing, text.line_height()), highlight);
            }
        }
        if shown.is_empty()
            && let Some(placeholder) = &node.spec.placeholder
        {
            text.draw(
                target,
                content.x,
                content.y,
                placeholder,
                style.color.fade(PLACEHOLDER_ALPHA),
            );
        }
        for (row, line) in shown.split('\n').enumerate().skip(first).take(visible) {
            let y = content.y + (row as u32 * step) as i32 - node.offset();
            text.draw(target, content.x, y, line, style.color);
        }
        if self.focus == Some(id) && !style.hidden {
            let (row, column) = row_column(&shown, shown_at(node.caret.index));
            let line = shown.split('\n').nth(row).unwrap_or("");
            let x = content.x + text.offset_of(line, column) as i32;
            let y = content.y + (row as u32 * step) as i32 - node.offset();
            target.fill(Rect::new(x, y, CARET_WIDTH, text.line_height()), style.color);
        }
        target.set_clip(clip);
    }

    fn paint_scrollbar(&self, target: &mut ImageMut, id: NodeId, inner: Rect) {
        let node = &self.nodes[id];
        let Some(slider) = &self.sliders[id] else {
            return;
        };
        let sideways = node.spec.role == Role::Scroll && node.spec.direction == Direction::Row;
        let view = if sideways { inner.width } else { inner.height };
        if node.extent <= view || view == 0 {
            return;
        }
        let track = view.saturating_sub(2 * SCROLLBAR_MARGIN);
        let thumb = (u64::from(track) * u64::from(view) / u64::from(node.extent)) as u32;
        let thumb = thumb.max(MIN_THUMB).min(track);
        let range = node.extent - view;
        let offset = (u64::from(track - thumb) * u64::from(node.scroll.min(range)) / u64::from(range.max(1))) as i32;
        let squeezed = node.stretch.unsigned_abs().min(thumb.saturating_sub(SCROLLBAR_WIDTH));
        let offset = if node.stretch > 0 {
            offset + squeezed as i32
        } else {
            offset
        };
        let thumb = thumb - squeezed;
        let across = (SCROLLBAR_WIDTH + SCROLLBAR_MARGIN) as i32;
        let along = SCROLLBAR_MARGIN as i32 + offset;
        let frame = match sideways {
            true => Rect::new(
                inner.x + along,
                inner.y + inner.height as i32 - across,
                thumb,
                SCROLLBAR_WIDTH,
            ),
            false => Rect::new(
                inner.x + inner.width as i32 - across,
                inner.y + along,
                SCROLLBAR_WIDTH,
                thumb,
            ),
        };
        paint_box(target, slider, frame);
    }

    pub(crate) fn paint(&self, target: &mut ImageMut, id: NodeId) {
        let style = &self.styles[id];
        if style.hidden {
            return;
        }
        let node = &self.nodes[id];
        let frame = node.frame;
        if reach(style, frame).intersect(&target.clip()).is_empty() {
            return;
        }
        paint_box(target, style, frame);
        let inner = shrink(frame, style.borders.widths());
        let content = shrink(frame, frame_edges(style));
        let outside = target.set_clip(frame.intersect(&target.clip()));
        if let Some(tint) = node.spec.tint {
            let widest = style.borders.top.width.max(style.borders.left.width);
            paint_tint(target, tint, inner, style.radii.shrink(widest), node.spec.level.value);
        }
        match node.spec.role {
            Role::Editor => self.paint_editor(target, id, content),
            _ if !node.spec.text.is_empty() || node.spec.icon.is_some() => self.paint_content(target, id, content),
            _ => {}
        }
        if node.spec.role == Role::Scroll {
            target.set_clip(inner.intersect(&target.clip()));
        }
        for &child in &node.children {
            self.paint(target, child);
        }
        target.set_clip(outside);
        if matches!(node.spec.role, Role::Scroll | Role::Editor) {
            self.paint_scrollbar(target, id, inner);
        }
        if self.focus == Some(id) && style.outline.width > 0 {
            let width = style.outline.width;
            let ring = grow_rect(frame, style.outline_offset.saturating_add(width as i32));
            let outer = Shape::new(ring, style.radii.fit(frame).grow(width));
            let inner = Shape::new(grow_rect(ring, -(width as i32)), style.radii.fit(frame));
            target.fill_shape(outer, Some(inner), |_, _| style.outline.color);
        }
    }
}
