use std::cmp::Ordering;
use std::rc::Rc;

use super::block::Margin;
use super::inline::{Line, Pieces};
use crate::css::{Display, Float, Position, SnapAlign, Style};
use crate::dom::NodeId;
use crate::motion::Slot;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct FrameId(pub u32);

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Point {
    pub x: f32,
    pub y: f32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Bounds {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

impl Bounds {
    pub fn right(&self) -> f32 {
        self.x + self.width
    }

    pub fn bottom(&self) -> f32 {
        self.y + self.height
    }

    pub fn contains(&self, x: f32, y: f32) -> bool {
        x >= self.x && x < self.right() && y >= self.y && y < self.bottom()
    }

    pub fn union(&self, other: &Self) -> Self {
        let (x, y) = (self.x.min(other.x), self.y.min(other.y));
        Self {
            x,
            y,
            width: self.right().max(other.right()) - x,
            height: self.bottom().max(other.bottom()) - y,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Source {
    Image(Rc<str>),
    Svg(NodeId),
    Window(NodeId),
    Film(NodeId),
    Surface(NodeId),
    Blank,
}

#[derive(Clone, Debug)]
pub struct Replaced {
    pub source: Source,
    pub width: Option<f32>,
    pub height: Option<f32>,
}

#[derive(Clone, Debug)]
pub enum Kind {
    Block,
    Inline,
    Text(Rc<str>),
    Break,
    Replaced(Replaced),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Marker {
    Disc,
    Circle,
    Square,
    Disclosure { is_open: bool },
    Text(String),
    Image(Rc<str>),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Asked {
    pub width: f32,
    pub height: Option<f32>,
    pub basis: Option<f32>,
    pub padding_basis: Option<f32>,
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Laid {
    pub asked: Asked,
    pub height: f32,
    pub after: Margin,
    pub is_inherited: bool,
}

#[derive(Clone, Debug)]
pub struct Frame {
    pub node: Option<NodeId>,
    pub anonymous: bool,
    pub slot: Option<Slot>,
    pub style: Rc<Style>,
    pub kind: Kind,
    pub parent: Option<FrameId>,
    pub children: Vec<FrameId>,
    pub holds_inline: bool,
    pub marker: Option<Marker>,
    pub span: (u32, u32),
    pub legend: Option<FrameId>,
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    pub place: Point,
    pub baseline: Option<f32>,
    pub lines: Vec<Line>,
    pub inner: Point,
    pub(super) sink: f32,
    pub(super) grid: Option<Box<super::grid::Lines>>,
    pub(super) padding_basis: Option<f32>,
    pub content_height: f32,
    pub(super) pieces: Option<Rc<Pieces>>,
    pub(super) intrinsic: Option<(f32, f32)>,
    pub(super) reach: Option<(u32, u32)>,
    pub(super) kept_from: Option<FrameId>,
    pub(super) hollow: Option<bool>,
    pub(super) opening: Option<(f32, Margin)>,
    pub(super) alone: Option<Laid>,
    pub(super) flowed: Option<Laid>,
}

impl Frame {
    pub fn new(node: Option<NodeId>, style: Rc<Style>, kind: Kind) -> Self {
        Self {
            node,
            anonymous: node.is_none(),
            slot: node.map(|_| Slot::Own),
            style,
            kind,
            parent: None,
            children: Vec::new(),
            holds_inline: false,
            marker: None,
            span: (1, 1),
            legend: None,
            x: 0.0,
            y: 0.0,
            width: 0.0,
            height: 0.0,
            place: Point::default(),
            baseline: None,
            lines: Vec::new(),
            inner: Point::default(),
            sink: 0.0,
            grid: None,
            padding_basis: None,
            content_height: 0.0,
            pieces: None,
            intrinsic: None,
            reach: None,
            kept_from: None,
            hollow: None,
            opening: None,
            alone: None,
            flowed: None,
        }
    }

    pub fn placed_lines(&self) -> impl DoubleEndedIterator<Item = Line> {
        self.lines.iter().map(|line| line.moved(self.inner))
    }

    pub fn content_box(&self) -> Bounds {
        let (outer, border, style) = (self.bounds(), self.style.border_widths(), &self.style);
        let across = border[1] + border[3] + style.padding_left.px + style.padding_right.px;
        let along = border[0] + border[2] + style.padding_top.px + style.padding_bottom.px;
        Bounds {
            x: outer.x + border[3] + style.padding_left.px,
            y: outer.y + border[0] + style.padding_top.px,
            width: (outer.width - across).max(0.0),
            height: (outer.height - along).max(0.0),
        }
    }

    pub fn is_floating(&self) -> bool {
        self.style.float != Float::None && !self.style.is_out_of_flow()
    }

    pub fn is_out(&self) -> bool {
        self.style.is_out_of_flow() || self.style.float != Float::None
    }

    pub fn is_blank_text(&self) -> bool {
        match &self.kind {
            Kind::Text(_) => !self.style.keeps_spaces() && self.is_only_spaces(),
            _ => false,
        }
    }

    pub fn is_only_spaces(&self) -> bool {
        matches!(&self.kind, Kind::Text(text) if text.bytes().all(|b| b.is_ascii_whitespace()))
    }

    pub fn is_inline_level(&self) -> bool {
        match self.kind {
            Kind::Text(_) | Kind::Break | Kind::Inline => true,
            _ => matches!(
                self.style.display,
                Display::Inline
                    | Display::InlineBlock
                    | Display::InlineFlex
                    | Display::InlineGrid
                    | Display::InlineTable
            ),
        }
    }

    pub fn is_table(&self) -> bool {
        matches!(self.style.display, Display::Table | Display::InlineTable) && self.is_container()
    }

    pub fn is_flex(&self) -> bool {
        matches!(self.style.display, Display::Flex | Display::InlineFlex) && self.is_container()
    }

    pub fn is_grid(&self) -> bool {
        matches!(self.style.display, Display::Grid | Display::InlineGrid) && self.is_container()
    }

    pub const fn is_container(&self) -> bool {
        matches!(self.kind, Kind::Block)
    }

    pub const fn is_replaced(&self) -> bool {
        matches!(self.kind, Kind::Replaced(_))
    }

    pub fn has_columns(&self) -> bool {
        (self.style.column_count.is_some_and(|n| n > 1) || self.style.column_width.is_some())
            && self.is_container()
            && matches!(
                self.style.display,
                Display::Block | Display::InlineBlock | Display::ListItem | Display::FlowRoot
            )
    }

    pub fn is_independent(&self) -> bool {
        self.is_out()
            || self.style.clips()
            || self.is_replaced()
            || self.has_columns()
            || !matches!(self.style.display, Display::Block | Display::ListItem | Display::Inline)
    }

    fn lowest_within(&self, frames: &[Frame]) -> f32 {
        let inside = self.children.iter().filter_map(|c| frames.get(c.0 as usize));
        inside
            .filter(|child| child.style.position != Position::Fixed)
            .map(|child| {
                let own = child.place.y + child.height;
                match child.style.clips() {
                    true => own,
                    false => own.max(child.lowest_within(frames)),
                }
            })
            .fold(f32::MIN, f32::max)
    }

    fn snap_points(&self, frames: &[Frame], area: Bounds, points: &mut Vec<f32>) {
        for child in self.children.iter().filter_map(|c| frames.get(c.0 as usize)) {
            let top = child.place.y - area.y;
            match child.style.snap_align {
                SnapAlign::None => {}
                SnapAlign::Start => points.push(top),
                SnapAlign::Center => points.push(top + (child.height - area.height) / 2.0),
                SnapAlign::End => points.push(top + child.height - area.height),
            }
            if !child.style.clips() {
                child.snap_points(frames, area, points);
            }
        }
    }

    pub fn snapped(&self, frames: &[Frame], from: i32, to: i32, onward: bool) -> i32 {
        let Some((area, content)) = self.scroll_box(frames).filter(|_| self.style.snaps) else {
            return to;
        };
        let room = (content - area.height).ceil() as i32;
        let mut points = Vec::new();
        self.snap_points(frames, area, &mut points);
        let places = points.iter().map(|p| (p.round() as i32).clamp(0, room));
        let ahead = |p: &i32| match to.cmp(&from) {
            _ if !onward => true,
            Ordering::Greater => *p >= to,
            Ordering::Less => *p <= to,
            Ordering::Equal => *p == from,
        };
        places.filter(ahead).min_by_key(|p| p.abs_diff(to)).unwrap_or(to)
    }

    pub fn scroll_box(&self, frames: &[Frame]) -> Option<(Bounds, f32)> {
        let style = &self.style;
        if !self.is_container() || !style.clips() || !style.scrolls() {
            return None;
        }
        let [top, right, bottom, left] = style.border_widths();
        let area = Bounds {
            x: self.place.x + left,
            y: self.place.y + top,
            width: (self.width - left - right).max(0.0),
            height: (self.height - top - bottom).max(0.0),
        };
        let content = self.content_height + style.padding_top.px + style.padding_bottom.px;
        let content = content.max(self.lowest_within(frames) - area.y + style.padding_bottom.px);
        (content > area.height + 1.0 && area.height > 0.0).then_some((area, content))
    }

    pub fn bounds(&self) -> Bounds {
        Bounds {
            x: self.place.x,
            y: self.place.y,
            width: self.width,
            height: self.height,
        }
    }
}
