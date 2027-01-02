use alloc::vec::Vec;

use hxfs_volume::{Disk, DiskError};
use hxparts::{Kind, Part, PartError, Range, SECTORS_PER_BLOCK, Scheme, Sketch, Table};

use crate::MEBIBYTE;
use crate::arrange::{LEAST_SWAP, Needs, ROOMY_BOOT};
use crate::listing::{DiskState, FoundDisk};
use crate::plan::{Layout, NewPart, PlanError};

const USUAL_SWAP: u64 = 2048 * MEBIBYTE;
const ROOMY_FREE: u64 = 8192 * MEBIBYTE;
const SWAP_SHARE: u64 = 8;

pub const OWN_KINDS: [Kind; 3] = [Kind::Boot, Kind::Volume, Kind::Swap];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Area {
    Part { part: Part, is_new: bool },
    Free(Range),
}

impl Area {
    pub const fn range(&self) -> Range {
        match self {
            Self::Part { part, .. } => part.range,
            Self::Free(range) => *range,
        }
    }
}

struct Blank {
    sectors: u64,
}

impl Disk for Blank {
    fn blocks(&self) -> u64 {
        self.sectors / SECTORS_PER_BLOCK
    }

    fn read(&mut self, _: u64, out: &mut [u8]) -> Result<(), DiskError> {
        out.fill(0);
        Ok(())
    }

    fn write(&mut self, _: u64, _: &[u8]) -> Result<(), DiskError> {
        Err(DiskError::OutOfRange)
    }

    fn flush(&mut self) -> Result<(), DiskError> {
        Ok(())
    }
}

pub fn usual_swap(room: u64) -> u64 {
    let size = (room / SWAP_SHARE).min(USUAL_SWAP) / MEBIBYTE * MEBIBYTE;
    if size < LEAST_SWAP { 0 } else { size }
}

pub struct Editor {
    number: u32,
    sectors: u64,
    needs: Needs,
    found: Option<Sketch>,
    sketch: Option<Sketch>,
    label: Option<Scheme>,
    removed: Vec<u32>,
    created: Vec<u32>,
}

impl Editor {
    pub fn new(disk: &FoundDisk, needs: Needs) -> Self {
        let found = match disk.state {
            DiskState::Labelled(_) => disk.sketch.clone(),
            _ => None,
        };
        Self {
            number: disk.number,
            sectors: disk.sectors,
            needs,
            sketch: found.clone(),
            found,
            label: None,
            removed: Vec::new(),
            created: Vec::new(),
        }
    }

    pub fn is_of(&self, disk: &FoundDisk) -> bool {
        self.number == disk.number && self.sectors == disk.sectors
    }

    pub const fn has_table(&self) -> bool {
        self.sketch.is_some()
    }

    pub fn is_changed(&self) -> bool {
        self.label.is_some() || !self.removed.is_empty() || !self.created.is_empty()
    }

    pub fn reset(&mut self) {
        self.sketch.clone_from(&self.found);
        self.label = None;
        self.removed.clear();
        self.created.clear();
    }

    pub fn start_over(&mut self, scheme: Scheme) -> Result<(), PartError> {
        let blank = Blank { sectors: self.sectors };
        if scheme == Scheme::Classic && u32::try_from(self.sectors).is_err() {
            return Err(PartError::TooLarge);
        }
        self.sketch = Some(Table::empty(scheme, &blank, [1; 16])?.sketch());
        self.label = Some(scheme);
        self.removed.clear();
        self.created.clear();
        Ok(())
    }

    pub fn areas(&self) -> Vec<Area> {
        let Some(sketch) = &self.sketch else {
            return Vec::new();
        };
        let parts = sketch.parts.iter().map(|&part| Area::Part {
            part,
            is_new: self.created.contains(&part.number),
        });
        let mut areas: Vec<Area> = parts.chain(sketch.free().into_iter().map(Area::Free)).collect();
        areas.sort_by_key(|area| area.range().start);
        areas
    }

    pub fn missing(&self) -> impl Iterator<Item = Kind> {
        let parts = self.sketch.as_ref().map_or(&[][..], |sketch| &sketch.parts);
        OWN_KINDS.into_iter().filter(move |kind| {
            let is_ours = |part: &Part| part.kind == *kind && self.created.contains(&part.number);
            !parts.iter().any(is_ours)
        })
    }

    pub const fn least(&self, kind: Kind) -> u64 {
        match kind {
            Kind::Boot => self.needs.boot.next_multiple_of(MEBIBYTE),
            Kind::Volume => self.needs.system.next_multiple_of(MEBIBYTE),
            _ => LEAST_SWAP,
        }
    }

    pub fn usual(&self, kind: Kind, free: Range) -> u64 {
        let least = self.least(kind);
        let usual = match kind {
            Kind::Boot if free.sectors >= ROOMY_FREE => least.max(ROOMY_BOOT),
            Kind::Boot => least,
            Kind::Swap => usual_swap(free.sectors.saturating_sub(self.needs.system)).max(least),
            _ => free.sectors,
        };
        usual.min(free.sectors)
    }

    pub fn create(&mut self, kind: Kind, free: Range, sectors: u64) -> Result<(), PlanError> {
        if !self.missing().any(|missing| missing == kind) {
            return Err(PlanError::Twice(kind));
        }
        if sectors < self.least(kind) {
            return Err(PlanError::TooSmall(kind));
        }
        let sketch = self.sketch.as_mut().ok_or(PlanError::NoTable)?;
        let range = Range {
            start: free.start,
            sectors,
        };
        let number = sketch.add(kind, range)?;
        self.created.push(number);
        Ok(())
    }

    fn largest_free(&self) -> Option<Range> {
        let free = self.sketch.as_ref()?.free();
        free.into_iter().max_by_key(|free| free.sectors)
    }

    pub fn fill(&mut self) -> Result<(), PlanError> {
        let before = (self.sketch.clone(), self.created.clone());
        let missing: Vec<Kind> = self.missing().collect();
        let filled = [Kind::Boot, Kind::Swap, Kind::Volume]
            .into_iter()
            .filter(|kind| missing.contains(kind))
            .try_for_each(|kind| {
                let free = self.largest_free().ok_or(PlanError::DiskTooSmall)?;
                match kind {
                    Kind::Swap if usual_swap(free.sectors.saturating_sub(self.needs.system)) == 0 => Ok(()),
                    _ => self.create(kind, free, self.usual(kind, free)),
                }
            });
        if filled.is_err() {
            (self.sketch, self.created) = before;
        }
        filled
    }

    pub fn delete(&mut self, number: u32) -> Result<(), PartError> {
        self.sketch.as_mut().ok_or(PartError::NotFound)?.remove(number)?;
        match self.created.iter().position(|&created| created == number) {
            Some(at) => {
                self.created.remove(at);
            }
            None => self.removed.push(number),
        }
        Ok(())
    }

    pub fn lost(&self) -> usize {
        let found = self.found.as_ref().map_or(0, |found| found.parts.len());
        match self.label {
            Some(_) => found,
            None => self.removed.len(),
        }
    }

    pub fn layout(&self) -> Layout {
        let parts = self.sketch.as_ref().map_or(&[][..], |sketch| &sketch.parts);
        let created = parts.iter().filter(|part| self.created.contains(&part.number));
        Layout::Manual {
            label: self.label,
            removed: self.removed.clone(),
            created: created
                .map(|&Part { kind, range, .. }| NewPart { kind, range })
                .collect(),
        }
    }
}
