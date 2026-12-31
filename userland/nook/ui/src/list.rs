use alloc::boxed::Box;
use alloc::string::String;
use alloc::vec::Vec;
use core::ops::Range;

use hxkeymap::Key;

use crate::icons::Icon;
use crate::ui::{NodeId, Response, Role, Spec, Ui, frame_edges, shrink};

const ESTIMATED_HEIGHT: u32 = 24;
const SPARE_ROWS: usize = 4;

#[derive(Clone, Debug, Default)]
pub struct Row {
    pub cells: Vec<String>,
    pub icon: Option<Icon>,
    pub classes: Vec<&'static str>,
    pub draggable: bool,
    pub accepts_drops: bool,
}

impl Row {
    pub fn new(text: &str) -> Self {
        Self {
            cells: alloc::vec![String::from(text)],
            ..Self::default()
        }
    }

    pub fn cell(mut self, text: &str) -> Self {
        self.cells.push(String::from(text));
        self
    }

    pub fn icon(mut self, icon: &Icon) -> Self {
        self.icon = Some(icon.clone());
        self
    }

    pub fn class(mut self, class: &'static str) -> Self {
        self.classes.push(class);
        self
    }

    pub fn draggable(mut self) -> Self {
        self.draggable = true;
        self
    }

    pub fn accepts_drops(mut self) -> Self {
        self.accepts_drops = true;
        self
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Column {
    pub title: &'static str,
    pub width: Option<u32>,
}

#[derive(Default)]
pub(crate) struct Rows {
    rows: Vec<Row>,
    widths: Vec<Option<u32>>,
    selected: Option<usize>,
    nodes: Vec<NodeId>,
    shown: Range<usize>,
    height: u32,
    is_stale: bool,
}

fn row_spec(row: &Row, is_selected: bool) -> Spec {
    let first = row.cells.first().map_or("", String::as_str);
    let mut spec = match row.cells.len() {
        0 | 1 => {
            let spec = Spec::item(first);
            match &row.icon {
                Some(icon) => spec.icon(icon),
                None => spec,
            }
        }
        _ => Spec::item("").row(),
    };
    for class in &row.classes {
        spec = spec.class(class);
    }
    if row.draggable {
        spec = spec.draggable();
    }
    if row.accepts_drops {
        spec = spec.drop_target();
    }
    spec.checked(is_selected)
}

impl Ui {
    pub fn add_virtual_list(&mut self, parent: NodeId, spec: Spec) -> NodeId {
        let id = self.add(parent, spec.scroll());
        if let Some(node) = self.nodes.get_mut(id) {
            node.rows = Some(Box::default());
        }
        id
    }

    pub fn add_table(&mut self, parent: NodeId, columns: &[Column]) -> NodeId {
        let table = self.add(parent, Spec::new("table").grow(1));
        let header = self.add(table, Spec::new("table-header").row());
        for column in columns {
            let title = Spec::label(column.title).shrink();
            let title = match column.width {
                Some(width) => title.width(width),
                None => title.grow(1),
            };
            self.add(header, title);
        }
        let list = self.add_virtual_list(table, Spec::new("list").grow(1));
        if let Some(rows) = self.rows_mut(list) {
            rows.widths = columns.iter().map(|column| column.width).collect();
        }
        list
    }

    fn rows(&self, list: NodeId) -> Option<&Rows> {
        self.nodes.get(list)?.rows.as_deref()
    }

    fn rows_mut(&mut self, list: NodeId) -> Option<&mut Rows> {
        self.nodes.get_mut(list)?.rows.as_deref_mut()
    }

    pub(crate) fn is_virtual(&self, list: NodeId) -> bool {
        self.rows(list).is_some()
    }

    pub fn set_rows(&mut self, list: NodeId, new: Vec<Row>) {
        let Some(rows) = self.rows_mut(list) else {
            return;
        };
        rows.rows = new;
        rows.selected = None;
        rows.is_stale = true;
        if let Some(node) = self.nodes.get_mut(list) {
            node.scroll = 0;
        }
        self.stop_roll(list);
        self.restate();
    }

    pub fn row_count(&self, list: NodeId) -> usize {
        self.rows(list).map_or(0, |rows| rows.rows.len())
    }

    pub fn selected_row(&self, list: NodeId) -> Option<usize> {
        self.rows(list)?.selected
    }

    pub fn row_node(&self, list: NodeId, index: usize) -> Option<NodeId> {
        let rows = self.rows(list)?;
        rows.shown
            .contains(&index)
            .then(|| rows.nodes.get(index - rows.shown.start).copied())?
    }

    pub fn row_of(&self, mut node: NodeId) -> Option<(NodeId, usize)> {
        loop {
            let parent = self.nodes.get(node)?.parent?;
            if let Some(rows) = self.rows(parent) {
                let place = rows.nodes.iter().position(|&n| n == node)?;
                return Some((parent, rows.shown.start + place));
            }
            node = parent;
        }
    }

    pub fn select_row(&mut self, list: NodeId, index: Option<usize>) {
        let Some(rows) = self.rows_mut(list) else {
            return;
        };
        let index = index.filter(|&i| i < rows.rows.len());
        rows.selected = index;
        let nodes = rows.nodes.clone();
        let first = rows.shown.start;
        for (place, node) in nodes.into_iter().enumerate() {
            if let Some(node) = self.nodes.get_mut(node) {
                node.spec.checked = Some(first + place) == index;
            }
        }
        if let Some(index) = index {
            self.reveal_row(list, index);
        }
        self.restate();
    }

    fn view_of(&self, list: NodeId) -> Option<(u32, u32)> {
        let style = self.styles.get(list)?;
        let height = shrink(self.nodes[list].frame, frame_edges(style)).height;
        Some((height, style.gap))
    }

    fn pitch(&self, list: NodeId) -> (u32, u32) {
        let gap = self.view_of(list).map_or(0, |(_, gap)| gap);
        let height = self.rows(list).map_or(0, |rows| rows.height);
        let height = if height == 0 { ESTIMATED_HEIGHT } else { height };
        (height.saturating_add(gap).max(1), gap)
    }

    fn reveal_row(&mut self, list: NodeId, index: usize) {
        let (pitch, gap) = self.pitch(list);
        let view = self.view_of(list).map_or(0, |(height, _)| height);
        let top = (index as u32).saturating_mul(pitch);
        let bottom = top.saturating_add(pitch - gap);
        let scroll = self.nodes[list].scroll;
        let next = if top < scroll {
            top
        } else if view > 0 && bottom > scroll + view {
            bottom.saturating_sub(view)
        } else {
            return;
        };
        self.nodes[list].scroll = next;
        self.stop_roll(list);
    }

    fn wanted(&self, list: NodeId, area_height: u32) -> Range<usize> {
        let Some(rows) = self.rows(list) else {
            return 0..0;
        };
        let (pitch, _) = self.pitch(list);
        let view = match self.view_of(list) {
            Some((height, _)) if height > 0 => height,
            _ => area_height,
        };
        let top = (self.nodes[list].scroll / pitch) as usize;
        let count = (view / pitch) as usize + 2;
        let first = top.saturating_sub(SPARE_ROWS).min(rows.rows.len());
        let last = (top + count + SPARE_ROWS).min(rows.rows.len());
        first..last
    }

    pub(crate) fn needs_rows(&self, list: NodeId) -> bool {
        let Some(rows) = self.rows(list) else {
            return false;
        };
        let (pitch, _) = self.pitch(list);
        let view = self.view_of(list).map_or(0, |(height, _)| height);
        let top = (self.nodes[list].scroll / pitch) as usize;
        let bottom = (top + (view / pitch) as usize + 2).min(rows.rows.len());
        top.min(rows.rows.len()) < rows.shown.start || bottom > rows.shown.end
    }

    pub(crate) fn lists(&self) -> Vec<NodeId> {
        self.nodes.ids().filter(|&id| self.is_virtual(id)).collect()
    }

    pub(crate) fn measure_rows(&mut self, list: NodeId) -> bool {
        let Some(&first) = self.rows(list).and_then(|rows| rows.nodes.first()) else {
            return false;
        };
        let height = self.nodes.get(first).map_or(0, |node| node.frame.height);
        let Some(rows) = self.rows_mut(list) else {
            return false;
        };
        if height == 0 || rows.height == height {
            return false;
        }
        rows.height = height;
        rows.is_stale = true;
        true
    }

    pub(crate) fn fill_list(&mut self, list: NodeId, area_height: u32) -> bool {
        let wanted = self.wanted(list, area_height);
        let (pitch, gap) = self.pitch(list);
        let Some(rows) = self.rows(list) else {
            return false;
        };
        let covered = rows.shown.start <= wanted.start && wanted.end <= rows.shown.end;
        let fits = covered && rows.shown.len() <= wanted.len() + 2 * SPARE_ROWS;
        if !rows.is_stale && fits {
            return false;
        }
        let Some(mut rows) = self.nodes.get_mut(list).and_then(|node| node.rows.take()) else {
            return false;
        };
        self.free_children(list);
        rows.nodes.clear();
        rows.shown = wanted.clone();
        rows.is_stale = false;
        let skipped = |count: usize| (count as u32).saturating_mul(pitch).saturating_sub(gap);
        if rows.rows.is_empty() {
            let words = self.nodes.get(list).and_then(|node| node.spec.placeholder.clone());
            if let Some(words) = words {
                self.add(list, Spec::label(&words).class("hint"));
            }
        }
        if wanted.start > 0 {
            self.add(list, Spec::new("gap").height(skipped(wanted.start)));
        }
        for index in wanted.clone() {
            let row = &rows.rows[index];
            let node = self.add(list, row_spec(row, rows.selected == Some(index)));
            if row.cells.len() > 1 {
                if let Some(icon) = &row.icon {
                    self.add(node, Spec::image(icon));
                }
                for (column, cell) in row.cells.iter().enumerate() {
                    let label = Spec::label(cell).shrink();
                    let label = match rows.widths.get(column).copied().flatten() {
                        Some(width) => label.width(width),
                        None => label.grow(1),
                    };
                    self.add(node, label);
                }
            }
            rows.nodes.push(node);
        }
        if wanted.end < rows.rows.len() {
            self.add(list, Spec::new("gap").height(skipped(rows.rows.len() - wanted.end)));
        }
        if let Some(node) = self.nodes.get_mut(list) {
            node.rows = Some(rows);
        }
        self.forget_lost();
        self.touch(list);
        true
    }

    pub(crate) fn pick(&mut self, list: NodeId, node: NodeId) -> Option<Response> {
        let (_, index) = self.row_of(node).filter(|&(of, _)| of == list)?;
        self.select_row(list, Some(index));
        Some(Response::Picked(list, index))
    }

    pub(crate) fn list_key(&mut self, list: NodeId, key: Key) -> Option<Response> {
        let count = self.row_count(list);
        let selected = self.selected_row(list);
        if key == Key::Enter {
            return Some(Response::Opened(list, selected?));
        }
        let last = count.checked_sub(1)?;
        let (pitch, _) = self.pitch(list);
        let page = self
            .view_of(list)
            .map_or(1, |(height, _)| (height / pitch).max(1) as usize);
        let index = match (key, selected) {
            (Key::Home, _) => 0,
            (Key::End, _) => last,
            (_, None) => 0,
            (Key::Up, Some(i)) => i.saturating_sub(1),
            (Key::Down, Some(i)) => (i + 1).min(last),
            (Key::PageUp, Some(i)) => i.saturating_sub(page),
            (Key::PageDown, Some(i)) => (i + page).min(last),
            _ => return Some(Response::Key(key)),
        };
        self.select_row(list, Some(index));
        Some(Response::Picked(list, index))
    }

    pub(crate) fn is_list_key(&self, list: NodeId, key: Key) -> bool {
        self.nodes.get(list).is_some_and(|node| node.spec.role == Role::Scroll)
            && self.is_virtual(list)
            && matches!(
                key,
                Key::Up | Key::Down | Key::Home | Key::End | Key::PageUp | Key::PageDown | Key::Enter
            )
    }
}
