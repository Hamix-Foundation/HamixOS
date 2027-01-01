use alloc::collections::BTreeMap;
use alloc::vec::Vec;

use hxproto::transport::Bulk;
use hxproto::vfs::Error;
use hxrt::sys::abi::CPtr;

const WINDOWS: usize = 32;
const SESSION_WINDOWS: usize = 4;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Holder {
    File,
    Process,
}

struct Bound {
    session: usize,
    holder: Holder,
    bulk: Bulk,
}

pub struct Windows {
    bound: BTreeMap<usize, Bound>,
    idle: Vec<Bulk>,
    staged: Vec<u8>,
}

impl Windows {
    pub const fn new() -> Self {
        Self {
            bound: BTreeMap::new(),
            idle: Vec::new(),
            staged: Vec::new(),
        }
    }

    pub fn page(
        &mut self,
        badge: usize,
        session: usize,
        holder: Holder,
        index: u8,
        live: impl Fn(usize) -> bool,
    ) -> Result<CPtr, Error> {
        if !self.bound.contains_key(&badge) {
            self.bind(badge, session, holder, live)?;
        }
        self.bound
            .get(&badge)
            .and_then(|w| w.bulk.page(index))
            .ok_or(Error::Invalid)
    }

    pub fn bound(&mut self, badge: usize) -> Result<&mut [u8], Error> {
        self.bound
            .get_mut(&badge)
            .map(|w| w.bulk.bytes_mut())
            .ok_or(Error::Invalid)
    }

    pub fn stage(&mut self, badge: usize, count: usize) -> Result<Vec<u8>, Error> {
        let window = self.bound.get(&badge).ok_or(Error::Invalid)?;
        window
            .bulk
            .copy_to(&mut self.staged, count)
            .map_err(|_| Error::NoMemory)?;
        Ok(core::mem::take(&mut self.staged))
    }

    pub fn unstage(&mut self, staged: Vec<u8>) {
        self.staged = staged;
    }

    pub fn unbind(&mut self, badge: usize) {
        if let Some(window) = self.bound.remove(&badge) {
            window.bulk.withdraw();
            if self.idle.try_reserve(1).is_ok() {
                self.idle.push(window.bulk);
            }
        }
    }

    fn bind(
        &mut self,
        badge: usize,
        session: usize,
        holder: Holder,
        live: impl Fn(usize) -> bool,
    ) -> Result<(), Error> {
        let stale: Vec<usize> = self.bound.keys().copied().filter(|&b| !live(b)).collect();
        stale.into_iter().for_each(|b| self.unbind(b));
        if self.bound.values().filter(|w| w.session == session).count() == SESSION_WINDOWS {
            return Err(Error::Busy);
        }
        let held = self.bound.values().filter(|w| w.holder == holder).count();
        let mut bulk = match self.idle.pop() {
            Some(w) if held < WINDOWS => w,
            None if held < WINDOWS => Bulk::create().map_err(|_| Error::NoMemory)?,
            Some(w) => {
                self.idle.push(w);
                return Err(Error::Busy);
            }
            None => return Err(Error::Busy),
        };
        bulk.bytes_mut().fill(0);
        self.bound.insert(badge, Bound { session, holder, bulk });
        Ok(())
    }
}
