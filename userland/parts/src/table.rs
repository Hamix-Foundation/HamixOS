use alloc::vec::Vec;

use hxfs_volume::Disk;

use crate::classic::{self, CODE_BYTES, Sector};
use crate::guid::{Entries, Guid};
use crate::sectors::{SECTOR, SECTORS_PER_BLOCK, read_sectors, write_sectors};
use crate::sketch::{ALIGNMENT, Sketch};
use crate::{Kind, Part, PartError, Range, Scheme};

#[derive(Clone, Debug)]
enum Label {
    Classic,
    Guid(Entries),
}

#[derive(Clone, Debug)]
pub struct Table {
    first: Sector,
    label: Label,
    sectors: u64,
}

impl Table {
    pub fn read(disk: &mut impl Disk) -> Result<Option<Self>, PartError> {
        let sectors = disk.blocks() * SECTORS_PER_BLOCK;
        let mut first = [0; SECTOR];
        read_sectors(disk, 0, &mut first)?;
        if !classic::is_labelled(&first) {
            return Ok(None);
        }
        let label = match classic::is_protective(&first) {
            true => Label::Guid(Entries::read(disk, sectors)?.ok_or(PartError::Damaged)?),
            false => Label::Classic,
        };
        Ok(Some(Self { first, label, sectors }))
    }

    pub fn empty(scheme: Scheme, disk: &impl Disk, id: Guid) -> Result<Self, PartError> {
        let sectors = disk.blocks() * SECTORS_PER_BLOCK;
        let (first, label) = match scheme {
            Scheme::Classic => {
                let [a, b, c, d, ..] = id;
                (classic::empty(u32::from_le_bytes([a, b, c, d])), Label::Classic)
            }
            Scheme::Guid => (classic::protective(sectors), Label::Guid(Entries::empty(sectors, id)?)),
        };
        Ok(Self { first, label, sectors })
    }

    pub const fn scheme(&self) -> Scheme {
        match self.label {
            Label::Classic => Scheme::Classic,
            Label::Guid(_) => Scheme::Guid,
        }
    }

    pub fn parts(&self) -> Vec<Part> {
        let mut parts = match &self.label {
            Label::Classic => classic::parts(&self.first),
            Label::Guid(entries) => entries.parts(),
        };
        parts.sort_by_key(|part| part.range.start);
        parts
    }

    fn usable(&self) -> Range {
        let whole = match &self.label {
            Label::Classic => Range {
                start: 1,
                sectors: self.sectors.min(u32::MAX.into()).saturating_sub(1),
            },
            Label::Guid(entries) => entries.usable(),
        };
        let start = whole.start.next_multiple_of(ALIGNMENT);
        let end = whole.end() / ALIGNMENT * ALIGNMENT;
        Range {
            start,
            sectors: end.saturating_sub(start),
        }
    }

    pub fn sketch(&self) -> Sketch {
        Sketch {
            usable: self.usable(),
            parts: self.parts(),
            most: match self.label {
                Label::Classic => classic::ENTRIES,
                Label::Guid(_) => usize::MAX,
            },
        }
    }

    pub fn free(&self) -> Vec<Range> {
        self.sketch().free()
    }

    pub fn add(&mut self, kind: Kind, range: Range, id: Guid) -> Result<u32, PartError> {
        self.sketch().check(range)?;
        match &mut self.label {
            Label::Classic => classic::add(&mut self.first, kind, range),
            Label::Guid(entries) => entries.add(kind, range, id),
        }
    }

    pub fn remove(&mut self, number: u32) -> Result<(), PartError> {
        if !self.parts().iter().any(|part| part.number == number) {
            return Err(PartError::NotFound);
        }
        match &mut self.label {
            Label::Classic => classic::remove(&mut self.first, number),
            Label::Guid(entries) => entries.remove(number),
        }
        Ok(())
    }

    pub fn set_boot_code(&mut self, code: &[u8]) -> Result<(), PartError> {
        let place = self.first[..CODE_BYTES].get_mut(..code.len());
        place.ok_or(PartError::TooLarge)?.copy_from_slice(code);
        Ok(())
    }

    pub fn write(&self, disk: &mut impl Disk) -> Result<(), PartError> {
        if let Label::Guid(entries) = &self.label {
            entries.write(disk)?;
        }
        write_sectors(disk, 0, &self.first)?;
        disk.flush()?;
        Ok(())
    }
}
