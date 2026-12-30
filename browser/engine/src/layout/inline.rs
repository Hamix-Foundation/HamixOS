use std::rc::Rc;

use super::frame::{Frame, FrameId, Kind, Marker, Point};
use super::{Layouter, font_style};
use crate::css::{Position, Style, TextAlign, VerticalAlign};

pub const MARKER_GAP: f32 = 7.0;
const CLAMP_REACH: usize = 3;
const TAB_SPACES: f32 = 8.0;
const SLACK: f32 = 0.02;
const X_HEIGHT: f32 = 0.27;
const SUB_SHIFT: f32 = -0.2;
const SUPER_SHIFT: f32 = 0.35;
const ELLIPSIS: char = '…';

#[derive(Clone, Copy, Debug)]
pub enum Piece {
    Word {
        owner: FrameId,
        start: u32,
        end: u32,
        width: f32,
        breaks: bool,
    },
    Space {
        owner: FrameId,
        at: u32,
        width: f32,
        kept: bool,
        breaks: bool,
    },
    Newline(FrameId),
    Open(FrameId),
    Close(FrameId),
    Atomic(FrameId),
    Out(FrameId),
}

#[derive(Clone, Debug, Default)]
pub struct Pieces {
    pub text: String,
    pub list: Vec<Piece>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PartKind {
    Run { start: u32, end: u32, baseline: f32 },
    Span { first: bool, last: bool },
    Atom,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Part {
    pub owner: FrameId,
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    pub kind: PartKind,
}

#[derive(Clone, Debug, Default)]
pub struct Line {
    pub y: f32,
    pub height: f32,
    pub baseline: f32,
    pub parts: Vec<Part>,
    pub ellipsis: Option<(FrameId, f32)>,
}

impl Part {
    pub fn moved(&self, by: Point) -> Self {
        let mut part = *self;
        part.x += by.x;
        part.y += by.y;
        if let PartKind::Run { baseline, .. } = &mut part.kind {
            *baseline += by.y;
        }
        part
    }
}

impl Line {
    pub fn moved(&self, by: Point) -> Self {
        Self {
            y: self.y + by.y,
            parts: self.parts.iter().map(|p| p.moved(by)).collect(),
            ellipsis: self.ellipsis.map(|(owner, x)| (owner, x + by.x)),
            ..*self
        }
    }
}

#[derive(Clone, Copy)]
struct Placed {
    piece: usize,
    x: f32,
    width: f32,
    cut: Option<(u32, u32)>,
}

#[derive(Clone, Copy)]
struct Open {
    frame: FrameId,
    shift: f32,
    dx: f32,
    dy: f32,
    from: f32,
    first: bool,
    span: usize,
}

struct Flow {
    id: FrameId,
    pieces: Rc<Pieces>,
    left: f32,
    width: f32,
    wrap: f32,
    basis: Option<f32>,
    origin: (f32, f32),
    y: f32,
    cursor: f32,
    placed: Vec<Placed>,
    solid: bool,
    open: Vec<Open>,
    waiting: Vec<FrameId>,
    lines: Vec<Line>,
    indent: f32,
}

impl Flow {
    fn hanging_space(&self) -> f32 {
        self.placed
            .iter()
            .rev()
            .filter_map(|placed| match self.pieces.list[placed.piece] {
                Piece::Close(_) | Piece::Open(_) | Piece::Out(_) => None,
                Piece::Space { kept: false, width, .. } => Some(Some(width)),
                _ => Some(None),
            })
            .map_while(|space| space)
            .sum()
    }
}

fn is_wide(c: char) -> bool {
    matches!(c as u32, 0x2e80..=0xa4cf | 0xac00..=0xd7a3 | 0xf900..=0xfaff | 0xff00..=0xff60 | 0x1f300..=0x1faff | 0x20000..=0x3ffff)
}

struct Collector<'a> {
    pieces: Pieces,
    after_space: bool,
    fonts: &'a super::Fonts,
}

impl Collector<'_> {
    fn width(&self, style: &Style, text: &str) -> f32 {
        self.fonts
            .width(font_style(style), style.font_size, style.letter_spacing, text)
    }

    fn word(&mut self, owner: FrameId, style: &Style, word: &str) {
        let mut start = 0;
        let mut chars = word.char_indices().peekable();
        while let Some((i, c)) = chars.next() {
            let end = i + c.len_utf8();
            let next = chars.peek().map(|(_, n)| *n);
            let boundary = match next {
                None => true,
                Some(next) if style.break_all => next.is_alphanumeric(),
                Some(next) => {
                    let after_mark = matches!(c, '-' | '–' | '—' | '/' | '?' | '\u{ad}' | '\u{200b}')
                        && next.is_alphabetic()
                        && i > start;
                    after_mark || matches!(c, '\u{200b}') || is_wide(c) || is_wide(next)
                }
            };
            if !boundary {
                continue;
            }
            let part = &word[start..end];
            let visible = part.trim_end_matches(['\u{200b}', '\u{ad}']);
            let width = self.width(style, visible);
            let from = self.pieces.text.len() as u32;
            self.pieces.text.push_str(visible);
            self.pieces.list.push(Piece::Word {
                owner,
                start: from,
                end: self.pieces.text.len() as u32,
                width,
                breaks: (next.is_some() || c == '\u{200b}') && style.wraps(),
            });
            start = end;
        }
        self.after_space = false;
    }

    fn space(&mut self, owner: FrameId, style: &Style, count: f32, kept: bool) {
        let width = (self.width(style, " ") + style.word_spacing) * count;
        let at = self.pieces.text.len() as u32;
        self.pieces.text.push(' ');
        self.pieces.list.push(Piece::Space {
            owner,
            at,
            width,
            kept,
            breaks: style.wraps(),
        });
        self.after_space = !kept;
    }

    fn text(&mut self, owner: FrameId, style: &Style, text: &str) {
        use crate::css::WhiteSpace;
        let keeps = style.keeps_spaces();
        let keeps_newlines = keeps || style.white_space == WhiteSpace::PreLine;
        let mut rest = text;
        while let Some(c) = rest.chars().next() {
            if !matches!(c, ' ' | '\t' | '\n' | '\r' | '\u{c}') {
                let end = rest.find([' ', '\t', '\n', '\r', '\u{c}']).unwrap_or(rest.len());
                self.word(owner, style, &rest[..end]);
                rest = &rest[end..];
                continue;
            }
            rest = &rest[c.len_utf8()..];
            match c {
                '\n' if keeps_newlines => {
                    self.pieces.list.push(Piece::Newline(owner));
                    self.after_space = true;
                }
                '\t' if keeps => self.space(owner, style, TAB_SPACES, true),
                ' ' if keeps => self.space(owner, style, 1.0, true),
                '\r' if keeps => {}
                _ if !self.after_space => self.space(owner, style, 1.0, false),
                _ => {}
            }
        }
    }
}

struct Metrics {
    above: f32,
    below: f32,
}

impl Layouter<'_> {
    fn collect(&self, id: FrameId, out: &mut Collector) {
        for child in &self.frame(id).children {
            let frame = self.frame(*child);
            match &frame.kind {
                _ if frame.is_out() => out.pieces.list.push(Piece::Out(*child)),
                Kind::Text(text) => out.text(*child, &frame.style, text),
                Kind::Break => {
                    out.pieces.list.push(Piece::Newline(*child));
                    out.after_space = true;
                }
                Kind::Inline => {
                    out.pieces.list.push(Piece::Open(*child));
                    self.collect(*child, out);
                    out.pieces.list.push(Piece::Close(*child));
                }
                Kind::Block | Kind::Replaced(_) => {
                    out.pieces.list.push(Piece::Atomic(*child));
                    out.after_space = false;
                }
            }
        }
    }

    pub(super) fn pieces(&mut self, id: FrameId) -> Rc<Pieces> {
        if let Some(pieces) = &self.frame(id).pieces {
            return pieces.clone();
        }
        let mut collector = Collector {
            pieces: Pieces::default(),
            after_space: true,
            fonts: self.fonts,
        };
        self.collect(id, &mut collector);
        collector.pieces.text.shrink_to_fit();
        collector.pieces.list.shrink_to_fit();
        let pieces = Rc::new(collector.pieces);
        self.frame_mut(id).pieces = Some(pieces.clone());
        pieces
    }

    fn edge(&self, id: FrameId, opening: bool, basis: f32) -> f32 {
        let style = &self.frame(id).style;
        let [_, right, _, left] = style.border_widths();
        match opening {
            true => style.margin_left.of(basis).unwrap_or(0.0) + left + style.padding_left.of(basis),
            false => style.margin_right.of(basis).unwrap_or(0.0) + right + style.padding_right.of(basis),
        }
    }

    pub(super) fn inline_intrinsic(&mut self, id: FrameId) -> (f32, f32) {
        let pieces = self.pieces(id);
        let (mut min, mut max) = (0f32, 0f32);
        let (mut group, mut line, mut space, mut floats) = (0f32, 0f32, 0f32, 0f32);
        for piece in &pieces.list {
            match piece {
                Piece::Word {
                    owner, width, breaks, ..
                } => {
                    line += space + width;
                    space = 0.0;
                    group += width;
                    if self.frame(*owner).style.break_all {
                        group = group.min(self.frame(*owner).style.font_size);
                    }
                    min = min.max(group);
                    if *breaks {
                        group = 0.0;
                    }
                }
                Piece::Space {
                    width, breaks, kept, ..
                } => {
                    match kept {
                        true => line += width,
                        false => space = *width,
                    }
                    match breaks {
                        true => group = 0.0,
                        false => group += width,
                    }
                }
                Piece::Newline(_) => {
                    max = max.max(line);
                    (line, group, space) = (0.0, 0.0, 0.0);
                }
                Piece::Open(owner) | Piece::Close(owner) => {
                    let edge = self.edge(*owner, matches!(piece, Piece::Open(_)), 0.0);
                    line += edge;
                    group += edge;
                    min = min.max(group);
                }
                Piece::Atomic(child) => {
                    let (low, high) = self.outer_intrinsic(*child);
                    line += space + high;
                    space = 0.0;
                    match self.frame(id).style.wraps() {
                        true => {
                            min = min.max(low);
                            group = 0.0;
                        }
                        false => {
                            group += low;
                            min = min.max(group);
                        }
                    }
                }
                Piece::Out(child) if self.frame(*child).is_floating() => {
                    let (low, high) = self.outer_intrinsic(*child);
                    min = min.max(low);
                    floats += high;
                }
                Piece::Out(_) => {}
            }
        }
        (min, max.max(line) + floats)
    }

    pub(super) fn has_inline_content(&mut self, id: FrameId) -> bool {
        self.pieces(id).list.iter().any(|p| match p {
            Piece::Word { .. } | Piece::Atomic(_) | Piece::Newline(_) => true,
            Piece::Space { kept, .. } => *kept,
            Piece::Open(owner) | Piece::Close(owner) => self.edge(*owner, matches!(p, Piece::Open(_)), 0.0) != 0.0,
            Piece::Out(_) => false,
        })
    }

    pub(super) fn inline_flow(
        &mut self,
        id: FrameId,
        place: (f32, f32),
        width: f32,
        origin: (f32, f32),
        basis: Option<f32>,
    ) -> f32 {
        const MAX_BALANCED: usize = 8;
        const STEPS: usize = 7;
        let height = self.wrapped_flow(id, place, (width, width), origin, basis);
        let count = self.frame(id).lines.len();
        let is_plain = |p: &Piece| !matches!(p, Piece::Out(_));
        let is_balanced = self.frame(id).style.balanced
            && (2..=MAX_BALANCED).contains(&count)
            && self.floats().is_empty()
            && self.pieces(id).list.iter().all(is_plain);
        if !is_balanced {
            return height;
        }
        let (mut low, mut high) = (width / count as f32, width);
        for _ in 0..STEPS {
            let middle = (low + high) / 2.0;
            self.wrapped_flow(id, place, (width, middle), origin, basis);
            match self.frame(id).lines.len() > count {
                true => low = middle,
                false => high = middle,
            }
        }
        self.wrapped_flow(id, place, (width, high), origin, basis)
    }

    fn line_limit(&self, id: FrameId) -> Option<u32> {
        let mut at = Some(id);
        for _ in 0..CLAMP_REACH {
            let frame = self.frame(at?);
            if frame.style.line_clamp.is_some() {
                return frame.style.line_clamp.filter(|_| frame.style.clips());
            }
            at = frame
                .parent
                .filter(|_| frame.is_container() && !frame.style.is_out_of_flow());
        }
        None
    }

    fn wrapped_flow(
        &mut self,
        id: FrameId,
        (left, top): (f32, f32),
        (width, wrap): (f32, f32),
        origin: (f32, f32),
        basis: Option<f32>,
    ) -> f32 {
        let pieces = self.pieces(id);
        let indent = self.frame(id).style.text_indent.of(width) + marker_room(self.fonts, self.frame(id));
        for piece in &pieces.list {
            if let Piece::Atomic(child) = piece {
                self.size_atomic(*child, width, basis);
            }
        }
        let mut flow = Flow {
            id,
            pieces: pieces.clone(),
            left,
            width,
            wrap,
            basis,
            origin,
            y: top,
            cursor: indent,
            placed: Vec::new(),
            solid: false,
            open: Vec::new(),
            waiting: Vec::new(),
            lines: Vec::new(),
            indent,
        };
        let count = pieces.list.len();
        let mut at = 0;
        while at < count {
            let end = self.group_end(&pieces, at);
            self.place_group(&mut flow, at, end);
            at = end;
        }
        if !flow.placed.is_empty() {
            self.finish_line(&mut flow, true);
        }
        self.settle_waiting(&mut flow);
        let mut bottom = flow.y;
        if let Some(limit) = self.line_limit(id)
            && flow.lines.len() > limit as usize
        {
            flow.lines.truncate(limit as usize);
            if let Some(last) = flow.lines.last_mut() {
                bottom = last.y + last.height;
                self.cut_line(last, id, left + width, true);
            }
        }
        let style = self.frame(id).style.clone();
        if style.ellipsis && style.clips() {
            for line in &mut flow.lines {
                self.cut_line(line, id, left + width, false);
            }
        }
        flow.lines.shrink_to_fit();
        self.frame_mut(id).lines = flow.lines;
        bottom - top
    }

    fn cut_line(&self, line: &mut Line, id: FrameId, right: f32, always: bool) {
        let style = &self.frame(id).style;
        let end = line.parts.iter().map(|p| p.x + p.width).fold(0.0, f32::max);
        if !always && end <= right + 1.0 {
            return;
        }
        let mark = self.fonts.width(
            font_style(style),
            style.font_size,
            0.0,
            ELLIPSIS.encode_utf8(&mut [0; 4]),
        );
        let limit = right - mark;
        let mut at = end.min(limit);
        let Some(pieces) = &self.frame(id).pieces else {
            return;
        };
        line.parts.retain(|p| p.x < limit);
        for part in &mut line.parts {
            if part.x + part.width <= limit {
                continue;
            }
            match &mut part.kind {
                PartKind::Run { start, end, .. } => {
                    let style = &self.frame(part.owner).style;
                    let text = &pieces.text[*start as usize..*end as usize];
                    let (length, width) = self.fitting(style, text, limit - part.x);
                    *end = *start + length as u32;
                    part.width = width;
                    at = part.x + width;
                }
                _ => part.width = limit - part.x,
            }
        }
        line.ellipsis = Some((id, at));
    }

    fn fitting(&self, style: &Style, text: &str, room: f32) -> (usize, f32) {
        let face = font_style(style);
        let mut width = 0.0;
        for (i, c) in text.char_indices() {
            let next = self
                .fonts
                .width(face, style.font_size, style.letter_spacing, c.encode_utf8(&mut [0; 4]));
            if width + next > room {
                return (i, width);
            }
            width += next;
        }
        (text.len(), width)
    }

    fn group_end(&self, pieces: &Pieces, start: usize) -> usize {
        let list = &pieces.list;
        let mut at = start;
        let mut any = false;
        while at < list.len() {
            let ends = match &list[at] {
                Piece::Word { breaks, .. } | Piece::Space { breaks, .. } => {
                    any = true;
                    *breaks
                }
                Piece::Newline(_) => true,
                Piece::Atomic(child) => {
                    let wraps = self.frame(*child).parent.is_none_or(|p| self.frame(p).style.wraps());
                    if any && wraps {
                        return at;
                    }
                    any = true;
                    wraps && !matches!(list.get(at + 1), Some(Piece::Space { .. }))
                }
                Piece::Open(_) | Piece::Close(_) | Piece::Out(_) => false,
            };
            at += 1;
            if ends {
                while matches!(list.get(at), Some(Piece::Close(_))) {
                    at += 1;
                }
                return at;
            }
        }
        at
    }

    fn limits(&self, flow: &Flow, y: f32) -> (f32, f32) {
        let (from, to) = (flow.origin.0 + flow.left, flow.origin.0 + flow.left + flow.width);
        let floats = self.floats();
        let (l, r) = floats.edges(flow.origin.1 + y, 1.0, from, to);
        (l - flow.origin.0, r - flow.origin.0)
    }

    fn piece_width(&self, piece: &Piece, basis: f32) -> f32 {
        match piece {
            Piece::Word { width, .. } | Piece::Space { width, .. } => *width,
            Piece::Open(owner) => self.edge(*owner, true, basis),
            Piece::Close(owner) => self.edge(*owner, false, basis),
            Piece::Atomic(child) => {
                let frame = self.frame(*child);
                frame.width + self.side_margins(*child, basis)
            }
            Piece::Newline(_) | Piece::Out(_) => 0.0,
        }
    }

    fn place_group(&mut self, flow: &mut Flow, start: usize, end: usize) {
        let pieces = flow.pieces.clone();
        let mut width = 0.0;
        for piece in &pieces.list[start..end] {
            if let Piece::Out(child) = piece {
                self.meet_out(flow, *child);
            }
            if !matches!(piece, Piece::Space { .. }) || width > 0.0 {
                width += self.piece_width(piece, flow.width);
            }
        }
        let trailing = pieces.list[start..end]
            .iter()
            .rev()
            .find(|p| !matches!(p, Piece::Close(_)))
            .map_or(0.0, |p| match p {
                Piece::Space { width, .. } => *width,
                _ => 0.0,
            });
        let needed = width - trailing;
        let (l, r) = self.limits(flow, flow.y);
        if flow.solid && flow.cursor + needed > (r - l).min(flow.wrap) + SLACK && needed > 0.0 {
            self.finish_line(flow, false);
        }
        if !flow.solid {
            let mut tries = 0;
            loop {
                let (l, r) = self.limits(flow, flow.y);
                let narrowed = r - l < flow.width - SLACK;
                if flow.cursor + needed <= r - l + SLACK || !narrowed || tries > 200 {
                    break;
                }
                let Some(next) = self.floats().next_edge(flow.origin.1 + flow.y) else {
                    break;
                };
                flow.y = next - flow.origin.1;
                tries += 1;
            }
        }
        for index in start..end {
            self.place_piece(flow, index);
        }
    }

    fn place_piece(&mut self, flow: &mut Flow, index: usize) {
        let piece = flow.pieces.list[index];
        let mut width = self.piece_width(&piece, flow.width);
        match piece {
            Piece::Space { kept, .. } if !flow.solid && !kept => return,
            Piece::Newline(_) => {
                flow.placed.push(Placed {
                    piece: index,
                    x: flow.cursor,
                    width: 0.0,
                    cut: None,
                });
                return self.finish_line(flow, true);
            }
            Piece::Word { owner, start, end, .. } => {
                let style = self.frame(owner).style.clone();
                let (l, r) = self.limits(flow, flow.y);
                if style.break_words && style.wraps() && width > r - l + SLACK {
                    return self.place_broken(flow, index, &style, (start, end));
                }
                flow.solid = true;
            }
            Piece::Atomic(_) => flow.solid = true,
            Piece::Space { .. } => flow.solid = true,
            Piece::Open(_) | Piece::Close(_) => flow.solid |= width > 0.0,
            Piece::Out(child) => {
                if !self.frame(child).is_floating() {
                    let (l, _) = self.limits(flow, flow.y);
                    let starts_a_line = self.frame(child).style.block_level && flow.solid;
                    let (x, y) = match starts_a_line {
                        true => (l, flow.y + self.frame(flow.id).style.line_height_px()),
                        false => (l + flow.cursor, flow.y),
                    };
                    let frame = self.frame_mut(child);
                    (frame.x, frame.y) = (x, y);
                }
                width = 0.0;
            }
        }
        flow.placed.push(Placed {
            piece: index,
            x: flow.cursor,
            width,
            cut: None,
        });
        flow.cursor += width;
    }

    fn place_broken(&mut self, flow: &mut Flow, index: usize, style: &Style, (start, end): (u32, u32)) {
        let pieces = flow.pieces.clone();
        let mut from = start as usize;
        let end = end as usize;
        while from < end {
            let (l, r) = self.limits(flow, flow.y);
            let (mut length, mut width) = self.fitting(style, &pieces.text[from..end], r - l - flow.cursor);
            if length == 0 {
                if flow.solid {
                    self.finish_line(flow, false);
                    continue;
                }
                length = pieces.text[from..].chars().next().map_or(1, char::len_utf8);
                width = style.font_size;
            }
            flow.placed.push(Placed {
                piece: index,
                x: flow.cursor,
                width,
                cut: Some((from as u32, (from + length) as u32)),
            });
            flow.cursor += width;
            flow.solid = true;
            from += length;
            if from < end {
                self.finish_line(flow, false);
            }
        }
    }

    fn meet_out(&mut self, flow: &mut Flow, child: FrameId) {
        if !self.frame(child).is_floating() {
            return;
        }
        self.size_float(child, flow.width, flow.basis);
        let (l, r) = self.limits(flow, flow.y);
        let width = self.frame(child).width + self.side_margins(child, flow.width);
        match flow.solid && flow.cursor - flow.hanging_space() + width > r - l + SLACK {
            true => flow.waiting.push(child),
            false => self.put_float(flow, child),
        }
    }

    fn put_float(&mut self, flow: &Flow, child: FrameId) {
        self.place_float(child, (flow.left, flow.y), flow.width, flow.origin);
    }

    fn settle_waiting(&mut self, flow: &mut Flow) {
        for child in std::mem::take(&mut flow.waiting) {
            self.put_float(flow, child);
        }
    }

    pub(super) fn text_metrics(&self, style: &Style) -> (f32, f32) {
        self.fonts.metrics(font_style(style), style.font_size)
    }

    fn leaded(&self, style: &Style) -> Metrics {
        let (ascent, descent) = self.text_metrics(style);
        let half = (style.line_height_px() - ascent - descent) / 2.0;
        Metrics {
            above: ascent + half,
            below: descent + half,
        }
    }

    fn align_shift(&self, style: &Style, parent: &Style, own: &Metrics) -> f32 {
        let (ascent, descent) = self.text_metrics(parent);
        match style.vertical_align {
            VerticalAlign::Baseline | VerticalAlign::Top | VerticalAlign::Bottom => 0.0,
            VerticalAlign::Sub => SUB_SHIFT * parent.font_size,
            VerticalAlign::Super => SUPER_SHIFT * parent.font_size,
            VerticalAlign::Middle => X_HEIGHT * parent.font_size - (own.above - own.below) / 2.0,
            VerticalAlign::TextTop => ascent - own.above,
            VerticalAlign::TextBottom => own.below - descent,
            VerticalAlign::Shift(by) => by.of(style.line_height_px()),
        }
    }

    fn atomic_metrics(&self, frame: &Frame, basis: f32) -> Metrics {
        let margin = |s: crate::css::Size| s.of(basis).unwrap_or(0.0);
        let (top, bottom) = (margin(frame.style.margin_top), margin(frame.style.margin_bottom));
        let clipped = frame.style.clips() && !frame.is_replaced() && !frame.style.is_out_of_flow();
        match frame.baseline.filter(|_| {
            !clipped
                || frame.style.overflow_y == crate::css::Overflow::Hidden
                    && frame.node.is_some_and(|n| self.document.is(n, "input"))
        }) {
            Some(baseline) => Metrics {
                above: top + baseline,
                below: frame.height - baseline + bottom,
            },
            None => Metrics {
                above: top + frame.height + bottom,
                below: 0.0,
            },
        }
    }

    fn finish_line(&mut self, flow: &mut Flow, forced: bool) {
        let pieces = flow.pieces.clone();
        let mut placed = std::mem::take(&mut flow.placed);
        while let Some(last) = placed.iter().rposition(|p| {
            !matches!(
                pieces.list[p.piece],
                Piece::Close(_) | Piece::Open(_) | Piece::Out(_) | Piece::Newline(_)
            )
        }) {
            match pieces.list[placed[last].piece] {
                Piece::Space { kept, width, .. } if !kept || !forced => {
                    placed.remove(last);
                    flow.cursor -= width;
                    placed[last..].iter_mut().for_each(|p| p.x -= width);
                }
                _ => break,
            }
        }
        let root = self.frame(flow.id).style.clone();
        let strut = self.leaded(&root);
        let (mut above, mut below) = (strut.above, strut.below);
        let mut edge_heights = 0f32;
        let empty = !flow.solid && !placed.iter().any(|p| matches!(pieces.list[p.piece], Piece::Newline(_)));
        let mut shifts: Vec<f32> = Vec::with_capacity(placed.len());
        let mut stack: Vec<(FrameId, f32)> = flow.open.iter().map(|o| (o.frame, o.shift)).collect();
        for (frame, shift) in &stack {
            let metrics = self.leaded(&self.frame(*frame).style);
            above = above.max(metrics.above + shift);
            below = below.max(metrics.below - shift);
        }
        for item in &placed {
            let parent = stack.last().copied();
            let parent_style = parent.map_or(root.clone(), |(id, _)| self.frame(id).style.clone());
            let base = parent.map_or(0.0, |(_, shift)| shift);
            let mut shift = base;
            match pieces.list[item.piece] {
                Piece::Open(owner) => {
                    let style = &self.frame(owner).style;
                    let metrics = self.leaded(style);
                    shift = base + self.align_shift(style, &parent_style, &metrics);
                    above = above.max(metrics.above + shift);
                    below = below.max(metrics.below - shift);
                    stack.push((owner, shift));
                }
                Piece::Close(_) => {
                    stack.pop();
                }
                Piece::Atomic(child) => {
                    let frame = self.frame(child);
                    let metrics = self.atomic_metrics(frame, flow.width);
                    if matches!(frame.style.vertical_align, VerticalAlign::Top | VerticalAlign::Bottom) {
                        edge_heights = edge_heights.max(metrics.above + metrics.below);
                    } else {
                        shift = base + self.align_shift(&frame.style, &parent_style, &metrics);
                        above = above.max(metrics.above + shift);
                        below = below.max(metrics.below - shift);
                    }
                }
                _ => {}
            }
            shifts.push(shift);
        }
        let height = if empty { 0.0 } else { (above + below).max(edge_heights) };
        let (l, r) = self.limits(flow, flow.y);
        let room = r - l - flow.cursor;
        let align = match (root.text_align, root.direction) {
            (TextAlign::Start, crate::css::Direction::Rtl) => TextAlign::Right,
            (TextAlign::End, crate::css::Direction::Rtl) => TextAlign::Left,
            (align, _) => align,
        };
        let mut offset = l + match align {
            TextAlign::Center | TextAlign::LegacyCenter => (room / 2.0).max(0.0),
            TextAlign::Right | TextAlign::End => room.max(0.0),
            _ => 0.0,
        };
        let gaps = placed
            .iter()
            .filter(|p| matches!(pieces.list[p.piece], Piece::Space { .. }))
            .count();
        let stretch = match align == TextAlign::Justify && !forced && gaps > 0 && room > 0.0 {
            true => room / gaps as f32,
            false => 0.0,
        };
        let baseline = flow.y + above;
        let mut spans: Vec<Part> = Vec::new();
        let mut parts: Vec<Part> = Vec::new();
        for (i, open) in flow.open.iter_mut().enumerate() {
            open.from = offset;
            open.first = false;
            open.span = i;
        }
        for open in &flow.open {
            spans.push(self.span_part(open, baseline));
        }
        for (item, shift) in placed.iter().zip(&shifts) {
            let x = offset + item.x;
            let (dx, dy) = flow.open.last().map_or((0.0, 0.0), |o| (o.dx, o.dy));
            let mut run = |owner: FrameId, start: u32, end: u32, width: f32| {
                if let Some(Part {
                    owner: last,
                    x: from,
                    width: total,
                    kind: PartKind::Run { end: until, .. },
                    ..
                }) = parts.last_mut()
                    && *last == owner
                    && *until == start
                    && stretch == 0.0
                    && self.frame(owner).style.word_spacing == 0.0
                    && (*from + *total - x - dx).abs() < 0.5
                {
                    *until = end;
                    *total += width;
                    return;
                }
                let style = &self.frame(owner).style;
                let (ascent, descent) = self.text_metrics(style);
                parts.push(Part {
                    owner,
                    x: x + dx,
                    y: baseline - shift - ascent + dy,
                    width,
                    height: ascent + descent,
                    kind: PartKind::Run {
                        start,
                        end,
                        baseline: baseline - shift + dy,
                    },
                });
            };
            match pieces.list[item.piece] {
                Piece::Word { owner, start, end, .. } => {
                    let (start, end) = item.cut.unwrap_or((start, end));
                    if end > start {
                        run(owner, start, end, item.width);
                    }
                }
                Piece::Space { owner, at, .. } => {
                    run(owner, at, at + 1, item.width);
                    offset += stretch;
                }
                Piece::Open(owner) => {
                    let style = &self.frame(owner).style;
                    let margin = style.margin_left.of(flow.width).unwrap_or(0.0);
                    let (mut dx, mut dy) = (dx, dy);
                    if style.position == Position::Relative {
                        let (x, y) = self.relative_offset(owner, flow.width, None);
                        dx += x;
                        dy += y;
                    }
                    let open = Open {
                        frame: owner,
                        shift: *shift,
                        dx,
                        dy,
                        from: x + margin,
                        first: true,
                        span: spans.len(),
                    };
                    spans.push(self.span_part(&open, baseline));
                    flow.open.push(open);
                }
                Piece::Close(owner) => {
                    if let Some(open) = flow.open.pop() {
                        let margin = self.frame(owner).style.margin_right.of(flow.width).unwrap_or(0.0);
                        let span = &mut spans[open.span];
                        span.width = (x + item.width - margin - open.from).max(0.0);
                        span.kind = PartKind::Span {
                            first: open.first,
                            last: true,
                        };
                    }
                }
                Piece::Atomic(child) => {
                    let frame = self.frame(child);
                    let metrics = self.atomic_metrics(frame, flow.width);
                    let margin = |s: crate::css::Size| s.of(flow.width).unwrap_or(0.0);
                    let top = match frame.style.vertical_align {
                        VerticalAlign::Top => flow.y,
                        VerticalAlign::Bottom => flow.y + height - metrics.above - metrics.below,
                        _ => baseline - shift - metrics.above,
                    };
                    let place = (
                        x + dx + margin(frame.style.margin_left),
                        top + dy + margin(frame.style.margin_top),
                    );
                    parts.push(Part {
                        owner: child,
                        x: place.0,
                        y: place.1,
                        width: frame.width,
                        height: frame.height,
                        kind: PartKind::Atom,
                    });
                    let frame = self.frame_mut(child);
                    (frame.x, frame.y) = place;
                }
                Piece::Newline(_) | Piece::Out(_) => {}
            }
        }
        let end = offset + flow.cursor;
        for open in &flow.open {
            spans[open.span].width = (end - open.from).max(0.0);
        }
        if !empty {
            spans.reserve_exact(parts.len());
            spans.append(&mut parts);
            spans.shrink_to_fit();
            flow.lines.push(Line {
                y: flow.y,
                height,
                baseline: above,
                parts: spans,
                ellipsis: None,
            });
        }
        flow.y += height;
        flow.cursor = 0.0;
        flow.solid = false;
        flow.indent = 0.0;
        self.settle_waiting(flow);
        if let Some(Piece::Newline(owner)) = placed.last().map(|p| pieces.list[p.piece]) {
            self.clear_after(flow, owner);
        }
    }

    fn clear_after(&self, flow: &mut Flow, owner: FrameId) {
        let clear = self.frame(owner).style.clear;
        if let Some(bottom) = self.floats().cleared(clear) {
            flow.y = flow.y.max(bottom - flow.origin.1);
        }
    }

    fn span_part(&self, open: &Open, baseline: f32) -> Part {
        let style = &self.frame(open.frame).style;
        let (ascent, descent) = self.text_metrics(style);
        let [top, _, bottom, _] = style.border_widths();
        let (above, below) = (top + style.padding_top.px, bottom + style.padding_bottom.px);
        Part {
            owner: open.frame,
            x: open.from + open.dx,
            y: baseline - open.shift - ascent - above + open.dy,
            width: 0.0,
            height: ascent + descent + above + below,
            kind: PartKind::Span {
                first: open.first,
                last: false,
            },
        }
    }
}

pub fn marker_room(fonts: &super::Fonts, frame: &Frame) -> f32 {
    let style = &frame.style;
    match &frame.marker {
        Some(Marker::Text(text)) if style.list_inside => {
            fonts.width(font_style(style), style.font_size, 0.0, text) + MARKER_GAP
        }
        Some(_) if style.list_inside => style.font_size.max(MARKER_GAP * 2.0),
        _ => 0.0,
    }
}
