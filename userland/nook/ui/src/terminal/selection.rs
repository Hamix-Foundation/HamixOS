use alloc::string::String;
use core::ops::Range;

use super::{Cell, Position, Terminal};

const WORD_SIGNS: &str = "-_./~:@%+#=?&,";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Grain {
    #[default]
    Character,
    Word,
    Line,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
struct Place {
    line: u64,
    column: usize,
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Selection {
    anchor: Place,
    head: Place,
    grain: Grain,
}

fn is_word(cell: &Cell) -> bool {
    cell.ch == Cell::REST || cell.ch.is_alphanumeric() || WORD_SIGNS.contains(cell.ch)
}

fn word_around(cells: &[Cell], column: usize) -> Range<usize> {
    let column = column.min(cells.len().saturating_sub(1));
    let kind = cells.get(column).map(is_word);
    let is_same = |cell: &&Cell| Some(is_word(cell)) == kind && (kind == Some(true) || cell.ch == cells[column].ch);
    let before = cells[..column].iter().rev().take_while(is_same).count();
    let after = cells[column..].iter().take_while(is_same).count();
    column - before..column + after
}

impl Terminal {
    fn first_line(&self) -> u64 {
        self.dropped
    }

    fn cells_at(&self, line: u64) -> Option<(&[Cell], bool)> {
        let index = usize::try_from(line.checked_sub(self.first_line())?).ok()?;
        let history = self.scrollback.len();
        let line = match index.checked_sub(history) {
            Some(row) => self.grid.get(row)?,
            None => self.scrollback.get(index)?,
        };
        Some((&line[..line.len().min(self.columns)], line.wraps))
    }

    fn place_of(&self, at: Position) -> Place {
        let above = self.scrollback.len() - self.view;
        Place {
            line: self.first_line() + (above + at.row) as u64,
            column: at.column,
        }
    }

    pub fn begin_selection(&mut self, at: Position, grain: Grain) {
        let place = self.place_of(at);
        self.selection = Some(Selection {
            anchor: place,
            head: place,
            grain,
        });
    }

    pub fn extend_selection(&mut self, at: Position) {
        let head = self.place_of(at);
        if let Some(selection) = &mut self.selection {
            selection.head = head;
        }
    }

    pub fn select_all(&mut self) {
        let lines = (self.scrollback.len() + self.rows) as u64;
        let first = self.first_line();
        self.selection = Some(Selection {
            anchor: Place { line: first, column: 0 },
            head: Place {
                line: first + lines - 1,
                column: self.columns,
            },
            grain: Grain::Character,
        });
    }

    pub fn clear_selection(&mut self) {
        self.selection = None;
    }

    pub(super) fn disturb(&mut self, rows: Range<usize>) {
        let Some((from, to)) = self.selected_span() else {
            return;
        };
        let base = self.first_line() + self.scrollback.len() as u64;
        if from.line < base + rows.end as u64 && to.line >= base + rows.start as u64 {
            self.selection = None;
        }
    }

    fn selected_span(&self) -> Option<(Place, Place)> {
        let Selection { anchor, head, grain } = self.selection?;
        let (from, to) = (anchor.min(head), anchor.max(head));
        let word = |place: Place| {
            let cells = self.cells_at(place.line).map_or(&[][..], |(cells, _)| cells);
            word_around(cells, place.column)
        };
        let (from, to) = match grain {
            Grain::Character => (from, to),
            Grain::Word => (
                Place {
                    column: word(from).start,
                    ..from
                },
                Place {
                    column: word(to).end,
                    ..to
                },
            ),
            Grain::Line => (
                Place { column: 0, ..from },
                Place {
                    column: self.columns,
                    ..to
                },
            ),
        };
        (from < to).then_some((from, to))
    }

    fn columns_on(&self, line: u64) -> Option<Range<usize>> {
        let (from, to) = self.selected_span()?;
        if !(from.line..=to.line).contains(&line) {
            return None;
        }
        let start = if line == from.line { from.column } else { 0 };
        let end = if line == to.line { to.column } else { self.columns };
        (start < end).then_some(start..end)
    }

    pub fn selected_columns(&self, row: usize) -> Option<Range<usize>> {
        self.columns_on(self.place_of(Position { row, column: 0 }).line)
    }

    pub fn selected_text(&self) -> Option<String> {
        let (from, to) = self.selected_span()?;
        let mut text = String::new();
        for line in from.line.max(self.first_line())..=to.line {
            let Some((cells, wraps)) = self.cells_at(line) else {
                break;
            };
            let columns = self.columns_on(line).unwrap_or(0..0);
            let picked = &cells[columns.start.min(cells.len())..columns.end.min(cells.len())];
            let kept = text.len();
            text.extend(picked.iter().map(|cell| cell.ch).filter(|&c| c != Cell::REST));
            if !wraps {
                let trimmed = text[kept..].trim_end_matches(' ').len();
                text.truncate(kept + trimmed);
                if line != to.line {
                    text.push('\n');
                }
            }
        }
        let filled = text.trim_end_matches('\n').len();
        text.truncate(filled);
        (!text.is_empty()).then_some(text)
    }
}
