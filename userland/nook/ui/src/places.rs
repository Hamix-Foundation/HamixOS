use alloc::string::String;
use alloc::vec::Vec;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct Cell {
    pub column: u32,
    pub row: u32,
}

impl Cell {
    pub const fn new(column: u32, row: u32) -> Self {
        Self { column, row }
    }

    const fn distance(self, other: Self) -> u64 {
        let (across, down) = (self.column.abs_diff(other.column), self.row.abs_diff(other.row));
        across as u64 * across as u64 + down as u64 * down as u64
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Grid {
    pub columns: u32,
    pub rows: u32,
}

impl Grid {
    pub fn fitting(room: (u32, u32), cell: (u32, u32)) -> Self {
        Self {
            columns: (room.0 / cell.0.max(1)).max(1),
            rows: (room.1 / cell.1.max(1)).max(1),
        }
    }

    const fn holds(&self, cell: Cell) -> bool {
        cell.column < self.columns && cell.row < self.rows
    }

    fn cells(self) -> impl Iterator<Item = Cell> {
        (0..).flat_map(move |column| (0..self.rows).map(move |row| Cell::new(column, row)))
    }

    fn free_near(self, wanted: Cell, taken: &[Cell]) -> Option<Cell> {
        self.cells()
            .take_while(|cell| cell.column < self.columns)
            .filter(|cell| !taken.contains(cell))
            .min_by_key(|cell| cell.distance(wanted))
    }

    pub fn settle(self, names: &[&str], places: &Places) -> Vec<Cell> {
        let mut settled: Vec<Option<Cell>> = Vec::with_capacity(names.len());
        for name in names {
            let wanted = places.of(name).filter(|&cell| self.holds(cell));
            settled.push(wanted.filter(|&cell| !settled.contains(&Some(cell))));
        }
        let mut free = self.cells();
        for index in 0..settled.len() {
            if settled[index].is_none() {
                settled[index] = free.find(|&cell| !settled.contains(&Some(cell)));
            }
        }
        settled.into_iter().flatten().collect()
    }

    pub fn moved(self, cells: &[Cell], moving: &[usize], by: (i32, i32)) -> Vec<Cell> {
        let carried = || moving.iter().filter_map(|&index| cells.get(index));
        let shift = |delta: i32, count: u32, along: fn(&Cell) -> u32| {
            let (least, most) = (carried().map(along).min(), carried().map(along).max());
            let (least, most) = (least.unwrap_or(0) as i32, most.unwrap_or(0) as i32);
            delta.min(count as i32 - 1 - most).max(-least)
        };
        let by = (
            shift(by.0, self.columns, |cell| cell.column),
            shift(by.1, self.rows, |cell| cell.row),
        );
        let mut taken: Vec<Cell> = (0..cells.len())
            .filter(|index| !moving.contains(index))
            .map(|index| cells[index])
            .collect();
        let mut result = cells.to_vec();
        for &index in moving {
            let Some(cell) = result.get_mut(index) else {
                continue;
            };
            let wanted = Cell::new(
                cell.column.saturating_add_signed(by.0),
                cell.row.saturating_add_signed(by.1),
            );
            *cell = self.free_near(wanted, &taken).unwrap_or(*cell);
            taken.push(*cell);
        }
        result
    }
}

pub fn neighbour(cells: &[Cell], from: usize, (right, down): (i32, i32)) -> Option<usize> {
    let start = cells.get(from)?;
    let ahead = |cell: &Cell| {
        let across = cell.column as i32 - start.column as i32;
        let below = cell.row as i32 - start.row as i32;
        let (along, aside) = match right {
            0 => (below * down, across.abs()),
            _ => (across * right, below.abs()),
        };
        (along > 0).then_some((aside * 2 + along, aside))
    };
    let reachable = cells.iter().enumerate();
    reachable
        .filter_map(|(index, cell)| ahead(cell).map(|cost| (cost, index)))
        .min()
        .map(|(_, index)| index)
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Places(Vec<(String, Cell)>);

impl Places {
    pub fn parse(text: &str) -> Self {
        let mut places = Self::default();
        for line in text.lines() {
            let mut parts = line.splitn(3, ' ');
            let mut number = || parts.next().and_then(|part| part.parse().ok());
            if let (Some(column), Some(row)) = (number(), number())
                && let Some(name) = parts.next().filter(|name| !name.is_empty())
            {
                places.put(name, Cell::new(column, row));
            }
        }
        places
    }

    pub fn text(&self) -> String {
        let writable = self.0.iter().filter(|(name, _)| !name.contains(['\n', '\r']));
        writable
            .map(|(name, cell)| alloc::format!("{} {} {name}\n", cell.column, cell.row))
            .collect()
    }

    pub const fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn of(&self, name: &str) -> Option<Cell> {
        self.0.iter().find(|(own, _)| own == name).map(|&(_, cell)| cell)
    }

    pub fn put(&mut self, name: &str, cell: Cell) {
        match self.0.iter_mut().find(|(own, _)| own == name) {
            Some((_, old)) => *old = cell,
            None => self.0.push((String::from(name), cell)),
        }
    }

    pub fn rename(&mut self, old: &str, new: &str) {
        if let Some(cell) = self.of(old) {
            self.0.retain(|(own, _)| own != old && own != new);
            self.put(new, cell);
        }
    }

    pub fn clear(&mut self) {
        self.0.clear();
    }
}
