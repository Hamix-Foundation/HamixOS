use alloc::vec::Vec;

use hxproto::vfs::{Alarm, Error, IO_BYTES, READY_READ, READY_WRITE, msg};
use hxproto::waiters::Waiters;
use hxproto::watchers::{Watcher, Watchers};
use hxproto::{Bytes, Caller, Deferred};
use hxrt::ipc::Notification;
use hxrt::time::{self, Timer};

use crate::pipe::Wait;

const COUNT_BYTES: usize = size_of::<u64>();
const HIGHEST: u64 = u64::MAX - 1;
const SHORTEST_REST_NS: u64 = 100_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CounterId(usize);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Purpose {
    Sum,
    Semaphore,
    Timer { realtime: bool },
}

impl Purpose {
    const fn is_timer(self) -> bool {
        matches!(self, Self::Timer { .. })
    }
}

struct Counter {
    purpose: Purpose,
    value: u64,
    alarm: Alarm,
    readers: Waiters<Deferred>,
    writers: Waiters<(Deferred, u64)>,
    watchers: Watchers,
    inode: u64,
}

impl Counter {
    fn new(purpose: Purpose, value: u64, inode: u64) -> Self {
        Self {
            purpose,
            value,
            alarm: Alarm::default(),
            readers: Waiters::new(),
            writers: Waiters::new(),
            watchers: Watchers::new(),
            inode,
        }
    }

    fn take(&mut self) -> Bytes<IO_BYTES> {
        let taken = match self.purpose {
            Purpose::Semaphore => 1,
            Purpose::Sum | Purpose::Timer { .. } => self.value,
        };
        self.value -= taken;
        Bytes::from_slice(&taken.to_ne_bytes()).unwrap_or_default()
    }

    fn admits(&self, added: u64) -> bool {
        added <= HIGHEST - self.value
    }

    fn settle(&mut self) {
        loop {
            if self.value != 0
                && let Some(reader) = self.readers.pop_front()
            {
                let data = self.take();
                reader.reply::<msg::read>(Ok(data));
                continue;
            }
            let added = self.writers.front().map(|&(_, added)| added);
            if !added.is_some_and(|added| self.admits(added)) {
                break;
            }
            let Some((writer, added)) = self.writers.pop_front() else {
                break;
            };
            self.value += added;
            writer.reply::<msg::write>(Ok(COUNT_BYTES as u32));
        }
        self.watchers.wake_all();
    }

    fn ready(&self) -> u16 {
        let readable = if self.value != 0 { READY_READ } else { 0 };
        let roomy = !self.purpose.is_timer() && self.admits(1);
        readable | if roomy { READY_WRITE } else { 0 }
    }

    fn expire(&mut self, now: u64) -> bool {
        let Alarm { deadline, period } = self.alarm;
        if deadline == 0 || deadline > now {
            return false;
        }
        let rounds = (now - deadline).checked_div(period).map_or(1, |missed| missed + 1);
        self.alarm.deadline = match period {
            0 => 0,
            _ => deadline.saturating_add(rounds.saturating_mul(period)),
        };
        self.value = self.value.saturating_add(rounds).min(HIGHEST);
        true
    }
}

pub struct Counters {
    counters: Vec<Option<Counter>>,
    bell: Notification,
    timer: Option<Timer>,
    next_inode: u64,
}

impl Counters {
    pub const fn new(bell: Notification) -> Self {
        Self {
            counters: Vec::new(),
            bell,
            timer: None,
            next_inode: 1,
        }
    }

    pub fn create(&mut self, purpose: Purpose, value: u64) -> Result<CounterId, Error> {
        if value > HIGHEST {
            return Err(Error::Invalid);
        }
        if purpose.is_timer() && self.timer.is_none() {
            self.timer = Some(Timer::new(self.bell).map_err(|_| Error::NoMemory)?);
        }
        let counter = Some(Counter::new(purpose, value, self.next_inode));
        self.next_inode += 1;
        let index = match self.counters.iter().position(Option::is_none) {
            Some(free) => {
                self.counters[free] = counter;
                free
            }
            None => {
                self.counters.try_reserve(1).map_err(|_| Error::NoMemory)?;
                self.counters.push(counter);
                self.counters.len() - 1
            }
        };
        Ok(CounterId(index))
    }

    fn counter(&mut self, id: CounterId) -> Result<&mut Counter, Error> {
        self.counters
            .get_mut(id.0)
            .and_then(Option::as_mut)
            .ok_or(Error::BadHandle)
    }

    pub fn inode(&self, id: CounterId) -> u64 {
        self.counters.get(id.0).and_then(Option::as_ref).map_or(0, |c| c.inode)
    }

    pub fn read(&mut self, id: CounterId, caller: &Caller, count: u32, wait: Wait) -> Result<Bytes<IO_BYTES>, Error> {
        self.expire();
        let counter = self.counter(id)?;
        if (count as usize) < COUNT_BYTES {
            return Err(Error::Invalid);
        }
        if counter.value != 0 && counter.readers.is_empty() {
            let data = counter.take();
            counter.settle();
            self.arm(time::ticks());
            return Ok(data);
        }
        if wait == Wait::Never {
            return Err(Error::WouldBlock);
        }
        let reader = caller.defer().ok_or(Error::NoMemory)?;
        counter.readers.push_back(reader);
        Ok(Bytes::new())
    }

    pub fn write(&mut self, id: CounterId, caller: &Caller, data: &[u8], wait: Wait) -> Result<u32, Error> {
        let counter = self.counter(id)?;
        let &added = data.first_chunk::<COUNT_BYTES>().ok_or(Error::Invalid)?;
        let added = u64::from_ne_bytes(added);
        if counter.purpose.is_timer() || added > HIGHEST {
            return Err(Error::Invalid);
        }
        if counter.writers.is_empty() && counter.admits(added) {
            counter.value += added;
            counter.settle();
            return Ok(COUNT_BYTES as u32);
        }
        if wait == Wait::Never {
            return Err(Error::WouldBlock);
        }
        let writer = caller.defer().ok_or(Error::NoMemory)?;
        counter.writers.push_back((writer, added));
        Ok(0)
    }

    pub fn poll(&mut self, id: CounterId, events: u16, watcher: Option<Watcher>) -> Result<u16, Error> {
        self.expire();
        let Ok(counter) = self.counter(id) else {
            watcher.into_iter().for_each(Watcher::discard);
            return Err(Error::BadHandle);
        };
        let ready = counter.ready() & events;
        match (ready, watcher) {
            (0, Some(w)) => counter.watchers.add(w),
            (_, Some(w)) => w.discard(),
            (_, None) => {}
        }
        Ok(ready)
    }

    pub fn alarm(&mut self, id: CounterId) -> Result<(Alarm, bool), Error> {
        self.expire();
        let counter = self.counter(id)?;
        match counter.purpose {
            Purpose::Timer { realtime } => Ok((counter.alarm, realtime)),
            Purpose::Sum | Purpose::Semaphore => Err(Error::Invalid),
        }
    }

    pub fn set_alarm(&mut self, id: CounterId, alarm: Alarm) -> Result<Alarm, Error> {
        let (old, _) = self.alarm(id)?;
        let counter = self.counter(id)?;
        counter.alarm = alarm;
        counter.value = 0;
        self.expire();
        Ok(old)
    }

    pub fn expire(&mut self) {
        if self.timer.is_none() {
            return;
        }
        let now = time::ticks();
        for counter in self.counters.iter_mut().flatten() {
            if counter.expire(now) {
                counter.settle();
            }
        }
        self.arm(now);
    }

    fn arm(&self, now: u64) {
        let Some(timer) = &self.timer else { return };
        let next = self
            .counters
            .iter()
            .flatten()
            .filter(|c| c.value == 0)
            .map(|c| c.alarm.deadline)
            .filter(|&deadline| deadline != 0)
            .min();
        if let Some(deadline) = next {
            timer.at(deadline.max(now.saturating_add(time::ns_to_ticks(SHORTEST_REST_NS))));
        }
    }

    pub fn close(&mut self, id: CounterId) {
        if let Some(mut counter) = self.counters.get_mut(id.0).and_then(Option::take) {
            counter.watchers.wake_all();
        }
    }

    pub fn live(&self) -> usize {
        self.counters.iter().flatten().count()
    }
}
