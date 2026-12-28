use super::Layouter;
use super::frame::FrameId;
use super::sizing::insets;
use crate::atom::QuickMap;
use crate::css::{CaptionSide, Display, Size, VerticalAlign};

const MAX_COLUMNS: usize = 2000;

#[derive(Clone, Copy)]
struct Cell {
    id: FrameId,
    row: usize,
    column: usize,
    rows: usize,
    columns: usize,
}

struct Table {
    captions: Vec<FrameId>,
    rows: Vec<FrameId>,
    groups: Vec<FrameId>,
    cells: Vec<Cell>,
    columns: usize,
    widths: Vec<Size>,
    spacing: (f32, f32),
    edge: (f32, f32),
}

#[derive(Clone, Copy, Default)]
struct Column {
    min: f32,
    max: f32,
    percent: f32,
    fixed: bool,
}

impl Layouter<'_> {
    fn table(&self, id: FrameId) -> Table {
        let mut table = Table {
            captions: Vec::new(),
            rows: Vec::new(),
            groups: Vec::new(),
            cells: Vec::new(),
            columns: 0,
            widths: Vec::new(),
            spacing: (0.0, 0.0),
            edge: (0.0, 0.0),
        };
        let (mut heads, mut bodies, mut feet) = (Vec::new(), Vec::new(), Vec::new());
        for child in &self.frame(id).children {
            let frame = self.frame(*child);
            match frame.style.display {
                Display::Caption => table.captions.push(*child),
                Display::Column => table.columns_from(frame.style.width, frame.span.0),
                Display::ColumnGroup => match frame.children.is_empty() {
                    true => table.columns_from(frame.style.width, frame.span.0),
                    false => {
                        for column in &frame.children {
                            let column = self.frame(*column);
                            table.columns_from(column.style.width, column.span.0);
                        }
                    }
                },
                Display::HeaderGroup => heads.push(*child),
                Display::FooterGroup => feet.push(*child),
                Display::RowGroup | Display::TableRow => bodies.push(*child),
                _ => {}
            }
        }
        let mut taken: QuickMap<(usize, usize), ()> = QuickMap::default();
        for part in heads.into_iter().chain(bodies).chain(feet) {
            let rows = match self.frame(part).style.display {
                Display::TableRow => vec![part],
                _ => {
                    table.groups.push(part);
                    self.frame(part).children.clone()
                }
            };
            let first = table.rows.len();
            let last = first + rows.len();
            for (index, row) in rows.into_iter().enumerate() {
                let row_index = first + index;
                table.rows.push(row);
                let mut column = 0;
                for cell in &self.frame(row).children {
                    let frame = self.frame(*cell);
                    while taken.contains_key(&(row_index, column)) {
                        column += 1;
                    }
                    let columns = (frame.span.0 as usize).min(MAX_COLUMNS.saturating_sub(column)).max(1);
                    let rows = (frame.span.1 as usize).min(last - row_index).max(1);
                    if rows > 1 {
                        for r in 1..rows {
                            for c in 0..columns {
                                taken.insert((row_index + r, column + c), ());
                            }
                        }
                    }
                    table.cells.push(Cell {
                        id: *cell,
                        row: row_index,
                        column,
                        rows,
                        columns,
                    });
                    column += columns;
                    table.columns = table.columns.max(column);
                }
            }
        }
        table.columns = table.columns.max(table.widths.len().min(MAX_COLUMNS));
        table.widths.resize(table.columns, Size::Auto);
        let style = &self.frame(id).style;
        table.spacing = match style.border_collapse {
            false => (style.border_spacing, style.border_spacing),
            true => {
                let mut widest = [0f32; 4];
                for cell in &table.cells {
                    for (w, b) in widest.iter_mut().zip(self.frame(cell.id).style.border_widths()) {
                        *w = w.max(b);
                    }
                }
                (-widest[1].min(widest[3]), -widest[0].min(widest[2]))
            }
        };
        table.edge = match style.border_collapse {
            false => table.spacing,
            true => {
                let own = style.border_widths();
                (table.spacing.0.max(-own[3]), table.spacing.1.max(-own[0]))
            }
        };
        table
    }

    fn column_sizes(&mut self, table: &Table) -> Vec<Column> {
        let mut columns: Vec<Column> = table
            .widths
            .iter()
            .map(|w| match w {
                Size::Fixed(e) if e.is_relative() => Column {
                    percent: e.percent,
                    ..Column::default()
                },
                Size::Fixed(e) => Column {
                    max: e.px,
                    fixed: true,
                    ..Column::default()
                },
                _ => Column::default(),
            })
            .collect();
        let mut wide = Vec::new();
        for cell in &table.cells {
            let (min, max) = self.intrinsic(cell.id);
            let content = self.content_intrinsic(cell.id).0;
            let min = min.max(content);
            let width = self.frame(cell.id).style.width;
            let percent = match width {
                Size::Fixed(e) if e.is_relative() => e.percent,
                _ => 0.0,
            };
            let fixed = matches!(width, Size::Fixed(e) if !e.is_relative());
            if cell.columns > 1 {
                wide.push((*cell, min, max.max(min), percent));
                continue;
            }
            let column = &mut columns[cell.column];
            column.min = column.min.max(min);
            column.max = column.max.max(max).max(min);
            column.percent = column.percent.max(percent);
            column.fixed |= fixed;
        }
        wide.sort_by_key(|(cell, ..)| cell.columns);
        for (cell, min, max, percent) in wide {
            let range = cell.column..(cell.column + cell.columns).min(columns.len());
            let count = range.len().max(1) as f32;
            let gaps = table.spacing.0 * (count - 1.0);
            let part = &mut columns[range];
            let (have_min, have_max): (f32, f32) = part.iter().fold((0.0, 0.0), |a, c| (a.0 + c.min, a.1 + c.max));
            let more_max = (max - gaps - have_max).max(0.0);
            let more_min = (min - gaps - have_min).max(0.0);
            let flexible: Vec<bool> = part.iter().map(|c| !c.fixed).collect();
            let any_flexible = flexible.iter().any(|f| *f);
            let weight = |c: &Column, flexible: bool| match (any_flexible && !flexible, have_max > 0.0) {
                (true, _) => 0.0,
                (_, true) => c.max.max(1.0),
                _ => 1.0,
            };
            let total: f32 = part.iter().zip(&flexible).map(|(c, f)| weight(c, *f)).sum();
            let known: f32 = part.iter().map(|c| c.percent).sum();
            let unknown = part.iter().filter(|c| c.percent == 0.0).count().max(1) as f32;
            for (column, flexible) in part.iter_mut().zip(flexible) {
                let share = weight(column, flexible) / total.max(1.0);
                column.min += more_min * share;
                column.max = (column.max + more_max * share).max(column.min);
                if column.percent == 0.0 && percent > known {
                    column.percent = (percent - known) / unknown;
                }
            }
        }
        for column in &mut columns {
            column.max = column.max.max(column.min);
        }
        columns
    }

    fn gaps(table: &Table) -> f32 {
        match table.columns {
            0 => 0.0,
            n => 2.0 * table.edge.0 + table.spacing.0 * (n as f32 - 1.0),
        }
    }

    pub(super) fn table_intrinsic(&mut self, id: FrameId) -> (f32, f32) {
        let table = self.table(id);
        let columns = self.column_sizes(&table);
        let gaps = Self::gaps(&table);
        let (mut min, mut max) = columns.iter().fold((gaps, gaps), |a, c| (a.0 + c.min, a.1 + c.max));
        let percents: f32 = columns.iter().map(|c| c.percent).sum::<f32>().min(100.0);
        if percents > 0.0 {
            for column in columns.iter().filter(|c| c.percent > 0.0) {
                max = max.max(column.max * 100.0 / column.percent + gaps);
            }
            let rest: f32 = columns.iter().filter(|c| c.percent == 0.0).map(|c| c.max).sum();
            if percents < 100.0 {
                max = max.max(rest * 100.0 / (100.0 - percents) + gaps);
            }
        }
        let style = self.frame(id).style.clone();
        if style.fixed_table && style.width != Size::Auto {
            min = gaps + self.fixed_widths(&table, 0.0).iter().sum::<f32>();
            max = max.max(min);
        }
        let mut caption_min = 0f32;
        for caption in &table.captions {
            caption_min = caption_min.max(self.outer_intrinsic(*caption).0);
        }
        (min.max(caption_min), max.max(caption_min).min(super::sizing::HUGE))
    }

    fn share_widths(columns: &[Column], room: f32) -> Vec<f32> {
        let mut widths: Vec<f32> = columns.iter().map(|c| c.min).collect();
        let mut left = room - widths.iter().sum::<f32>();
        if left <= 0.0 {
            return widths;
        }
        let mut wants = |targets: Vec<f32>| {
            let total: f32 = targets.iter().zip(&widths).map(|(t, w)| (t - w).max(0.0)).sum();
            if total <= 0.0 || left <= 0.0 {
                return;
            }
            let part = (left / total).min(1.0);
            for (width, target) in widths.iter_mut().zip(targets) {
                let more = (target - *width).max(0.0) * part;
                *width += more;
                left -= more;
            }
        };
        wants(columns.iter().map(|c| c.percent * room / 100.0).collect());
        wants(
            columns
                .iter()
                .map(|c| if c.fixed && c.percent == 0.0 { c.max } else { 0.0 })
                .collect(),
        );
        wants(
            columns
                .iter()
                .map(|c| if c.percent == 0.0 { c.max } else { 0.0 })
                .collect(),
        );
        if left > 0.01 {
            let free = |c: &&Column| !c.fixed && c.percent == 0.0;
            let any_free = columns.iter().any(|c| free(&c));
            let weights: Vec<f32> = columns
                .iter()
                .map(|c| match any_free {
                    true if free(&c) => c.max.max(1.0),
                    true => 0.0,
                    false => c.max.max(c.percent).max(1.0),
                })
                .collect();
            let total: f32 = weights.iter().sum();
            for (width, weight) in widths.iter_mut().zip(weights) {
                *width += left * weight / total;
            }
        }
        widths
    }

    fn fixed_widths(&self, table: &Table, room: f32) -> Vec<f32> {
        let mut widths: Vec<Option<f32>> = table.widths.iter().map(|w| w.of(room)).collect();
        for cell in table.cells.iter().filter(|c| c.row == 0) {
            if let Some(width) = self.frame(cell.id).style.width.of(room) {
                let share = width / cell.columns as f32;
                let end = (cell.column + cell.columns).min(widths.len());
                widths[cell.column..end].iter_mut().for_each(|w| *w = w.or(Some(share)));
            }
        }
        let used: f32 = widths.iter().flatten().sum();
        let open = widths.iter().filter(|w| w.is_none()).count();
        let share = (room - used).max(0.0) / open.max(1) as f32;
        let stretch = if open == 0 && used > 0.0 { room / used } else { 1.0 };
        widths.into_iter().map(|w| w.map_or(share, |w| w * stretch)).collect()
    }

    pub(super) fn table_flow(&mut self, id: FrameId, width: f32, inner: Option<f32>) -> f32 {
        let style = self.frame(id).style.clone();
        let space = self.own_insets(id, width);
        let room = (width - space.across()).max(0.0);
        let table = self.table(id);
        let open = (room - Self::gaps(&table)).max(0.0);
        let widths = match style.fixed_table && style.width != Size::Auto {
            true => self.fixed_widths(&table, open),
            false => {
                let columns = self.column_sizes(&table);
                Self::share_widths(&columns, open)
            }
        };
        let mut lefts = Vec::with_capacity(widths.len());
        let mut x = table.edge.0;
        for width in &widths {
            lefts.push(x);
            x += width + table.spacing.0;
        }
        let mut y = 0.0;
        let (top, bottom): (Vec<FrameId>, Vec<FrameId>) = table
            .captions
            .iter()
            .partition(|c| self.frame(**c).style.caption_side == CaptionSide::Top);
        for caption in top {
            y = self.place_caption(caption, room, y, (space.left, space.top));
        }
        let start = y;
        let mut heights = vec![0f32; table.rows.len()];
        for (height, row) in heights.iter_mut().zip(&table.rows) {
            *height = self.frame(*row).style.height.definite(None).unwrap_or(0.0);
        }
        let mut baselines = vec![0f32; table.rows.len()];
        let mut naturals = Vec::with_capacity(table.cells.len());
        for cell in &table.cells {
            let end = (cell.column + cell.columns).min(widths.len());
            let cell_width: f32 =
                widths[cell.column..end].iter().sum::<f32>() + table.spacing.0 * (end - cell.column - 1) as f32;
            self.independent(cell.id, cell_width, None, None);
            let frame = self.frame(cell.id);
            let own = self.own_height(cell.id, cell_width, None).unwrap_or(0.0);
            naturals.push((cell_width, frame.height.max(own)));
            if frame.style.vertical_align == VerticalAlign::Baseline
                && let Some(baseline) = frame.baseline
            {
                baselines[cell.row] = baselines[cell.row].max(baseline);
            }
        }
        for (cell, (_, natural)) in table.cells.iter().zip(&naturals) {
            if cell.rows == 1 {
                let frame = self.frame(cell.id);
                let shift = match (frame.style.vertical_align, frame.baseline) {
                    (VerticalAlign::Baseline, Some(own)) => baselines[cell.row] - own,
                    _ => 0.0,
                };
                heights[cell.row] = heights[cell.row].max(natural + shift);
            }
        }
        for (cell, (_, natural)) in table.cells.iter().zip(&naturals) {
            if cell.rows > 1 {
                let range = cell.row..cell.row + cell.rows;
                let gaps = table.spacing.1 * (cell.rows - 1) as f32;
                let have: f32 = heights[range.clone()].iter().sum::<f32>() + gaps;
                let more = (natural - have).max(0.0);
                let total: f32 = heights[range.clone()].iter().sum();
                for height in &mut heights[range] {
                    *height += match total > 0.0 {
                        true => more * *height / total,
                        false => more / cell.rows as f32,
                    };
                }
            }
        }
        let count = heights.len();
        let gaps = match count {
            0 => 0.0,
            n => 2.0 * table.edge.1 + table.spacing.1 * (n as f32 - 1.0),
        };
        let total: f32 = heights.iter().sum::<f32>() + gaps;
        let wanted = inner
            .or_else(|| {
                self.size_height(id, style.min_height, width, None)
                    .map(|h| h - space.along())
            })
            .unwrap_or(0.0);
        if count > 0 && wanted - start > total {
            let share = (wanted - start - total) / count as f32;
            heights.iter_mut().for_each(|h| *h += share);
        }
        let mut tops = Vec::with_capacity(count);
        let mut at = start + if count > 0 { table.edge.1 } else { 0.0 };
        for height in &heights {
            tops.push(at);
            at += height + table.spacing.1;
        }
        let bottom_edge = match count {
            0 => start,
            _ => at - table.spacing.1 + table.edge.1,
        };
        let grid_width = (x - table.spacing.0 - table.edge.0).max(0.0);
        for (index, row) in table.rows.iter().enumerate() {
            let frame = self.frame_mut(*row);
            (frame.x, frame.y) = (space.left + table.edge.0, space.top + tops[index]);
            (frame.width, frame.height) = (grid_width, heights[index]);
        }
        for (cell, (cell_width, _)) in table.cells.iter().zip(naturals) {
            let last = cell.row + cell.rows - 1;
            let height = tops[last] + heights[last] - tops[cell.row];
            let frame = self.frame(cell.id);
            let along = insets(&frame.style, cell_width).along();
            let free = (height - frame.content_height - along).max(0.0);
            let shift = match (frame.style.vertical_align, frame.baseline) {
                (VerticalAlign::Middle, _) => free / 2.0,
                (VerticalAlign::Bottom, _) => free,
                (VerticalAlign::Baseline, Some(own)) => (baselines[cell.row] - own).clamp(0.0, free),
                _ => 0.0,
            };
            self.independent(cell.id, cell_width, Some(height), None);
            let frame = self.frame_mut(cell.id);
            frame.x = lefts.get(cell.column).copied().unwrap_or(0.0) - table.edge.0;
            frame.y = 0.0;
            frame.height = height;
            frame.place.y = shift;
        }
        for group in &table.groups {
            let rows = self.frame(*group).children.clone();
            let (Some(first), Some(last)) = (rows.first(), rows.last()) else {
                let frame = self.frame_mut(*group);
                (frame.width, frame.height) = (0.0, 0.0);
                continue;
            };
            let (first, last) = (self.frame(*first), self.frame(*last));
            let (x, y) = (first.x, first.y);
            let height = last.y + last.height - y;
            for row in &rows {
                let frame = self.frame_mut(*row);
                (frame.x, frame.y) = (frame.x - x, frame.y - y);
            }
            let frame = self.frame_mut(*group);
            (frame.x, frame.y, frame.width, frame.height) = (x, y, grid_width, height);
        }
        let mut y = bottom_edge;
        for caption in bottom {
            y = self.place_caption(caption, room, y, (space.left, space.top));
        }
        y
    }

    fn place_caption(&mut self, id: FrameId, room: f32, y: f32, (left, top): (f32, f32)) -> f32 {
        let style = self.frame(id).style.clone();
        let width = (room - self.side_margins(id, room)).max(0.0);
        self.independent(id, width, None, None);
        let (before, after) = (
            self.margin(style.margin_top, room),
            self.margin(style.margin_bottom, room),
        );
        let x = self.margin(style.margin_left, room);
        let frame = self.frame_mut(id);
        (frame.x, frame.y) = (left + x, top + y + before);
        y + before + frame.height + after
    }
}

impl Table {
    fn columns_from(&mut self, width: Size, span: u32) {
        for _ in 0..span {
            self.widths.push(width);
        }
    }
}
