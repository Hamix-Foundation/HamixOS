use alloc::sync::Arc;
use alloc::vec::Vec;

use hxproto::Bytes;
use hxproto::Cap;
use hxproto::root::{Error, MIN_GRANT_BITS, Processor, SERVER_NAME_BYTES, Server, ServerInfo, Usage};
use hxrt::sync::Mutex;

use crate::Child;
use crate::names::Registry;
use crate::pool::{BlockId, Pool};

pub const MAX_GRANT_BITS: u8 = 30;

pub struct Shared {
    pub pool: Pool,
    pub children: Vec<Child>,
    pub names: Registry,
    pub processor: Processor,
}

pub struct Root(pub Arc<Mutex<Shared>>);

impl Root {
    fn give(
        &self,
        badge: usize,
        size_bits: u8,
        record: impl FnOnce(&mut Child, BlockId, usize) -> Result<(), Error>,
    ) -> Result<Cap, Error> {
        if !(MIN_GRANT_BITS..=MAX_GRANT_BITS).contains(&size_bits) {
            return Err(Error::BadSize);
        }
        let mut shared = self.0.lock();
        let Shared { pool, children, .. } = &mut *shared;
        let child = children.iter_mut().find(|c| c.id == badge).ok_or(Error::Unknown)?;
        let bytes = 1usize << size_bits;
        if child.used.saturating_add(bytes) > child.limit {
            return Err(Error::Quota);
        }
        let block = pool.alloc(size_bits).map_err(|_| Error::NoMemory)?;
        if let Err(e) = record(child, block, bytes) {
            let _ = pool.release(block);
            return Err(e);
        }
        Ok(Cap::Slot(pool.cap(block)))
    }
}

impl Server for Root {
    fn memory(&mut self, caller: &hxproto::Caller, size_bits: u8) -> Result<Cap, Error> {
        self.give(caller.badge, size_bits, |child, block, bytes| {
            child.grant(block, bytes);
            Ok(())
        })
    }

    fn lend(&mut self, caller: &hxproto::Caller, size_bits: u8, id: u64) -> Result<Cap, Error> {
        self.give(caller.badge, size_bits, |child, block, bytes| {
            child.lend(id, block, bytes).map_err(|_| Error::NotLent)
        })
    }

    fn reclaim(&mut self, caller: &hxproto::Caller, id: u64) -> Result<(), Error> {
        let mut shared = self.0.lock();
        let Shared { pool, children, .. } = &mut *shared;
        let child = children
            .iter_mut()
            .find(|c| c.id == caller.badge)
            .ok_or(Error::Unknown)?;
        let block = child.take_lent(id).ok_or(Error::NotLent)?;
        pool.release(block).map_err(|_| Error::NoMemory)
    }

    fn processor(&mut self, _: &hxproto::Caller) -> Result<Processor, Error> {
        Ok(self.0.lock().processor)
    }

    fn server(&mut self, _: &hxproto::Caller, index: u32) -> Result<Option<ServerInfo>, Error> {
        let shared = self.0.lock();
        Ok(shared.children.get(index as usize).map(|child| {
            let program = child.name.split_whitespace().next().unwrap_or("");
            let name = program.rsplit('/').next().unwrap_or("").as_bytes();
            ServerInfo {
                id: child.id as u64,
                memory: child.used as u64,
                cpu_us: child.cpu_time_us(),
                name: Bytes::from_slice(&name[..name.len().min(SERVER_NAME_BYTES)]).unwrap_or_default(),
            }
        }))
    }

    fn system_usage(&mut self, _: &hxproto::Caller) -> Result<Usage, Error> {
        let shared = self.0.lock();
        let (total, free) = (shared.pool.total_bytes(), shared.pool.free_bytes());
        Ok(Usage {
            limit: total as u64,
            used: total.saturating_sub(free) as u64,
        })
    }

    fn usage(&mut self, caller: &hxproto::Caller) -> Result<Usage, Error> {
        let shared = self.0.lock();
        let child = shared
            .children
            .iter()
            .find(|c| c.id == caller.badge)
            .ok_or(Error::Unknown)?;
        Ok(Usage {
            limit: child.limit as u64,
            used: child.used as u64,
        })
    }
}
