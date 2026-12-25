use alloc::sync::Arc;
use alloc::vec::Vec;

use hxrt::ipc::{Notification, Reply, keeping_message};
use hxrt::space;
use hxrt::sync::Mutex;
use hxrt::sys::abi::{CPtr, Error as KernelError};
use hxrt::sys::invoke::{cnode_revoke, tcb_bind_notification, tcb_unbind_notification};
use hxrt::sys::{self, Msg};
use hxrt::thread;

use super::deferred::{Deferral, ReplyPool};
use super::ring::ServedRing;
use super::window::Window;
use super::{CPTR_DEPTH, Endpoint, ReceiveSlots, arm, disarm, hello_reply, message, received};
use crate::ring::Geometry;
use crate::{
    Caller, Cap, Dispatch, HELLO, ProtoError, REPLY, RING_CLOSE, RING_OPEN, RING_PAGE, RING_SIGNAL, Reader, Response,
    respond,
};

pub const MAX_RINGS: usize = 64;
const RING_GROUPS: usize = usize::BITS as usize - 1;

fn ring_bit(index: usize) -> usize {
    1 << (index % RING_GROUPS)
}

fn is_ring_signal(m: &Msg) -> bool {
    m.info.0 == 0 && m.badge & RING_SIGNAL != 0
}

pub struct Listener {
    endpoint: Endpoint,
    reply: Reply,
    cnode: CPtr,
    slots: Option<ReceiveSlots>,
    notification: Notification,
    tcb: CPtr,
    rings: Vec<Option<ServedRing>>,
    spare: Vec<Window>,
    standby: Option<Reply>,
    pool: Option<ReplyPool>,
}

impl Listener {
    pub fn new(endpoint: Endpoint) -> Result<Self, KernelError> {
        let reply = Reply::new()?;
        let notification = match Notification::new() {
            Ok(n) => n,
            Err(e) => {
                let _ = reply.destroy();
                return Err(e);
            }
        };
        let tcb = thread::current_tcb();
        if let Err(e) = tcb_bind_notification(tcb, notification.0) {
            let _ = notification.destroy();
            let _ = reply.destroy();
            return Err(e);
        }
        Ok(Self {
            endpoint,
            reply,
            cnode: space::cnode(),
            slots: None,
            notification,
            tcb,
            rings: Vec::new(),
            spare: Vec::new(),
            standby: None,
            pool: Mutex::new(Vec::new()).ok().map(Arc::new),
        })
    }

    pub fn bell(&self) -> Result<Notification, KernelError> {
        self.notification.mint(RING_SIGNAL)
    }

    pub fn serve<D: Dispatch>(&mut self, service: &mut D, stop: impl FnMut(&D) -> bool) {
        self.serve_with_bell(service, |_| {}, stop);
    }

    pub fn serve_with_bell<D: Dispatch>(
        &mut self,
        service: &mut D,
        mut rung: impl FnMut(&mut D),
        mut stop: impl FnMut(&D) -> bool,
    ) {
        let mut reply: Option<Msg> = None;
        loop {
            self.arm();
            let request = match reply.take() {
                Some(r) => self.endpoint.reply_recv(&r, self.reply),
                None => self.endpoint.recv(self.reply),
            };
            crate::holder::request_taken();
            if is_ring_signal(&request) {
                disarm(sys::ipc_buffer());
                self.serve_rings(service, request.badge);
                rung(service);
            } else {
                reply = self.handle(service, &request);
            }
            if stop(service) {
                if let Some(r) = reply {
                    self.reply.send(&r);
                }
                return;
            }
        }
    }

    fn serve_rings<D: Dispatch>(&mut self, service: &mut D, badge: usize) {
        for (i, ring) in self.rings.iter_mut().enumerate() {
            if let Some(r) = ring
                && badge & ring_bit(i) != 0
            {
                r.serve(service);
            }
        }
    }

    fn arm(&mut self) {
        if self.slots.is_none() {
            self.slots = ReceiveSlots::alloc(crate::MAX_CAPS).ok();
        }
        let buf = sys::ipc_buffer();
        match self.slots {
            Some(s) => arm(buf, self.cnode, s),
            None => disarm(buf),
        }
    }

    fn prepare_standby(&mut self, pool: &ReplyPool) -> bool {
        if self.standby.is_none() {
            let pooled = pool.lock().pop();
            self.standby = pooled.or_else(|| keeping_message(Reply::new).ok());
        }
        self.standby.is_some()
    }

    fn handle<D: Dispatch>(&mut self, service: &mut D, request: &Msg) -> Option<Msg> {
        let buf = sys::ipc_buffer();
        disarm(buf);
        let got = received(request.info, buf, self.slots);
        let used = if got.filled > 0 { self.slots.take() } else { None };
        let pool = self.pool.take();
        let deferral = pool
            .as_ref()
            .filter(|p| self.prepare_standby(p))
            .map(|p| Deferral::new(self.reply, p));
        let caller = match &deferral {
            Some(d) => Caller::deferrable(request.badge, d),
            None => Caller::new(request.badge),
        };
        let reader = Reader::new(request.mr, &mut buf.msg, request.info.length(), got.caps);
        let response = if got.malformed {
            Response::reject(ProtoError::Malformed.status(), reader)
        } else {
            self.dispatch(service, &caller, request.label(), reader)
        };
        let deferred = deferral.is_some_and(|d| d.taken());
        self.pool = pool;
        for cap in response.unclaimed.iter() {
            if let Cap::Slot(c) = cap {
                let _ = space::destroy(c);
            }
        }
        if let Some(s) = used {
            s.release_unfilled(got.filled);
        }
        if deferred && let Some(next) = self.standby.take() {
            self.reply = next;
            return None;
        }
        Some(message(REPLY | response.status, &response.body, buf))
    }

    fn dispatch<D: Dispatch>(&mut self, service: &mut D, caller: &Caller, ordinal: usize, r: Reader<'_>) -> Response {
        match ordinal {
            HELLO => respond(r, |hello: (usize, usize, usize)| hello_reply(D::PROTOCOL, hello)),
            RING_OPEN => respond(r, |(pages_log2, slot_words, notify): (usize, usize, Cap)| {
                self.open_ring(caller.badge, pages_log2, slot_words, notify)
            }),
            RING_PAGE => respond(r, |(ring, page): (usize, usize)| {
                self.ring_page(caller.badge, ring, page)
            }),
            RING_CLOSE => respond(r, |(ring,): (usize,)| self.close_ring(caller.badge, ring)),
            _ => service.dispatch(caller, ordinal, r),
        }
    }

    fn open_ring(
        &mut self,
        owner: usize,
        pages_log2: usize,
        slot_words: usize,
        notify: Cap,
    ) -> Result<(usize, usize, Cap), ProtoError> {
        let Cap::Slot(client) = notify else {
            return Err(ProtoError::Malformed);
        };
        let opened = self.start_ring(owner, pages_log2, slot_words, client);
        if opened.is_err() {
            let _ = space::destroy(client);
        }
        opened
    }

    fn start_ring(
        &mut self,
        owner: usize,
        pages_log2: usize,
        slot_words: usize,
        client: CPtr,
    ) -> Result<(usize, usize, Cap), ProtoError> {
        let geometry = Geometry::new(pages_log2, slot_words).ok_or(ProtoError::Malformed)?;
        let index = match self.rings.iter().position(Option::is_none) {
            Some(i) => i,
            None if self.rings.len() < MAX_RINGS => {
                self.rings.push(None);
                self.rings.len() - 1
            }
            None => return Err(ProtoError::NoMemory),
        };
        let window = match self.spare.iter().position(|w| w.geometry().pages_log2() == pages_log2) {
            Some(i) => self.spare.swap_remove(i),
            None => Window::create(geometry)?,
        };
        let window = window.with_geometry(geometry);
        let signal = match self.notification.mint(RING_SIGNAL | ring_bit(index)) {
            Ok(s) => s.0,
            Err(_) => {
                self.spare.push(window);
                return Err(ProtoError::NoMemory);
            }
        };
        let Some(ring) = ServedRing::new(owner, window, client, signal) else {
            let _ = space::destroy(signal);
            return Err(ProtoError::Malformed);
        };
        self.rings[index] = Some(ring);
        Ok((index, geometry.capacity(), Cap::Slot(signal)))
    }

    fn owned(&mut self, owner: usize, ring: usize) -> Result<&mut ServedRing, ProtoError> {
        self.rings
            .get_mut(ring)
            .and_then(Option::as_mut)
            .filter(|r| r.owner == owner)
            .ok_or(ProtoError::Malformed)
    }

    fn ring_page(&mut self, owner: usize, ring: usize, page: usize) -> Result<Cap, ProtoError> {
        let r = self.owned(owner, ring)?;
        r.window
            .frames()
            .get(page)
            .map(|&f| Cap::Slot(f))
            .ok_or(ProtoError::Malformed)
    }

    fn close_ring(&mut self, owner: usize, ring: usize) -> Result<(), ProtoError> {
        self.owned(owner, ring)?;
        if let Some(r) = self.rings[ring].take() {
            self.retire(r);
        }
        Ok(())
    }

    fn retire(&mut self, ring: ServedRing) {
        for &f in ring.window.frames() {
            let _ = cnode_revoke(self.cnode, f, CPTR_DEPTH);
        }
        let _ = cnode_revoke(self.cnode, ring.signal, CPTR_DEPTH);
        let _ = space::destroy(ring.signal);
        let _ = space::destroy(ring.client);
        self.spare.push(ring.window);
    }
}

impl Drop for Listener {
    fn drop(&mut self) {
        let rings: Vec<ServedRing> = self.rings.iter_mut().filter_map(Option::take).collect();
        for r in rings {
            self.retire(r);
        }
        self.spare.clear();
        let _ = tcb_unbind_notification(self.tcb);
        let _ = self.notification.destroy();
        let _ = self.reply.destroy();
        if let Some(r) = self.standby.take() {
            let _ = r.destroy();
        }
        if let Some(s) = self.slots.take() {
            s.release_unfilled(0);
        }
    }
}
