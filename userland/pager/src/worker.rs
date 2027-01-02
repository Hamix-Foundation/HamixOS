use hxproto::proc::{self, MEMORY_LOW, MEMORY_WANTED};
use hxproto::swap::{self, SEGMENT_BYTES};
use hxproto::transport::Bulk;
use hxrt::fault::{self, Kind};
use hxrt::ipc::{Endpoint, Notification, Reply};
use hxrt::space::{LARGE_PAGE_SIZE, Unlocked};
use hxrt::sys::Msg;
use hxrt::sys::abi::CPtr;
use hxrt::sys::invoke::frame_unmap;
use hxrt::time::{self, Timer};

use crate::table::{AWAY, Entry, Lease, PROBED, RESIDENT};
use crate::{
    DONE_EVICTED, DONE_FULL, DONE_WAITED, FALLBACK_SHIFT, PAUSE, POKE, SHARED, TCB_MASK, TICK, is_paused, lend,
};

const SEGMENTS: usize = LARGE_PAGE_SIZE / SEGMENT_BYTES;
const PROBES: usize = 4;
const ROUNDS: usize = 3;
const MILLISECOND: u64 = 1_000_000;
const PROBE_NS: u64 = 10 * MILLISECOND;
const RETRY_NS: u64 = 50 * MILLISECOND;
const NAP_NS: u64 = 10 * MILLISECOND;
const NAPS_FOR_MEMORY: usize = 3000;
const CALM_NS: u64 = 1000 * MILLISECOND;
const ALERT_NS: u64 = 100 * MILLISECOND;
const PRESSED_NS: u64 = 20 * MILLISECOND;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Failure {
    NoMemory,
    Lost,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Gained {
    Empty,
    Filled,
}

pub struct Tools {
    pub endpoint: Endpoint,
    pub reply: Reply,
    pub timer: Timer,
    pub nap: Notification,
    pub nap_timer: Timer,
    pub done: Notification,
    pub paused: Notification,
    pub unlocked: Unlocked,
    pub swap: swap::Client,
    pub proc: proc::Client,
    pub window: usize,
    pub handler: CPtr,
}

pub struct Worker {
    tools: Tools,
    bulk: &'static mut Bulk,
    hand: usize,
    pending: usize,
    stale: (CPtr, usize),
    is_full: bool,
}

const fn segment(index: usize, part: usize) -> u64 {
    (index * SEGMENTS + part) as u64
}

fn entry(index: usize) -> Option<&'static Entry> {
    SHARED.table.entry(index)
}

impl Worker {
    pub fn new(tools: Tools, bulk: &'static mut Bulk) -> Self {
        Self {
            tools,
            bulk,
            hand: 0,
            pending: 0,
            stale: (0, 0),
            is_full: false,
        }
    }

    pub fn run(mut self) -> ! {
        self.arm(CALM_NS);
        loop {
            while self.pending == 0 {
                self.receive();
            }
            let bits = core::mem::take(&mut self.pending);
            if bits & PAUSE != 0 {
                let is_whole = self.gather();
                SHARED.answer_pause(is_whole);
                self.tools.paused.signal();
            }
            if bits & POKE != 0 {
                self.answer();
            }
            self.watch();
        }
    }

    fn arm(&self, ns: u64) {
        self.tools.timer.at(time::ticks() + time::ns_to_ticks(ns));
    }

    fn receive(&mut self) {
        let msg = self.tools.endpoint.recv(self.tools.reply);
        match fault::of_message(&msg) {
            Some(fault) => {
                let is_ours = fault.kind == Kind::Memory && self.resolve(msg.badge, fault.address);
                if !is_ours {
                    let handler = msg.badge >> FALLBACK_SHIFT;
                    let _ = self.tools.unlocked.route_faults(msg.badge & TCB_MASK, handler);
                }
                self.tools.reply.send(&Msg::default());
            }
            None => self.pending |= msg.badge,
        }
    }

    fn settle(&mut self, ns: u64) {
        self.pending &= !TICK;
        self.arm(ns);
        while self.pending & TICK == 0 {
            self.receive();
        }
        self.pending &= !TICK;
    }

    fn nap(&self) {
        self.tools.nap_timer.at(time::ticks() + time::ns_to_ticks(NAP_NS));
        self.tools.nap.wait();
    }

    fn watch(&mut self) {
        let mut state = self.tools.proc.memory_state().unwrap_or_default();
        while state == MEMORY_WANTED && self.relieve() {
            state = self.tools.proc.memory_state().unwrap_or_default();
        }
        self.arm(match state {
            MEMORY_WANTED if !self.is_full => PRESSED_NS,
            MEMORY_WANTED | MEMORY_LOW => ALERT_NS,
            _ => CALM_NS,
        });
    }

    fn answer(&mut self) {
        let outcome = match self.relieve() {
            true => DONE_EVICTED,
            false if self.is_full => DONE_FULL,
            false => DONE_WAITED,
        };
        if outcome != DONE_EVICTED {
            self.settle(RETRY_NS);
        }
        SHARED.answer_poke(outcome);
        self.tools.done.signal();
    }

    fn resolve(&mut self, badge: usize, address: usize) -> bool {
        let Some((index, page)) = SHARED.table.index_of(address).and_then(|i| Some((i, entry(i)?))) else {
            return false;
        };
        let who = (badge & TCB_MASK, address);
        let was_stale = core::mem::take(&mut self.stale) == who;
        match page.state() {
            PROBED => self.show(index, page),
            AWAY => match self.bring(index, page, NAPS_FOR_MEMORY) {
                Ok(()) => true,
                Err(_) => {
                    hxrt::println!("hxpager: cannot bring back the memory at {address:#x}");
                    let _ = self.tools.unlocked.route_faults(badge & TCB_MASK, self.tools.handler);
                    true
                }
            },
            RESIDENT if !was_stale => {
                self.stale = who;
                true
            }
            _ => false,
        }
    }

    fn show(&self, index: usize, page: &Entry) -> bool {
        let shown = self.tools.unlocked.map(page.lease().frame, SHARED.table.address(index));
        if shown.is_ok() {
            page.set_state(RESIDENT);
        }
        shown.is_ok()
    }

    fn hide(page: &Entry) -> bool {
        let hidden = frame_unmap(page.lease().frame).is_ok();
        if hidden {
            page.set_state(PROBED);
        }
        hidden
    }

    fn segment_in_window(&self, part: usize) -> *mut u8 {
        (self.tools.window + part * SEGMENT_BYTES) as *mut u8
    }

    fn store(&mut self, index: usize, page: &Entry) -> Result<(), Failure> {
        let frame = page.lease().frame;
        self.tools
            .unlocked
            .map(frame, self.tools.window)
            .map_err(|_| Failure::NoMemory)?;
        let mut stored = 0;
        while stored < SEGMENTS {
            let from = self.segment_in_window(stored);
            unsafe { core::ptr::copy_nonoverlapping(from, self.bulk.bytes_mut().as_mut_ptr(), SEGMENT_BYTES) };
            if self.tools.swap.put(segment(index, stored)).is_err() {
                break;
            }
            stored += 1;
        }
        let _ = frame_unmap(frame);
        self.is_full = stored < SEGMENTS;
        if self.is_full {
            let _ = self.tools.swap.discard(segment(index, 0), stored as u32);
            return Err(Failure::NoMemory);
        }
        Ok(())
    }

    fn evict(&mut self, index: usize, page: &Entry) -> bool {
        if self.store(index, page).is_err() {
            self.show(index, page);
            return false;
        }
        page.set_state(AWAY);
        self.tools.proc.reclaim_memory(page.lease().id).is_ok()
    }

    fn next_resident(&mut self, except: usize) -> Option<(usize, &'static Entry)> {
        let count = SHARED.table.count();
        for _ in 0..count {
            let index = self.hand % count;
            self.hand = index + 1;
            if let Some(page) = entry(index).filter(|page| page.state() == RESIDENT && !page.is_pinned())
                && index != except
            {
                return Some((index, page));
            }
        }
        None
    }

    fn relieve(&mut self) -> bool {
        if is_paused() {
            return false;
        }
        for _ in 0..ROUNDS {
            let mut probed = [None; PROBES];
            for place in &mut probed {
                *place = self.next_resident(usize::MAX).filter(|(_, page)| Self::hide(page));
            }
            if probed[0].is_none() {
                return false;
            }
            self.settle(PROBE_NS);
            let mut evicted = false;
            for (index, page) in probed.into_iter().flatten() {
                if page.state() != PROBED {
                    continue;
                }
                match self.is_full && evicted {
                    true => drop(self.show(index, page)),
                    false => evicted |= self.evict(index, page),
                }
            }
            if evicted || self.is_full {
                return evicted;
            }
        }
        self.next_resident(usize::MAX)
            .is_some_and(|(index, page)| Self::hide(page) && self.evict(index, page))
    }

    fn borrow(&self, lease: Lease, urgent: bool) -> bool {
        let endpoint = self.tools.proc.endpoint().0;
        lend(endpoint, self.tools.unlocked.cnode, lease.untyped, lease.id, urgent)
            && self
                .tools
                .unlocked
                .retype_large_frame(lease.untyped, lease.frame)
                .is_ok()
    }

    fn trade_segment(&mut self, part: usize, wanted: u64, given: u64) -> bool {
        let held = self.segment_in_window(part);
        unsafe { core::ptr::copy_nonoverlapping(held, self.bulk.bytes_mut().as_mut_ptr(), SEGMENT_BYTES) };
        let traded = self.tools.swap.trade(wanted, given).is_ok();
        if traded {
            unsafe { core::ptr::copy_nonoverlapping(self.bulk.bytes().as_ptr(), held, SEGMENT_BYTES) };
        }
        traded
    }

    fn trade(&mut self, index: usize, other_index: usize, other: &Entry) -> Result<bool, Failure> {
        let frame = other.lease().frame;
        if self.tools.unlocked.map(frame, self.tools.window).is_err() {
            return Ok(false);
        }
        let mut traded = 0;
        while traded < SEGMENTS && self.trade_segment(traded, segment(index, traded), segment(other_index, traded)) {
            traded += 1;
        }
        let is_whole = traded == SEGMENTS;
        let mut undone = true;
        if !is_whole {
            for part in 0..traded {
                let mut left = NAPS_FOR_MEMORY;
                while left > 0 && !self.trade_segment(part, segment(other_index, part), segment(index, part)) {
                    left -= 1;
                    self.nap();
                }
                undone &= left > 0;
            }
        }
        let _ = frame_unmap(frame);
        match undone {
            true => Ok(is_whole),
            false => {
                other.set_state(AWAY);
                Err(Failure::Lost)
            }
        }
    }

    fn exchange(&mut self, index: usize, page: &Entry) -> Result<Option<Gained>, Failure> {
        let Some((other_index, other)) = self.next_resident(index) else {
            return Ok(None);
        };
        if !Self::hide(other) {
            return Ok(None);
        }
        let gained = match self.store(other_index, other) {
            Ok(()) => Gained::Empty,
            Err(_) if self.is_full && self.trade(index, other_index, other)? => Gained::Filled,
            Err(_) => {
                self.show(other_index, other);
                return Ok(None);
            }
        };
        other.set_state(AWAY);
        let (freed, vacant) = (other.lease(), page.lease());
        page.set_lease(freed);
        other.set_lease(vacant);
        Ok(Some(gained))
    }

    fn reveal(&self, index: usize, page: &Entry) -> Result<(), Failure> {
        match self.show(index, page) {
            true => Ok(()),
            false => Err(Failure::Lost),
        }
    }

    fn bring(&mut self, index: usize, page: &Entry, naps: usize) -> Result<(), Failure> {
        let mut left = naps;
        while !self.borrow(page.lease(), false) {
            if naps != 0 {
                match self.exchange(index, page)? {
                    Some(Gained::Empty) => break,
                    Some(Gained::Filled) => return self.reveal(index, page),
                    None if self.borrow(page.lease(), true) => break,
                    None => {}
                }
            }
            left = left.checked_sub(1).ok_or(Failure::NoMemory)?;
            self.nap();
        }
        let frame = page.lease().frame;
        self.tools
            .unlocked
            .map(frame, self.tools.window)
            .map_err(|_| Failure::Lost)?;
        for part in 0..SEGMENTS {
            self.tools.swap.take(segment(index, part)).map_err(|_| Failure::Lost)?;
            let to = self.segment_in_window(part);
            unsafe { core::ptr::copy_nonoverlapping(self.bulk.bytes().as_ptr(), to, SEGMENT_BYTES) };
        }
        let _ = frame_unmap(frame);
        self.reveal(index, page)
    }

    fn gather(&mut self) -> bool {
        (0..SHARED.table.count())
            .all(|index| entry(index).is_none_or(|page| page.state() != AWAY || self.bring(index, page, 0).is_ok()))
    }
}
