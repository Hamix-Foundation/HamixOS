use alloc::collections::BTreeMap;
use alloc::vec::Vec;

use hxdriver::DeviceError;
use hxdriver::confine::Exposure;
use hxproto::Caller;
use hxproto::blk::{BLOCK_BYTES, Error};
use hxproto::transport::{BULK_PAGES, Bulk};
use hxrt::sys::abi::CPtr;

use crate::disk::Span;

const CLIENTS_MAX: usize = 4;

pub struct Window {
    bulk: Bulk,
    physical: Vec<u64>,
    _exposures: Vec<Exposure>,
}

impl Window {
    fn new() -> Result<Self, DeviceError> {
        let mut bulk = Bulk::create().map_err(|_| DeviceError::NotFound)?;
        bulk.bytes_mut().fill(0);
        let exposures: Vec<Exposure> = (0..BULK_PAGES as u8)
            .filter_map(|i| bulk.page(i))
            .map(Exposure::of)
            .collect::<Result<_, _>>()?;
        let physical = exposures.iter().map(|e| e.address).collect();
        Ok(Self {
            bulk,
            physical,
            _exposures: exposures,
        })
    }

    pub fn page(&self, index: u8) -> Option<CPtr> {
        self.bulk.page(index)
    }

    pub fn span(&mut self, count: u32) -> Option<Span<'_>> {
        let count = count as usize;
        Some(Span {
            pages: self.physical.get(..count).filter(|p| !p.is_empty())?,
            bytes: self.bulk.bytes_mut().get_mut(..count * BLOCK_BYTES)?,
        })
    }
}

#[derive(Default)]
pub struct Windows(BTreeMap<usize, Window>);

impl Windows {
    pub fn of(&mut self, client: &Caller) -> Result<&mut Window, Error> {
        if !self.0.contains_key(&client.badge) {
            if self.0.len() == CLIENTS_MAX {
                return Err(Error::Invalid);
            }
            let window = Window::new().map_err(|_| Error::Io)?;
            self.0.insert(client.badge, window);
        }
        self.0.get_mut(&client.badge).ok_or(Error::Invalid)
    }
}
