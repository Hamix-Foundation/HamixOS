use alloc::vec::Vec;

use hxrt::ipc::Notification;
use hxrt::space;
use hxrt::sys::abi::CPtr;

use super::window::{COMPLETIONS, REQUESTS, Window};
use super::{Channel, notify};
use crate::ring::{Broken, Consumer, EntryHeader, Geometry, MAX_PAYLOAD_WORDS, Producer};
use crate::wire::{Caps, Encoded};
use crate::{
    Caller, Cap, Dispatch, FIRST_ORDINAL, ProtoError, RING_CLOSE, RING_OPEN, RING_PAGE, Reader, Request, Status,
    decode_all, encode,
};

impl From<Broken> for ProtoError {
    fn from(_: Broken) -> Self {
        ProtoError::Broken
    }
}

type Payload = [usize; MAX_PAYLOAD_WORDS];

fn first_regs(words: &[usize]) -> [usize; 4] {
    let mut regs = [0; 4];
    for (r, &w) in regs.iter_mut().zip(words) {
        *r = w;
    }
    regs
}

fn place_regs(body: &Encoded, words: &mut [usize]) {
    for (w, &r) in words.iter_mut().zip(&body.regs).take(body.len) {
        *w = r;
    }
}

struct Lease {
    channel: Channel,
    id: usize,
    own: Notification,
    server: Option<CPtr>,
    window: Option<Window>,
    open: bool,
}

impl Lease {
    fn close(&mut self) -> Result<(), ProtoError> {
        if !self.open {
            return Ok(());
        }
        self.open = false;
        self.window = None;
        let closed = self.channel.call::<_, (), ProtoError>(RING_CLOSE, &(self.id,));
        if let Some(s) = self.server.take() {
            let _ = space::destroy(s);
        }
        let _ = self.own.destroy();
        closed
    }
}

impl Drop for Lease {
    fn drop(&mut self) {
        let _ = self.close();
    }
}

pub struct RingClient {
    lease: Lease,
    requests: Producer,
    completions: Consumer,
    geometry: Geometry,
    in_flight: usize,
}

impl RingClient {
    pub fn open(channel: &Channel, geometry: Geometry) -> Result<Self, ProtoError> {
        let own = Notification::new().map_err(|_| ProtoError::NoMemory)?;
        Self::open_signalling(channel, geometry, own)
    }

    fn open_signalling(channel: &Channel, geometry: Geometry, own: Notification) -> Result<Self, ProtoError> {
        let args = (geometry.pages_log2(), geometry.slot_words(), Cap::Slot(own.0));
        let (id, capacity, server) = match channel.call::<_, (usize, usize, Cap), ProtoError>(RING_OPEN, &args) {
            Ok(v) => v,
            Err(e) => {
                let _ = own.destroy();
                return Err(e);
            }
        };
        let mut lease = Lease {
            channel: *channel,
            id,
            own,
            server: match server {
                Cap::Slot(s) => Some(s),
                Cap::Badge(_) => None,
            },
            window: None,
            open: true,
        };
        if lease.server.is_none() || capacity != geometry.capacity() {
            return Err(ProtoError::Malformed);
        }
        let mut window = Window::reserve(geometry)?;
        for page in 0..Window::pages(geometry) {
            match channel.call::<_, Cap, ProtoError>(RING_PAGE, &(id, page))? {
                Cap::Slot(frame) => window.attach(frame)?,
                Cap::Badge(_) => return Err(ProtoError::Malformed),
            }
        }
        let requests = Producer::new(window.ring(REQUESTS).ok_or(ProtoError::Malformed)?);
        let completions = Consumer::new(window.ring(COMPLETIONS).ok_or(ProtoError::Malformed)?);
        lease.window = Some(window);
        Ok(Self {
            lease,
            requests,
            completions,
            geometry,
            in_flight: 0,
        })
    }

    pub fn capacity(&self) -> usize {
        self.geometry.capacity()
    }

    pub fn in_flight(&self) -> usize {
        self.in_flight
    }

    pub fn submit<M: Request>(&mut self, tag: usize, args: &M::Args) -> Result<(), ProtoError> {
        self.check_room()?;
        let mut payload: Payload = [0; MAX_PAYLOAD_WORDS];
        let words = &mut payload[..self.geometry.payload_words()];
        let body = encode(args, words)?;
        if !body.caps.is_empty() {
            return Err(ProtoError::Unsendable);
        }
        place_regs(&body, words);
        self.push(tag, M::ORDINAL, &words[..body.len])
    }

    pub fn submit_words(&mut self, tag: usize, ordinal: usize, words: &[usize]) -> Result<(), ProtoError> {
        self.check_room()?;
        if words.len() > self.geometry.payload_words() {
            return Err(ProtoError::TooLong);
        }
        self.push(tag, ordinal, words)
    }

    fn check_room(&self) -> Result<(), ProtoError> {
        if self.in_flight >= self.capacity() {
            Err(ProtoError::Busy)
        } else {
            Ok(())
        }
    }

    fn push(&mut self, tag: usize, ordinal: usize, words: &[usize]) -> Result<(), ProtoError> {
        self.requests.push(tag, ordinal, words)?;
        self.in_flight += 1;
        Ok(())
    }

    pub fn flush(&mut self) {
        if self.requests.publish()
            && let Some(s) = self.lease.server
        {
            notify(s);
        }
    }

    pub fn try_complete(&mut self) -> Result<Option<Completion>, ProtoError> {
        if self.completions.available()? == 0 {
            return Ok(None);
        }
        let mut c = Completion {
            tag: 0,
            status: 0,
            len: 0,
            words: [0; MAX_PAYLOAD_WORDS],
        };
        let Some(EntryHeader { tag, code, len }) = self.completions.pop(&mut c.words) else {
            return Ok(None);
        };
        self.completions.release();
        self.in_flight = self.in_flight.saturating_sub(1);
        c.tag = tag;
        if len > self.geometry.payload_words() {
            c.status = ProtoError::Malformed.status();
        } else {
            c.status = code;
            c.len = len;
        }
        Ok(Some(c))
    }

    pub fn wait(&mut self) -> Result<Option<Completion>, ProtoError> {
        loop {
            if let Some(c) = self.try_complete()? {
                return Ok(Some(c));
            }
            if self.in_flight == 0 {
                return Ok(None);
            }
            self.flush();
            if self.completions.prepare_sleep()? {
                self.lease.own.wait();
            }
            self.completions.awake();
        }
    }

    pub fn close(mut self) -> Result<(), ProtoError> {
        self.lease.close()
    }
}

const EVENT_GROUPS: usize = usize::BITS as usize;

fn event_group(index: usize) -> usize {
    index % EVENT_GROUPS
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RingId(usize);

pub struct RingSet {
    events: Notification,
    rings: Vec<Option<RingClient>>,
    candidates: usize,
}

impl RingSet {
    pub fn new() -> Result<Self, ProtoError> {
        let events = Notification::new().map_err(|_| ProtoError::NoMemory)?;
        Ok(Self {
            events,
            rings: Vec::new(),
            candidates: 0,
        })
    }

    pub fn open(&mut self, channel: &Channel, geometry: Geometry) -> Result<RingId, ProtoError> {
        let index = match self.rings.iter().position(Option::is_none) {
            Some(i) => i,
            None => {
                self.rings.try_reserve(1).map_err(|_| ProtoError::NoMemory)?;
                self.rings.push(None);
                self.rings.len() - 1
            }
        };
        let group = event_group(index);
        let own = self.events.mint(1 << group).map_err(|_| ProtoError::NoMemory)?;
        let mut ring = RingClient::open_signalling(channel, geometry, own)?;
        ring.completions.prepare_sleep()?;
        self.rings[index] = Some(ring);
        self.candidates |= 1 << group;
        Ok(RingId(index))
    }

    fn ring(&mut self, id: RingId) -> Result<&mut RingClient, ProtoError> {
        self.rings
            .get_mut(id.0)
            .and_then(Option::as_mut)
            .ok_or(ProtoError::Malformed)
    }

    pub fn submit<M: Request>(&mut self, id: RingId, tag: usize, args: &M::Args) -> Result<(), ProtoError> {
        self.ring(id)?.submit::<M>(tag, args)
    }

    pub fn capacity(&mut self, id: RingId) -> Result<usize, ProtoError> {
        self.ring(id).map(|r| r.capacity())
    }

    pub fn in_flight(&self) -> usize {
        self.rings.iter().flatten().map(|r| r.in_flight).sum()
    }

    pub fn flush(&mut self) {
        self.rings.iter_mut().flatten().for_each(RingClient::flush);
    }

    pub fn wait(&mut self) -> Option<(RingId, Result<Completion, ProtoError>)> {
        self.flush();
        loop {
            if let Some(event) = self.scan() {
                return Some(event);
            }
            if self.in_flight() == 0 {
                return None;
            }
            self.candidates |= self.events.wait();
        }
    }

    fn scan(&mut self) -> Option<(RingId, Result<Completion, ProtoError>)> {
        while self.candidates != 0 {
            let group = self.candidates.trailing_zeros() as usize;
            for index in (group..self.rings.len()).step_by(EVENT_GROUPS) {
                let Some(ring) = self.rings[index].as_mut().filter(|r| r.in_flight > 0) else {
                    continue;
                };
                match ring.try_complete() {
                    Ok(None) => {}
                    Ok(Some(c)) => return Some((RingId(index), Ok(c))),
                    Err(e) => {
                        ring.in_flight = 0;
                        return Some((RingId(index), Err(e)));
                    }
                }
            }
            self.candidates &= !(1 << group);
        }
        None
    }

    pub fn close(&mut self, id: RingId) -> Result<(), ProtoError> {
        self.ring(id)?;
        match self.rings[id.0].take() {
            Some(r) => r.close(),
            None => Ok(()),
        }
    }
}

impl Drop for RingSet {
    fn drop(&mut self) {
        self.rings.clear();
        let _ = self.events.destroy();
    }
}

pub struct Completion {
    pub tag: usize,
    pub status: usize,
    len: usize,
    words: Payload,
}

impl Completion {
    pub fn words(&self) -> &[usize] {
        &self.words[..self.len]
    }

    pub fn reply<M: Request>(mut self) -> Result<M::Reply, M::Error> {
        if self.status != 0 {
            return Err(M::Error::from_status(self.status));
        }
        let regs = first_regs(&self.words);
        let mut r = Reader::new(regs, &mut self.words[..], self.len, Caps::new());
        decode_all::<M::Reply>(&mut r).map_err(Into::into)
    }
}

pub(super) struct ServedRing {
    pub owner: usize,
    pub window: Window,
    pub client: CPtr,
    pub signal: CPtr,
    requests: Consumer,
    completions: Producer,
    broken: bool,
}

impl ServedRing {
    pub fn new(owner: usize, window: Window, client: CPtr, signal: CPtr) -> Option<Self> {
        let requests = window.ring(REQUESTS)?;
        let completions = window.ring(COMPLETIONS)?;
        requests.reset(true);
        completions.reset(false);
        Some(Self {
            owner,
            client,
            signal,
            requests: Consumer::new(requests),
            completions: Producer::new(completions),
            broken: false,
            window,
        })
    }

    pub fn serve<D: Dispatch>(&mut self, service: &mut D) {
        if self.broken {
            return;
        }
        self.requests.awake();
        if self.pump(service).is_err() {
            self.broken = true;
        }
    }

    fn pump<D: Dispatch>(&mut self, service: &mut D) -> Result<(), Broken> {
        let payload_words = self.window.geometry().payload_words();
        let mut payload: Payload = [0; MAX_PAYLOAD_WORDS];
        loop {
            let available = self.requests.available()?;
            let batch = available.min(self.completions.space()?);
            for _ in 0..batch {
                let words = &mut payload[..payload_words];
                let Some(entry) = self.requests.pop(words) else { break };
                let (status, len) = execute(service, self.owner, entry, words);
                self.completions.push(entry.tag, status, &words[..len])?;
            }
            self.requests.release();
            if self.completions.publish() {
                notify(self.client);
            }
            if self.requests.prepare_sleep()? || batch < available {
                return Ok(());
            }
            self.requests.awake();
        }
    }
}

fn execute<D: Dispatch>(service: &mut D, owner: usize, entry: EntryHeader, words: &mut [usize]) -> (usize, usize) {
    if entry.len > words.len() {
        return (ProtoError::Malformed.status(), 0);
    }
    if entry.code < FIRST_ORDINAL {
        return (ProtoError::UnknownMessage.status(), 0);
    }
    let regs = first_regs(words);
    let request = Reader::new(regs, words, entry.len, Caps::new());
    let response = service.dispatch(&Caller::new(owner), entry.code, request);
    if response.status != 0 {
        return (response.status, 0);
    }
    if !response.body.caps.is_empty() {
        return (ProtoError::Unsendable.status(), 0);
    }
    place_regs(&response.body, words);
    (0, response.body.len)
}
