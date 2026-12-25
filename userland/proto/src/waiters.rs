use alloc::collections::VecDeque;
use alloc::collections::vec_deque::Drain;

use crate::Deferred;

const FIRST_SWEEP: usize = 16;

pub trait Waiting {
    fn is_awaited(&self) -> bool;
}

impl Waiting for Deferred {
    fn is_awaited(&self) -> bool {
        Deferred::is_awaited(self)
    }
}

impl<T> Waiting for (Deferred, T) {
    fn is_awaited(&self) -> bool {
        self.0.is_awaited()
    }
}

pub struct Waiters<T> {
    queue: VecDeque<T>,
    sweep_at: usize,
}

impl<T: Waiting> Default for Waiters<T> {
    fn default() -> Self {
        Self::new()
    }
}

impl<T: Waiting> Waiters<T> {
    pub const fn new() -> Self {
        Self {
            queue: VecDeque::new(),
            sweep_at: FIRST_SWEEP,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.queue.is_empty()
    }

    pub fn push_back(&mut self, waiter: T) {
        if self.queue.len() >= self.sweep_at {
            self.queue.retain(T::is_awaited);
            self.sweep_at = FIRST_SWEEP.max(self.queue.len() * 2);
        }
        self.queue.push_back(waiter);
    }

    pub fn push_front(&mut self, waiter: T) {
        self.queue.push_front(waiter);
    }

    pub fn front(&mut self) -> Option<&T> {
        while self.queue.front().is_some_and(|waiter| !waiter.is_awaited()) {
            self.queue.pop_front();
        }
        self.queue.front()
    }

    pub fn pop_front(&mut self) -> Option<T> {
        self.front()?;
        self.queue.pop_front()
    }

    pub fn drain(&mut self) -> Drain<'_, T> {
        self.queue.drain(..)
    }

    pub fn clear(&mut self) {
        self.queue.clear();
    }
}
