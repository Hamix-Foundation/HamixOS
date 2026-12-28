use super::frame::{FrameId, Kind};
use super::{Layouter, font_style};
use crate::controls;
use crate::css::{BoxSizing, Clear, Size, Style};
use crate::dom::NodeId;

pub const HUGE: f32 = 1e7;
const SELECT_ARROW: f32 = 20.0;

#[derive(Clone, Copy, Debug, Default)]
pub struct Insets {
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
    pub left: f32,
}

impl Insets {
    pub fn across(&self) -> f32 {
        self.left + self.right
    }

    pub fn along(&self) -> f32 {
        self.top + self.bottom
    }
}

pub fn insets(style: &Style, basis: f32) -> Insets {
    let [top, right, bottom, left] = style.border_widths();
    Insets {
        top: top + style.padding_top.of(basis).max(0.0),
        right: right + style.padding_right.of(basis).max(0.0),
        bottom: bottom + style.padding_bottom.of(basis).max(0.0),
        left: left + style.padding_left.of(basis).max(0.0),
    }
}

impl Layouter<'_> {
    pub(super) fn own_insets(&self, id: FrameId, width: f32) -> Insets {
        let frame = self.frame(id);
        insets(&frame.style, frame.padding_basis.unwrap_or(width))
    }

    pub(super) fn margin(&self, size: Size, basis: f32) -> f32 {
        size.of(basis).unwrap_or(0.0)
    }

    pub(super) fn side_margins(&self, id: FrameId, basis: f32) -> f32 {
        let style = &self.frame(id).style;
        self.margin(style.margin_left, basis) + self.margin(style.margin_right, basis)
    }

    pub(super) fn end_margins(&self, id: FrameId, basis: f32) -> f32 {
        let style = &self.frame(id).style;
        self.margin(style.margin_top, basis) + self.margin(style.margin_bottom, basis)
    }

    fn keyword_width(&mut self, id: FrameId, size: Size, room: f32) -> Option<f32> {
        let (min, max) = match size {
            Size::MinContent | Size::MaxContent | Size::FitContent => self.content_intrinsic(id),
            _ => return None,
        };
        Some(match size {
            Size::MinContent => min,
            Size::MaxContent => max,
            _ => room.clamp(min, max.max(min)),
        })
    }

    pub(super) fn size_width(&mut self, id: FrameId, size: Size, basis: f32) -> Option<f32> {
        let style = self.frame(id).style.clone();
        let across = insets(&style, basis).across();
        match size {
            Size::Auto => None,
            Size::Fixed(_) | Size::Either(..) => size.of(basis).map(|width| match style.box_sizing {
                BoxSizing::Content => width.max(0.0) + across,
                BoxSizing::Border => width.max(across),
            }),
            size => {
                let room = basis - self.side_margins(id, basis);
                self.keyword_width(id, size, room)
            }
        }
    }

    pub(super) fn clamp_width(&mut self, id: FrameId, width: f32, basis: f32) -> f32 {
        let (min, max) = {
            let style = &self.frame(id).style;
            (style.min_width, style.max_width)
        };
        let width = match self.size_width(id, max, basis) {
            Some(max) => width.min(max),
            None => width,
        };
        match self.size_width(id, min, basis) {
            Some(min) => width.max(min),
            None => width,
        }
    }

    pub(super) fn size_height(&self, id: FrameId, size: Size, width: f32, basis: Option<f32>) -> Option<f32> {
        let style = &self.frame(id).style;
        let along = self.own_insets(id, width).along();
        size.definite(basis).map(|height| match style.box_sizing {
            BoxSizing::Content => height.max(0.0) + along,
            BoxSizing::Border => height.max(along),
        })
    }

    pub(super) fn own_height(&self, id: FrameId, width: f32, basis: Option<f32>) -> Option<f32> {
        let style = &self.frame(id).style;
        self.size_height(id, style.height, width, basis)
            .map(|h| self.clamp_height(id, h, width, basis))
    }

    pub(super) fn clamp_height(&self, id: FrameId, height: f32, width: f32, basis: Option<f32>) -> f32 {
        let style = &self.frame(id).style;
        let height = match self.size_height(id, style.max_height, width, basis) {
            Some(max) => height.min(max),
            None => height,
        };
        match self.size_height(id, style.min_height, width, basis) {
            Some(min) => height.max(min),
            None => height,
        }
    }

    pub(super) fn fit_width(&mut self, id: FrameId, room: f32, basis: f32) -> f32 {
        if self.frame(id).is_replaced() {
            return self.replaced_size(id, basis, None).0;
        }
        let size = self.frame(id).style.width;
        let width = match self.size_width(id, size, basis) {
            Some(width) if self.frame(id).is_table() => width.max(self.content_intrinsic(id).0),
            Some(width) => width,
            None => {
                let (min, max) = self.intrinsic(id);
                room.min(max).max(min)
            }
        };
        self.clamp_width(id, width, basis)
    }

    pub(super) fn outer_intrinsic(&mut self, id: FrameId) -> (f32, f32) {
        let margins = self.side_margins(id, 0.0);
        let (min, max) = self.intrinsic(id);
        (min + margins, max + margins)
    }

    pub(super) fn intrinsic(&mut self, id: FrameId) -> (f32, f32) {
        let style = self.frame(id).style.clone();
        if self.frame(id).is_replaced() {
            let (width, _) = self.replaced_size(id, HUGE, None);
            let is_share = |s: Size| matches!(s, Size::Fixed(e) if e.is_relative());
            if is_share(style.width) {
                let (natural, _) = self.replaced_size(id, 0.0, None);
                return (0.0, natural.max(self.natural_width(id)).min(HUGE));
            }
            return match is_share(style.max_width) {
                true => (0.0, width),
                false => (width, width),
            };
        }
        let definite = |s: Size| matches!(s, Size::Fixed(e) if !e.is_relative());
        let (mut min, mut max) = match style.width {
            size if definite(size) => {
                let width = self.size_width(id, size, 0.0).unwrap_or(0.0);
                (width, width)
            }
            Size::MinContent => {
                let (min, _) = self.content_intrinsic(id);
                (min, min)
            }
            Size::MaxContent => {
                let (_, max) = self.content_intrinsic(id);
                (max, max)
            }
            _ => self.content_intrinsic(id),
        };
        if definite(style.max_width)
            && let Some(limit) = self.size_width(id, style.max_width, 0.0)
        {
            (min, max) = (min.min(limit), max.min(limit));
        }
        if definite(style.min_width)
            && let Some(limit) = self.size_width(id, style.min_width, 0.0)
        {
            (min, max) = (min.max(limit), max.max(limit));
        }
        (min, max.max(min))
    }

    fn natural_width(&self, id: FrameId) -> f32 {
        match &self.frame(id).kind {
            Kind::Replaced(replaced) => replaced.width.unwrap_or(0.0),
            _ => 0.0,
        }
    }

    pub(super) fn content_intrinsic(&mut self, id: FrameId) -> (f32, f32) {
        if let Some(known) = self.frame(id).intrinsic {
            return known;
        }
        let across = insets(&self.frame(id).style, 0.0).across();
        let (min, max) = self.inner_intrinsic(id);
        let frame = self.frame(id);
        let select = frame.node.filter(|n| self.document.is(*n, "select"));
        let widest = select.map_or(0.0, |s| self.widest_option(&frame.style, s));
        let (min, max) = (min.max(widest), max.max(widest));
        let has_arrow = !frame.style.bare && select.is_some();
        let arrow = match has_arrow {
            true => (SELECT_ARROW - frame.style.padding_right.px).max(0.0),
            false => 0.0,
        };
        let result = (min + across + arrow, max.max(min) + across + arrow);
        self.frame_mut(id).intrinsic = Some(result);
        result
    }

    fn widest_option(&self, style: &Style, select: NodeId) -> f32 {
        let options = controls::options(self.document, select).into_iter();
        let width = |o: NodeId| {
            let text = controls::label(self.document, o);
            self.fonts
                .width(font_style(style), style.font_size, style.letter_spacing, &text)
        };
        options.map(width).fold(0.0, f32::max)
    }

    fn inner_intrinsic(&mut self, id: FrameId) -> (f32, f32) {
        let frame = self.frame(id);
        if frame.is_replaced() {
            let width = self.natural_width(id);
            return (width, width);
        }
        if frame.is_table() {
            return self.table_intrinsic(id);
        }
        if frame.is_flex() {
            return self.flex_intrinsic(id);
        }
        if frame.is_grid() {
            return self.grid_intrinsic(id);
        }
        if frame.holds_inline {
            return self.inline_intrinsic(id);
        }
        let columns = frame.style.column_width;
        let (mut min, mut max, mut floats) = (0f32, 0f32, 0f32);
        for child in frame.children.clone() {
            let child_frame = self.frame(child);
            if child_frame.style.is_out_of_flow() {
                continue;
            }
            let floating = child_frame.is_floating();
            let flows_beside = child_frame.node.is_none() && child_frame.holds_inline;
            if child_frame.style.clear != Clear::None {
                max = max.max(std::mem::take(&mut floats));
            }
            let (low, high) = self.outer_intrinsic(child);
            min = min.max(low);
            match floating {
                true => floats += high,
                false if flows_beside => max = max.max(floats + high),
                false => max = max.max(high),
            }
        }
        let max = max.max(floats);
        (min, columns.map_or(max, |c| max.max(c)))
    }

    pub(super) fn replaced_size(&self, id: FrameId, basis: f32, height_basis: Option<f32>) -> (f32, f32) {
        let frame = self.frame(id);
        let Kind::Replaced(replaced) = &frame.kind else {
            return (0.0, 0.0);
        };
        let style = &frame.style;
        let space = insets(style, basis);
        let border = style.box_sizing == BoxSizing::Border;
        let inner_width = |s: Size| {
            let less = if border { space.across() } else { 0.0 };
            s.of(basis).map(|w| (w - less).max(0.0))
        };
        let inner_height = |s: Size| {
            let less = if border { space.along() } else { 0.0 };
            s.definite(height_basis).map(|h| (h - less).max(0.0))
        };
        let natural = match (replaced.width, replaced.height) {
            (Some(w), Some(h)) if w > 0.0 && h > 0.0 => Some(w / h),
            _ => None,
        };
        let ratio = natural.or(style.aspect_ratio);
        let (given_width, given_height) = (inner_width(style.width), inner_height(style.height));
        let (mut width, mut height) = match (given_width, given_height) {
            (Some(w), Some(h)) => (w, h),
            (Some(w), None) => (w, ratio.map_or(replaced.height.unwrap_or(0.0), |r| w / r)),
            (None, Some(h)) => (ratio.map_or(replaced.width.unwrap_or(0.0), |r| h * r), h),
            (None, None) => {
                let w = replaced.width.unwrap_or(0.0);
                (w, replaced.height.unwrap_or(ratio.map_or(0.0, |r| w / r)))
            }
        };
        let scales = |fixed: Option<f32>| fixed.is_none();
        if let Some(max) = inner_width(style.max_width).filter(|m| width > *m) {
            if let Some(ratio) = ratio.filter(|_| scales(given_height)) {
                height = max / ratio;
            }
            width = max;
        }
        if let Some(max) = inner_height(style.max_height).filter(|m| height > *m) {
            if let Some(ratio) = ratio.filter(|_| scales(given_width)) {
                width = max * ratio;
            }
            height = max;
        }
        if let Some(min) = inner_width(style.min_width).filter(|m| width < *m) {
            if let Some(ratio) = ratio.filter(|_| scales(given_height)) {
                height = min / ratio;
            }
            width = min;
        }
        if let Some(min) = inner_height(style.min_height).filter(|m| height < *m) {
            if let Some(ratio) = ratio.filter(|_| scales(given_width)) {
                width = min * ratio;
            }
            height = min;
        }
        (width + space.across(), height + space.along())
    }

    pub(super) fn size_atomic(&mut self, id: FrameId, basis: f32, height_basis: Option<f32>) {
        if self.frame(id).is_replaced() {
            let (width, height) = self.replaced_size(id, basis, height_basis);
            let frame = self.frame_mut(id);
            (frame.width, frame.height) = (width, height);
            return;
        }
        let room = basis - self.side_margins(id, basis);
        let width = self.fit_width(id, room, basis);
        let height = self.own_height(id, width, height_basis);
        self.independent(id, width, height, height_basis);
    }

    pub(super) fn size_float(&mut self, id: FrameId, basis: f32, height: Option<f32>) {
        self.size_atomic(id, basis, height);
    }

    pub(super) fn relative_offset(&self, id: FrameId, width: f32, height: Option<f32>) -> (f32, f32) {
        let style = &self.frame(id).style;
        let x = match (style.left.of(width), style.right.of(width)) {
            (Some(left), _) => left,
            (None, Some(right)) => -right,
            _ => 0.0,
        };
        let y = match (style.top.definite(height), style.bottom.definite(height)) {
            (Some(top), _) => top,
            (None, Some(bottom)) => -bottom,
            _ => 0.0,
        };
        (x, y)
    }
}
