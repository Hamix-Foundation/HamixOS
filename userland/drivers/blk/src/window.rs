use alloc::vec::Vec;

use hxdriver::DeviceError;
use hxdriver::confine::Exposure;
use hxproto::transport::{BULK_PAGES, Bulk};
use hxrt::sys::abi::CPtr;

pub struct Window {
    bulk: Bulk,
    physical: Vec<u64>,
    _exposures: Vec<Exposure>,
}

impl Window {
    pub fn new() -> Result<Self, DeviceError> {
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

    pub fn pages(&self, count: u32) -> Option<&[u64]> {
        self.physical.get(..count as usize).filter(|p| !p.is_empty())
    }
}
