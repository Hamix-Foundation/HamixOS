use super::Layouter;
use super::flex::distribute;
use super::frame::FrameId;
use super::sizing::{HUGE, insets};
use crate::atom::{Atom, QuickSet};
use crate::css::{Align, Breadth, Extent, GridFlow, GridLine, Size, Style, Track, TrackItem};

const MAX_TRACKS: usize = 1000;

#[derive(Clone, Debug)]
struct Names {
    lines: Vec<(Atom, i32)>,
    count: i32,
}

#[derive(Clone, Copy, Debug)]
struct Item {
    id: FrameId,
    row: usize,
    column: usize,
    rows: usize,
    columns: usize,
}

#[derive(Clone, Debug)]
pub(super) struct Shared {
    columns: Vec<f32>,
    gap: f32,
}

#[derive(Clone, Debug)]
struct Placing {
    names: Names,
    tracks: Vec<(f32, f32)>,
}

impl Placing {
    fn new(names: Names, offset: f32, starts: &[f32], sizes: &[f32]) -> Self {
        let tracks = starts
            .iter()
            .zip(sizes)
            .map(|(at, size)| (offset + at, offset + at + size));
        Self {
            names,
            tracks: tracks.collect(),
        }
    }

    fn narrow(&self, start: GridLine, end: GridLine, edges: (f32, f32)) -> (f32, f32) {
        let at = |line: i32| usize::try_from(line - 1).unwrap_or(0);
        let from = self.names.line(start, false).and_then(|line| {
            let track = self.tracks.get(at(line)).map(|t| t.0);
            track.or_else(|| self.tracks.last().map(|t| t.1))
        });
        let to = self.names.line(end, true).and_then(|line| {
            let track = at(line).checked_sub(1).and_then(|before| self.tracks.get(before));
            track.map(|t| t.1).or_else(|| self.tracks.first().map(|t| t.0))
        });
        let from = from.unwrap_or(edges.0);
        (from, (to.unwrap_or(edges.1) - from).max(0.0))
    }
}

#[derive(Clone, Debug)]
pub(super) struct Lines {
    columns: Placing,
    rows: Placing,
}

impl Lines {
    pub(super) fn area(&self, style: &Style, padded: (f32, f32, f32, f32)) -> (f32, f32, f32, f32) {
        let (left, top, width, height) = padded;
        let (x, width) = self
            .columns
            .narrow(style.grid_column_start, style.grid_column_end, (left, left + width));
        let (y, height) = self
            .rows
            .narrow(style.grid_row_start, style.grid_row_end, (top, top + height));
        (x, y, width, height)
    }
}

struct Axis {
    tracks: Vec<Track>,
    collapsible: std::ops::Range<usize>,
}

fn explicit(items: &[TrackItem], room: Option<f32>, gap: f32) -> (Axis, Vec<(Atom, i32)>) {
    let size = |t: &Track| match (t.max, t.min) {
        (Breadth::Extent(e), _) | (_, Breadth::Extent(e)) => e.of(room.unwrap_or(0.0)).max(1.0),
        _ => 1.0,
    };
    let fixed: f32 = items
        .iter()
        .map(|i| match i {
            TrackItem::Track(t) => size(t) + gap,
            _ => 0.0,
        })
        .sum();
    let mut axis = Axis {
        tracks: Vec::new(),
        collapsible: 0..0,
    };
    let mut names = Vec::new();
    for item in items {
        match item {
            TrackItem::Track(track) => axis.tracks.push(*track),
            TrackItem::Names(list) => names.extend(list.iter().map(|n| (*n, axis.tracks.len() as i32 + 1))),
            TrackItem::AutoRepeat { fit, tracks } => {
                let one: f32 = tracks.iter().map(|t| size(t) + gap).sum();
                let times = match room {
                    Some(room) if one > 0.0 => ((room + gap - fixed) / one + 0.001).floor().max(1.0) as usize,
                    _ => 1,
                };
                let start = axis.tracks.len();
                for _ in 0..times.min(MAX_TRACKS / tracks.len().max(1)) {
                    axis.tracks.extend(tracks);
                }
                if *fit {
                    axis.collapsible = start..axis.tracks.len();
                }
            }
        }
    }
    axis.tracks.truncate(MAX_TRACKS);
    (axis, names)
}

impl Names {
    fn find(&self, name: Atom, end: bool) -> Option<i32> {
        let suffix = if end { "-end" } else { "-start" };
        let full = format!("{name}{suffix}");
        let area = self.lines.iter().find(|(n, _)| *n == full.as_str());
        area.or_else(|| self.lines.iter().find(|(n, _)| *n == name))
            .map(|(_, l)| *l)
    }

    fn line(&self, line: GridLine, end: bool) -> Option<i32> {
        match line {
            GridLine::Line(n) if n > 0 => Some(n),
            GridLine::Line(n) if n < 0 => Some((self.count + 2 + n).max(1)),
            GridLine::Name(name) => self.find(name, end),
            _ => None,
        }
    }

    fn resolve(&self, start: GridLine, end: GridLine) -> (Option<usize>, usize) {
        let span = |l: GridLine| match l {
            GridLine::Span(n) => Some(n as i32),
            _ => None,
        };
        let (from, to) = (self.line(start, false), self.line(end, true));
        let (from, length) = match (from, to) {
            (Some(a), Some(b)) if b > a => (Some(a), b - a),
            (Some(a), Some(b)) if b < a => (Some(b), a - b),
            (Some(a), _) => (Some(a), span(end).unwrap_or(1)),
            (None, Some(b)) => {
                let length = span(start).unwrap_or(1);
                (Some((b - length).max(1)), length)
            }
            (None, None) => (None, span(start).or(span(end)).unwrap_or(1)),
        };
        let limit = MAX_TRACKS as i32;
        (
            from.map(|f| (f.min(limit) - 1) as usize),
            length.clamp(1, limit) as usize,
        )
    }
}

fn area_names(style: &Style, rows: bool) -> Vec<(Atom, i32)> {
    let mut out: Vec<(Atom, i32)> = Vec::new();
    let mut spans: Vec<(Atom, i32, i32)> = Vec::new();
    for (r, row) in style.grid_areas.iter().enumerate() {
        for (c, name) in row.iter().enumerate().filter(|(_, n)| ***n != *".") {
            let at = if rows { r } else { c } as i32 + 1;
            match spans.iter_mut().find(|(n, ..)| n == name) {
                Some((_, from, to)) => (*from, *to) = ((*from).min(at), (*to).max(at + 1)),
                None => spans.push((*name, at, at + 1)),
            }
        }
    }
    for (name, from, to) in spans {
        out.push((Atom::new(&format!("{name}-start")), from));
        out.push((Atom::new(&format!("{name}-end")), to));
    }
    out
}

fn starting(track: &Track, room: Option<f32>) -> (f32, f32) {
    let base = match track.min {
        Breadth::Extent(e) if room.is_some() || !e.is_relative() => e.of(room.unwrap_or(0.0)),
        _ => 0.0,
    };
    let limit = match track.max {
        Breadth::Extent(e) if room.is_some() || !e.is_relative() => e.of(room.unwrap_or(0.0)).max(base),
        _ => HUGE,
    };
    (base, limit)
}

struct Wish {
    at: usize,
    span: usize,
    min: f32,
    max: f32,
}

fn size_tracks(tracks: &[Track], wishes: &mut [Wish], room: Option<f32>, gap: f32, stretch: bool) -> Vec<f32> {
    let is_auto = |b: Breadth| !matches!(b, Breadth::Extent(e) if room.is_some() || !e.is_relative());
    let flex = |t: &Track| match t.max {
        Breadth::Fraction(f) => Some(f),
        _ => None,
    };
    let mut sizes: Vec<(f32, f32)> = tracks.iter().map(|t| starting(t, room)).collect();
    let mut growth: Vec<f32> = sizes.iter().map(|s| if s.1 >= HUGE { s.0 } else { s.1 }).collect();
    wishes.sort_by_key(|w| w.span);
    for wish in wishes.iter() {
        let range = wish.at..(wish.at + wish.span).min(tracks.len());
        if range.is_empty() {
            continue;
        }
        let gaps = gap * (range.len() - 1) as f32;
        let flexible: Vec<usize> = range.clone().filter(|i| flex(&tracks[*i]).is_some()).collect();
        if !flexible.is_empty() && range.len() > 1 {
            let zero_min = flexible.iter().all(|i| matches!(tracks[*i].min, Breadth::Extent(_)));
            if zero_min {
                continue;
            }
        }
        let open: Vec<usize> = match flexible.is_empty() {
            true => range.clone().filter(|i| is_auto(tracks[*i].min)).collect(),
            false => flexible.into_iter().filter(|i| is_auto(tracks[*i].min)).collect(),
        };
        let wanted = |i: usize| match tracks[i].min {
            Breadth::MaxContent => wish.max,
            _ => wish.min,
        };
        if let Some(need) = open.iter().map(|i| wanted(*i)).reduce(f32::max) {
            let have: f32 = range.clone().map(|i| sizes[i].0).sum::<f32>() + gaps;
            let share = (need - have).max(0.0) / open.len() as f32;
            for i in &open {
                sizes[*i].0 += share;
                growth[*i] = growth[*i].max(sizes[*i].0);
            }
        }
        let tall: Vec<usize> = range
            .clone()
            .filter(|i| {
                matches!(tracks[*i].max, Breadth::Auto | Breadth::MaxContent)
                    || (room.is_none() && flex(&tracks[*i]).is_some())
            })
            .collect();
        if !tall.is_empty() {
            let have: f32 = range.map(|i| growth[i]).sum::<f32>() + gaps;
            let share = (wish.max - have).max(0.0) / tall.len() as f32;
            tall.iter().for_each(|i| growth[*i] += share);
        }
    }
    let gaps = gap * tracks.len().saturating_sub(1) as f32;
    let mut out: Vec<f32> = sizes.iter().map(|s| s.0).collect();
    for (i, limit) in growth.iter_mut().enumerate() {
        *limit = limit.min(sizes[i].1).max(out[i]);
    }
    let Some(room) = room else {
        return growth;
    };
    let mut free = room - gaps - out.iter().sum::<f32>();
    for _ in 0..tracks.len() {
        let open: Vec<usize> = (0..out.len())
            .filter(|i| flex(&tracks[*i]).is_none() && growth[*i] - out[*i] > 0.01)
            .collect();
        if open.is_empty() || free <= 0.01 {
            break;
        }
        let share = free / open.len() as f32;
        for i in open {
            let more = share.min(growth[i] - out[i]);
            out[i] += more;
            free -= more;
        }
    }
    let mut flexed: Vec<usize> = (0..tracks.len()).filter(|i| flex(&tracks[*i]).is_some()).collect();
    if !flexed.is_empty() {
        let others: f32 = (0..tracks.len())
            .filter(|i| flex(&tracks[*i]).is_none())
            .map(|i| out[i])
            .sum();
        let mut left = room - gaps - others;
        loop {
            let factors: f32 = flexed.iter().filter_map(|i| flex(&tracks[*i])).sum::<f32>().max(1.0);
            let one = (left / factors).max(0.0);
            let too_big = flexed
                .iter()
                .position(|i| out[*i] > flex(&tracks[*i]).unwrap_or(0.0) * one + 0.01);
            match too_big {
                Some(position) => {
                    left -= out[flexed.remove(position)];
                }
                None => {
                    flexed
                        .iter()
                        .for_each(|i| out[*i] = flex(&tracks[*i]).unwrap_or(0.0) * one);
                    break;
                }
            }
        }
        return out;
    }
    if stretch && free > 0.0 {
        let open: Vec<usize> = (0..out.len())
            .filter(|i| matches!(tracks[*i].max, Breadth::Auto))
            .collect();
        let share = free / open.len().max(1) as f32;
        open.into_iter().for_each(|i| out[i] += share);
    }
    out
}

fn offsets(sizes: &[f32], gap: f32, room: Option<f32>, align: Align) -> Vec<f32> {
    let total = sizes.iter().sum::<f32>() + gap * sizes.len().saturating_sub(1) as f32;
    let (start, between) = room.map_or((0.0, 0.0), |room| distribute(align, room - total, sizes.len()));
    let mut at = start;
    let mut out = Vec::with_capacity(sizes.len());
    for size in sizes {
        out.push(at);
        at += size + gap + between;
    }
    out
}

impl Layouter<'_> {
    fn grid_items(&self, id: FrameId, room: Option<f32>, inner: Option<f32>) -> (Vec<Item>, Axis, Axis, [Names; 2]) {
        let style = &self.frame(id).style;
        let gap = self.column_gap(id, room.unwrap_or(0.0));
        let row_gap = style.row_gap.of(inner.unwrap_or(0.0));
        let (mut columns, mut column_lines) = explicit(&style.grid_columns, room, gap);
        if let Some(shared) = self.shared_with(id) {
            let fixed = |width: &f32| {
                let breadth = Breadth::Extent(Extent::px(*width));
                Track {
                    min: breadth,
                    max: breadth,
                }
            };
            columns.tracks = shared.columns.iter().map(fixed).collect();
        }
        let (mut rows, mut row_lines) = explicit(&style.grid_rows, inner, row_gap);
        let area_columns = style.grid_areas.iter().map(|r| r.len()).max().unwrap_or(0);
        while columns.tracks.len() < area_columns {
            columns.tracks.push(style.grid_auto_columns);
        }
        while rows.tracks.len() < style.grid_areas.len() {
            rows.tracks.push(style.grid_auto_rows);
        }
        column_lines.extend(area_names(style, false));
        row_lines.extend(area_names(style, true));
        let column_names = Names {
            lines: column_lines,
            count: columns.tracks.len() as i32,
        };
        let row_names = Names {
            lines: row_lines,
            count: rows.tracks.len() as i32,
        };
        let by_column = style.grid_flow == GridFlow::Column;
        let mut children: Vec<FrameId> = self.frame(id).children.clone();
        children.retain(|c| !self.frame(*c).style.is_out_of_flow());
        children.sort_by_key(|c| self.frame(*c).style.order);
        let mut taken: QuickSet<(usize, usize)> = QuickSet::default();
        let mut items = Vec::new();
        let mut waiting = Vec::new();
        for child in children {
            let s = &self.frame(child).style;
            let (row, row_span) = row_names.resolve(s.grid_row_start, s.grid_row_end);
            let (column, column_span) = column_names.resolve(s.grid_column_start, s.grid_column_end);
            items.push(Item {
                id: child,
                row: row.unwrap_or(0),
                column: column.unwrap_or(0),
                rows: row_span,
                columns: column_span,
            });
            let index = items.len() - 1;
            match (row, column) {
                (Some(row), Some(column)) => {
                    fill(&mut taken, row, column, row_span, column_span);
                }
                _ => waiting.push((index, row, column)),
            }
        }
        let wide = match by_column {
            true => rows.tracks.len(),
            false => columns.tracks.len(),
        };
        let widest = items.iter().map(|i| match by_column {
            true => i.row + i.rows,
            false => i.column + i.columns,
        });
        let wide = wide.max(widest.max().unwrap_or(1)).max(1);
        let (mut line, mut at) = (0, 0);
        for (index, row, column) in waiting {
            let item = items[index];
            let (span_across, span_along) = match by_column {
                true => (item.rows, item.columns),
                false => (item.columns, item.rows),
            };
            let (fixed_line, fixed_at) = match by_column {
                true => (column, row),
                false => (row, column),
            };
            let free = |line: usize, at: usize| {
                (0..span_along).all(|l| {
                    (0..span_across).all(|a| {
                        let place = match by_column {
                            true => (at + a, line + l),
                            false => (line + l, at + a),
                        };
                        !taken.contains(&place)
                    })
                })
            };
            let (mut l, mut a) = match (fixed_line, fixed_at) {
                (Some(line), _) => (line, 0),
                (None, Some(fixed)) => (if fixed < at { line + 1 } else { line }, fixed),
                _ => (line, at),
            };
            while l < MAX_TRACKS {
                if a + span_across > wide.max(span_across) {
                    (l, a) = (l + 1, fixed_at.unwrap_or(0));
                    if fixed_line.is_some() {
                        break;
                    }
                    continue;
                }
                if free(l, a) {
                    break;
                }
                match fixed_at {
                    Some(_) => l += 1,
                    None => a += 1,
                }
            }
            if fixed_line.is_none() {
                (line, at) = (l, a);
            }
            let (row, column) = if by_column { (a, l) } else { (l, a) };
            (items[index].row, items[index].column) = (row, column);
            fill(&mut taken, row, column, item.rows, item.columns);
        }
        for item in &items {
            while columns.tracks.len() < (item.column + item.columns).min(MAX_TRACKS) {
                columns.tracks.push(style.grid_auto_columns);
            }
            while rows.tracks.len() < (item.row + item.rows).min(MAX_TRACKS) {
                rows.tracks.push(style.grid_auto_rows);
            }
        }
        for index in columns.collapsible.clone() {
            let used = items.iter().any(|i| (i.column..i.column + i.columns).contains(&index));
            if !used {
                let nothing = Breadth::Extent(crate::css::Extent::ZERO);
                columns.tracks[index] = Track {
                    min: nothing,
                    max: nothing,
                };
            }
        }
        (items, columns, rows, [column_names, row_names])
    }

    fn shared_with(&self, id: FrameId) -> Option<&Shared> {
        let shared = self.subgrids.get(&id)?;
        self.frame(id).style.subgrid_columns.then_some(shared)
    }

    fn column_gap(&self, id: FrameId, room: f32) -> f32 {
        let own = self.frame(id).style.column_gap.map(|g| g.of(room));
        own.unwrap_or_else(|| self.shared_with(id).map_or(0.0, |s| s.gap))
    }

    fn share_columns(&mut self, id: FrameId, mut columns: Vec<f32>, gap: f32, room: f32) {
        let space = insets(&self.frame(id).style, room);
        if let Some(first) = columns.first_mut() {
            *first = (*first - space.left).max(0.0);
        }
        if let Some(last) = columns.last_mut() {
            *last = (*last - (space.across() - space.left)).max(0.0);
        }
        self.subgrids.insert(id, Shared { columns, gap });
    }

    fn width_wishes(&mut self, items: &[Item], gap: f32) -> Vec<Wish> {
        let mut wishes = Vec::with_capacity(items.len());
        for item in items {
            if self.frame(item.id).style.subgrid_columns {
                self.subgrid_wishes(item, gap, &mut wishes);
                continue;
            }
            let (mut min, max) = self.outer_intrinsic(item.id);
            let style = &self.frame(item.id).style;
            if style.clips() && style.min_width == Size::Auto {
                min = 0.0;
            }
            wishes.push(Wish {
                at: item.column,
                span: item.columns,
                min,
                max,
            });
        }
        wishes
    }

    fn subgrid_wishes(&mut self, item: &Item, gap: f32, wishes: &mut Vec<Wish>) {
        let columns = vec![0.0; item.columns];
        self.subgrids.insert(item.id, Shared { columns, gap });
        let (items, ..) = self.grid_items(item.id, None, None);
        let gap = self.column_gap(item.id, 0.0);
        let space = insets(&self.frame(item.id).style, 0.0);
        for mut wish in self.width_wishes(&items, gap) {
            let mut extra = 0.0;
            if wish.at == 0 {
                extra += space.left;
            }
            if wish.at + wish.span >= item.columns {
                extra += space.across() - space.left;
            }
            (wish.min, wish.max) = (wish.min + extra, wish.max + extra);
            wish.at += item.column;
            wishes.push(wish);
        }
    }

    pub(super) fn grid_intrinsic(&mut self, id: FrameId) -> (f32, f32) {
        let (items, columns, ..) = self.grid_items(id, None, None);
        let gap = self.column_gap(id, 0.0);
        let gaps = gap * columns.tracks.len().saturating_sub(1) as f32;
        let mut wishes = self.width_wishes(&items, gap);
        let max: f32 = size_tracks(&columns.tracks, &mut wishes, None, gap, false).iter().sum();
        wishes.iter_mut().for_each(|w| w.max = w.min);
        let min: f32 = size_tracks(&columns.tracks, &mut wishes, None, gap, false).iter().sum();
        (min + gaps, max + gaps)
    }

    pub(super) fn grid_flow(&mut self, id: FrameId, width: f32, inner: Option<f32>) -> f32 {
        let style = self.frame(id).style.clone();
        let space = self.own_insets(id, width);
        let room = (width - space.across()).max(0.0);
        for child in self.frame(id).children.clone() {
            if self.frame(child).style.is_out_of_flow() {
                let frame = self.frame_mut(child);
                (frame.x, frame.y) = (space.left, space.top);
            }
        }
        let (items, columns, rows, [column_names, row_names]) = self.grid_items(id, Some(room), inner);
        let gap = self.column_gap(id, room);
        let row_gap = style.row_gap.of(inner.unwrap_or(0.0));
        let fills = |a: Align| matches!(a, Align::Normal | Align::Stretch);
        let mut wishes = self.width_wishes(&items, gap);
        let widths = size_tracks(
            &columns.tracks,
            &mut wishes,
            Some(room),
            gap,
            fills(style.justify_content),
        );
        let lefts = offsets(&widths, gap, Some(room), style.justify_content);
        let area = |at: usize, span: usize, starts: &[f32], sizes: &[f32]| {
            let last = (at + span).min(sizes.len()).max(1) - 1;
            let start = starts.get(at).copied().unwrap_or(0.0);
            (
                start,
                starts.get(last).copied().unwrap_or(0.0) + sizes.get(last).copied().unwrap_or(0.0) - start,
            )
        };
        let mut placed = Vec::with_capacity(items.len());
        let mut wishes = Vec::with_capacity(items.len());
        for item in &items {
            let (left, cell) = area(item.column, item.columns, &lefts, &widths);
            let s = self.frame(item.id).style.clone();
            if s.subgrid_columns {
                let spanned = widths.iter().skip(item.column).take(item.columns).copied().collect();
                self.share_columns(item.id, spanned, gap, cell);
            }
            let justify = match s.justify_self {
                Align::Auto => style.justify_items,
                own => own,
            };
            let margins = self.side_margins(item.id, cell);
            let autos = s.margin_left == Size::Auto || s.margin_right == Size::Auto;
            let own = self.size_width(item.id, s.width, cell);
            let stretches = fills(justify) && !autos && !self.frame(item.id).is_replaced();
            let item_width = match own {
                None if stretches => self.clamp_width(item.id, cell - margins, cell),
                _ => self.fit_width(item.id, cell - margins, cell),
            };
            let height = self.own_height(item.id, item_width, None);
            self.lay(item.id, item_width, height, None);
            let outer = self.frame(item.id).height + self.end_margins(item.id, cell);
            let free = cell - margins - item_width;
            let dx = match (s.margin_left == Size::Auto, s.margin_right == Size::Auto) {
                (true, true) => free / 2.0,
                (true, false) => free,
                (false, true) => 0.0,
                _ => distribute(justify, free, 1).0,
            };
            placed.push((left + dx + self.margin(s.margin_left, cell), item_width, cell));
            wishes.push(Wish {
                at: item.row,
                span: item.rows,
                min: outer,
                max: outer,
            });
        }
        let heights = size_tracks(&rows.tracks, &mut wishes, inner, row_gap, fills(style.align_content));
        let tops = offsets(&heights, row_gap, inner, style.align_content);
        for (item, (left, item_width, cell)) in items.iter().zip(placed) {
            let (top, tall) = area(item.row, item.rows, &tops, &heights);
            let s = self.frame(item.id).style.clone();
            let align = match s.align_self {
                Align::Auto => style.align_items,
                own => own,
            };
            let margins = self.end_margins(item.id, cell);
            if !self.frame(item.id).is_replaced() {
                let height = if fills(align) && s.height == Size::Auto {
                    Some(self.clamp_height(item.id, tall - margins, item_width, Some(tall)))
                } else if self.own_height(item.id, item_width, None).is_none() {
                    self.own_height(item.id, item_width, Some(tall))
                } else {
                    None
                };
                if height.is_some() {
                    self.lay(item.id, item_width, height, Some(tall));
                }
            }
            let free = tall - margins - self.frame(item.id).height;
            let dy = match (s.margin_top == Size::Auto, s.margin_bottom == Size::Auto) {
                (true, true) => free / 2.0,
                (true, false) => free,
                _ => distribute(align, free, 1).0,
            };
            let y = top + dy + self.margin(s.margin_top, cell);
            let frame = self.frame_mut(item.id);
            (frame.x, frame.y) = (space.left + left, space.top + y);
        }
        self.frame_mut(id).grid = Some(Box::new(Lines {
            columns: Placing::new(column_names, space.left, &lefts, &widths),
            rows: Placing::new(row_names, space.top, &tops, &heights),
        }));
        heights.iter().sum::<f32>() + row_gap * heights.len().saturating_sub(1) as f32
    }
}

fn fill(taken: &mut QuickSet<(usize, usize)>, row: usize, column: usize, rows: usize, columns: usize) {
    for r in row..(row + rows).min(MAX_TRACKS) {
        for c in column..(column + columns).min(MAX_TRACKS) {
            taken.insert((r, c));
        }
    }
}
