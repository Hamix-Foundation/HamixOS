use alloc::collections::VecDeque;
use alloc::vec::Vec;

use hxproto::vfs::{Error, FileLock, msg};
use hxproto::{Caller, Deferred};
use hxrt::sys::abi::CPtr;

use crate::handles::{Event, HandleId};
use crate::namespace::Vnode;
use crate::pipe::Wait;
use crate::share::has_share;

const LOCK_LIMIT: usize = 4096;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Owner {
    Description(usize),
    Session(usize),
}

impl Owner {
    fn same_family(self, other: Self) -> bool {
        matches!(
            (self, other),
            (Self::Description(_), Self::Description(_)) | (Self::Session(_), Self::Session(_))
        )
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Range {
    start: u64,
    end: u64,
}

impl Range {
    pub const WHOLE: Self = Self {
        start: 0,
        end: u64::MAX,
    };

    pub fn new(start: u64, length: u64) -> Result<Self, Error> {
        let end = match length {
            0 => u64::MAX,
            _ => start.checked_add(length).ok_or(Error::Invalid)?,
        };
        (start < end).then_some(Self { start, end }).ok_or(Error::Invalid)
    }

    fn overlaps(self, other: Self) -> bool {
        self.start < other.end && other.start < self.end
    }

    fn without(self, hole: Self) -> [Option<Self>; 2] {
        let part = |start: u64, end: u64| (start < end).then_some(Self { start, end });
        [
            part(self.start, self.end.min(hole.start)),
            part(self.start.max(hole.end), self.end),
        ]
    }

    const fn length(self) -> u64 {
        match self.end {
            u64::MAX => 0,
            end => end - self.start,
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Lock {
    pub node: Vnode,
    pub owner: Owner,
    pub range: Range,
    pub exclusive: bool,
    pub process: u32,
    pub uid: u32,
}

impl Lock {
    fn blocks(&self, wanted: &Self) -> bool {
        self.node == wanted.node
            && self.owner != wanted.owner
            && self.owner.same_family(wanted.owner)
            && (self.exclusive || wanted.exclusive)
            && self.range.overlaps(wanted.range)
    }
}

enum Notice {
    Reply(Deferred),
    Signal { ticket: u64, signal: CPtr },
}

impl Notice {
    fn give(self, outcome: Result<(), Error>) {
        match self {
            Self::Reply(reply) => reply.reply::<msg::lock>(outcome),
            Self::Signal { signal, .. } => {
                hxrt::sys::signal(signal);
                let _ = hxrt::space::destroy(signal);
            }
        }
    }
}

struct Waiter {
    lock: Lock,
    handle: HandleId,
    notice: Notice,
}

pub struct Locks {
    held: Vec<Lock>,
    waiting: VecDeque<Waiter>,
}

impl Locks {
    pub const fn new() -> Self {
        Self {
            held: Vec::new(),
            waiting: VecDeque::new(),
        }
    }

    pub fn obstacle(&self, wanted: &Lock) -> Option<FileLock> {
        self.held.iter().find(|held| held.blocks(wanted)).map(|held| FileLock {
            exclusive: held.exclusive,
            start: held.range.start,
            length: held.range.length(),
            process: held.process,
        })
    }

    fn would_deadlock(&self, wanted: &Lock) -> bool {
        let mut reached: Vec<Owner> = Vec::new();
        let mut pending = alloc::vec![*wanted];
        while let Some(lock) = pending.pop() {
            for owner in self.held.iter().filter(|h| h.blocks(&lock)).map(|h| h.owner) {
                if owner == wanted.owner {
                    return true;
                }
                if !reached.contains(&owner) {
                    reached.push(owner);
                    pending.extend(self.waiting.iter().filter(|w| w.lock.owner == owner).map(|w| w.lock));
                }
            }
        }
        false
    }

    fn cut(&mut self, node: Vnode, owner: Owner, range: Range) {
        let mut kept = Vec::with_capacity(self.held.len() + 1);
        for held in self.held.drain(..) {
            if held.node != node || held.owner != owner || !held.range.overlaps(range) {
                kept.push(held);
                continue;
            }
            let parts = held.range.without(range).into_iter().flatten();
            kept.extend(parts.map(|range| Lock { range, ..held }));
        }
        self.held = kept;
    }

    fn grant(&mut self, lock: Lock) -> Result<(), Error> {
        let holders = self.held.iter().map(|held| held.uid);
        if self.held.len() >= LOCK_LIMIT || !has_share(holders, lock.uid, LOCK_LIMIT) {
            return Err(Error::NoLocks);
        }
        self.cut(lock.node, lock.owner, lock.range);
        self.held.push(lock);
        Ok(())
    }

    fn try_acquire(&mut self, lock: Lock) -> Result<bool, Error> {
        if self.obstacle(&lock).is_some() {
            return Ok(false);
        }
        self.grant(lock)?;
        self.serve();
        Ok(true)
    }

    fn enqueue(&mut self, lock: Lock, handle: HandleId, notice: Notice) {
        self.waiting.push_back(Waiter { lock, handle, notice });
    }

    fn may_wait(&self, lock: &Lock) -> Result<(), Error> {
        let waiting = self.waiting.iter().map(|waiter| waiter.lock.uid);
        match () {
            () if self.would_deadlock(lock) => Err(Error::Deadlock),
            () if self.waiting.len() >= LOCK_LIMIT || !has_share(waiting, lock.uid, LOCK_LIMIT) => Err(Error::NoLocks),
            () => Ok(()),
        }
    }

    pub fn acquire(&mut self, caller: &Caller, handle: HandleId, lock: Lock, wait: Wait) -> Result<(), Error> {
        if self.try_acquire(lock)? {
            return Ok(());
        }
        if wait == Wait::Never {
            return Err(Error::WouldBlock);
        }
        self.may_wait(&lock)?;
        let reply = caller.defer().ok_or(Error::NoMemory)?;
        self.enqueue(lock, handle, Notice::Reply(reply));
        Ok(())
    }

    pub fn acquire_later(&mut self, handle: HandleId, lock: Lock, ticket: u64, signal: CPtr) -> Result<bool, Error> {
        let acquired = self.try_acquire(lock);
        let waits = acquired == Ok(false);
        match waits.then(|| self.may_wait(&lock)) {
            Some(Ok(())) => {
                self.enqueue(lock, handle, Notice::Signal { ticket, signal });
                acquired
            }
            refused => {
                let _ = hxrt::space::destroy(signal);
                refused.unwrap_or(Ok(())).and(acquired)
            }
        }
    }

    pub fn leave(&mut self, handle: HandleId, wanted: u64) -> bool {
        let at = self
            .waiting
            .iter()
            .position(|w| w.handle == handle && matches!(w.notice, Notice::Signal { ticket, .. } if ticket == wanted));
        let left = at.and_then(|at| self.waiting.remove(at));
        if let Some(Waiter {
            notice: Notice::Signal { signal, .. },
            ..
        }) = &left
        {
            let _ = hxrt::space::destroy(*signal);
        }
        left.is_some()
    }

    pub fn release(&mut self, node: Vnode, owner: Owner, range: Range) {
        self.cut(node, owner, range);
        self.serve();
    }

    fn serve(&mut self) {
        let mut at = 0;
        while at < self.waiting.len() {
            if self.obstacle(&self.waiting[at].lock).is_some() {
                at += 1;
                continue;
            }
            if let Some(waiter) = self.waiting.remove(at) {
                let granted = self.grant(waiter.lock);
                waiter.notice.give(granted);
            }
        }
    }

    fn cancel(&mut self, handle: HandleId) {
        while let Some(at) = self.waiting.iter().position(|w| w.handle == handle) {
            if let Some(waiter) = self.waiting.remove(at) {
                waiter.notice.give(Err(Error::BadHandle));
            }
        }
    }

    pub fn settle(&mut self, events: Vec<Event>) {
        if events.is_empty() || self.held.is_empty() && self.waiting.is_empty() {
            return;
        }
        for event in events {
            match event {
                Event::HandleClosed(handle) => self.cancel(handle),
                Event::DescriptionFreed(description) => {
                    self.held.retain(|l| l.owner != Owner::Description(description));
                }
                Event::SessionEnded(session) => {
                    self.held.retain(|l| l.owner != Owner::Session(session));
                }
            }
        }
        self.serve();
    }
}
