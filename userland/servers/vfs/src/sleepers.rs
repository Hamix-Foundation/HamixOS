use alloc::collections::VecDeque;

use hxproto::vfs::Error;
use hxrt::sys::abi::CPtr;

use crate::handles::{Event, HandleId};
use crate::namespace::Vnode;
use crate::share::has_share;

const SLEEPER_LIMIT: usize = 4096;
const SLEEPERS_PER_HANDLE: usize = 256;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Place {
    pub node: Vnode,
    pub offset: u64,
}

struct Sleeper {
    place: Place,
    handle: HandleId,
    uid: u32,
    ticket: u64,
    signal: CPtr,
}

impl Sleeper {
    fn wake(self) {
        hxrt::sys::signal(self.signal);
        self.discard();
    }

    fn discard(self) {
        let _ = hxrt::space::destroy(self.signal);
    }
}

pub struct Sleepers(VecDeque<Sleeper>);

impl Sleepers {
    pub const fn new() -> Self {
        Self(VecDeque::new())
    }

    fn has_room(&self, handle: HandleId, uid: u32) -> bool {
        self.0.len() < SLEEPER_LIMIT
            && self.0.iter().filter(|s| s.handle == handle).count() < SLEEPERS_PER_HANDLE
            && has_share(self.0.iter().map(|s| s.uid), uid, SLEEPER_LIMIT)
    }

    pub fn enter(
        &mut self,
        place: Place,
        (handle, uid): (HandleId, u32),
        ticket: u64,
        signal: CPtr,
    ) -> Result<(), Error> {
        self.leave(handle, ticket);
        let sleeper = Sleeper {
            place,
            handle,
            uid,
            ticket,
            signal,
        };
        if !self.has_room(handle, uid) || self.0.try_reserve(1).is_err() {
            sleeper.discard();
            return Err(Error::NoMemory);
        }
        self.0.push_back(sleeper);
        Ok(())
    }

    pub fn leave(&mut self, handle: HandleId, ticket: u64) -> bool {
        let at = self.0.iter().position(|s| s.handle == handle && s.ticket == ticket);
        match at.and_then(|at| self.0.remove(at)) {
            Some(sleeper) => {
                sleeper.discard();
                true
            }
            None => false,
        }
    }

    pub fn wake(&mut self, place: Place, limit: u32) -> u32 {
        let mut woken = 0;
        let mut at = 0;
        while at < self.0.len() && woken < limit {
            if self.0[at].place != place {
                at += 1;
                continue;
            }
            if let Some(sleeper) = self.0.remove(at) {
                sleeper.wake();
                woken += 1;
            }
        }
        woken
    }

    pub fn settle(&mut self, events: &[Event]) {
        for event in events {
            if let Event::HandleClosed(closed) = event {
                while let Some(at) = self.0.iter().position(|s| s.handle == *closed) {
                    self.0.remove(at).into_iter().for_each(Sleeper::wake);
                }
            }
        }
    }
}
