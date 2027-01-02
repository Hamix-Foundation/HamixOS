use alloc::vec::Vec;

use crate::sectors::SECTOR;
use crate::{Kind, Part, PartError, Range};

pub const ALIGNMENT: u64 = (1 << 20) / SECTOR as u64;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Sketch {
    pub usable: Range,
    pub parts: Vec<Part>,
    pub most: usize,
}

impl Sketch {
    pub fn free(&self) -> Vec<Range> {
        let mut free = Vec::new();
        let mut at = self.usable.start;
        let limit = self.usable.end();
        for part in &self.parts {
            let end = (part.range.start / ALIGNMENT * ALIGNMENT).min(limit);
            if end > at {
                free.push(Range {
                    start: at,
                    sectors: end - at,
                });
            }
            at = at.max(part.range.end().checked_next_multiple_of(ALIGNMENT).unwrap_or(u64::MAX));
        }
        if limit > at {
            free.push(Range {
                start: at,
                sectors: limit - at,
            });
        }
        free
    }

    pub fn check(&self, range: Range) -> Result<(), PartError> {
        let is_inside = |free: &Range| free.start <= range.start && range.end() <= free.end();
        match range.sectors > 0 && self.free().iter().any(is_inside) {
            true if self.parts.len() < self.most => Ok(()),
            true => Err(PartError::Full),
            false => Err(PartError::Occupied),
        }
    }

    pub fn add(&mut self, kind: Kind, range: Range) -> Result<u32, PartError> {
        self.check(range)?;
        let is_taken = |number: &u32| self.parts.iter().any(|part| part.number == *number);
        let number = (1..).find(|number| !is_taken(number)).ok_or(PartError::Full)?;
        let at = self.parts.partition_point(|part| part.range.start < range.start);
        self.parts.insert(at, Part { number, kind, range });
        Ok(number)
    }

    pub fn remove(&mut self, number: u32) -> Result<(), PartError> {
        let at = self.parts.iter().position(|part| part.number == number);
        self.parts.remove(at.ok_or(PartError::NotFound)?);
        Ok(())
    }
}
