use alloc::collections::{BTreeMap, VecDeque};
use alloc::vec::Vec;

use crate::Bytes;
use crate::vfs::IO_BYTES;

pub struct Drafts {
    limit: usize,
    outgoing: BTreeMap<usize, Vec<u8>>,
    incoming: BTreeMap<usize, VecDeque<u8>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refused {
    Oversized,
    NoMemory,
}

impl Drafts {
    pub const fn new(limit: usize) -> Self {
        Self {
            limit,
            outgoing: BTreeMap::new(),
            incoming: BTreeMap::new(),
        }
    }

    pub fn stage(&mut self, owner: usize, part: &[u8], first: bool) -> Result<(), Refused> {
        let draft = self.outgoing.entry(owner).or_default();
        if first {
            draft.clear();
        }
        if draft.len() + part.len() > self.limit {
            self.outgoing.remove(&owner);
            return Err(Refused::Oversized);
        }
        if draft.try_reserve(part.len()).is_err() {
            self.outgoing.remove(&owner);
            return Err(Refused::NoMemory);
        }
        draft.extend_from_slice(part);
        Ok(())
    }

    pub fn finish(&mut self, owner: usize, last: &[u8], staged: bool) -> Result<Vec<u8>, Refused> {
        let mut message = match staged {
            true => self.outgoing.remove(&owner).unwrap_or_default(),
            false => Vec::new(),
        };
        if message.len() + last.len() > self.limit {
            return Err(Refused::Oversized);
        }
        message.try_reserve(last.len()).map_err(|_| Refused::NoMemory)?;
        message.extend_from_slice(last);
        Ok(message)
    }

    pub fn hand_out(&mut self, owner: usize, message: &[u8], count: usize) -> Bytes<IO_BYTES> {
        let wanted = &message[..count.min(message.len())];
        let (now, later) = wanted.split_at(wanted.len().min(IO_BYTES));
        match later.is_empty() {
            true => self.incoming.remove(&owner),
            false => self.incoming.insert(owner, later.iter().copied().collect()),
        };
        Bytes::from_slice(now).unwrap_or_default()
    }

    pub fn rest(&mut self, owner: usize) -> Bytes<IO_BYTES> {
        let Some(kept) = self.incoming.get_mut(&owner) else {
            return Bytes::new();
        };
        let part: Vec<u8> = kept.drain(..kept.len().min(IO_BYTES)).collect();
        if kept.is_empty() {
            self.incoming.remove(&owner);
        }
        Bytes::from_slice(&part).unwrap_or_default()
    }

    pub fn retain(&mut self, live: impl Fn(usize) -> bool) {
        self.outgoing.retain(|&owner, _| live(owner));
        self.incoming.retain(|&owner, _| live(owner));
    }

    pub fn forget(&mut self, owner: usize) {
        self.outgoing.remove(&owner);
        self.incoming.remove(&owner);
    }
}
