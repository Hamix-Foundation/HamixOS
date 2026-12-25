mod bulk;
mod deferred;
mod listener;
mod ring;
mod window;

use hxrt::space;
use hxrt::sys::abi::message::receive_window;
use hxrt::sys::abi::{CPtr, Error as KernelError, IpcBuffer, MessageInfo};
use hxrt::sys::{self, Msg};

pub use bulk::{BULK_BYTES, BULK_PAGES, Bulk};
pub use deferred::Deferred;
pub use hxrt::ipc::Endpoint;
pub use listener::Listener;
pub use ring::{Completion, RingClient, RingId, RingSet};

use crate::{Cap, Caps, Encoded, HELLO, ProtoError, Protocol, REPLY, Reader, Status, Wire, decode_all, encode};

pub(crate) const CPTR_DEPTH: usize = usize::BITS as usize;

#[derive(Clone, Copy, Debug)]
pub(crate) struct ReceiveSlots {
    base: CPtr,
    count: usize,
}

impl ReceiveSlots {
    pub(crate) fn alloc(count: usize) -> Result<Self, KernelError> {
        space::alloc_slots(count).map(|base| Self { base, count })
    }

    fn slot(self, index: usize) -> CPtr {
        self.base + index
    }

    pub(crate) fn release_unfilled(self, filled: usize) {
        (filled..self.count).for_each(|i| space::free_slot(self.slot(i)));
    }

    pub(crate) fn release_all(self, filled: usize) {
        (0..filled.min(self.count)).for_each(|i| {
            let _ = space::destroy(self.slot(i));
        });
        self.release_unfilled(filled);
    }
}

pub(crate) fn arm(buf: &mut IpcBuffer, cnode: CPtr, slots: ReceiveSlots) {
    buf.receive_cnode = cnode;
    buf.receive_index = slots.base;
    buf.receive_depth = receive_window(CPTR_DEPTH, slots.count);
}

pub(crate) fn disarm(buf: &mut IpcBuffer) {
    buf.receive_cnode = 0;
    buf.receive_index = 0;
    buf.receive_depth = 0;
}

pub(crate) struct Received {
    pub caps: Caps<Cap>,
    pub filled: usize,
    pub malformed: bool,
}

pub(crate) fn received(info: MessageInfo, buf: &IpcBuffer, slots: Option<ReceiveSlots>) -> Received {
    let mut r = Received {
        caps: Caps::new(),
        filled: 0,
        malformed: info.extra_caps() > crate::MAX_CAPS,
    };
    for (i, &word) in buf.caps_or_badges.iter().enumerate().take(info.extra_caps()) {
        let cap = if info.caps_unwrapped() & (1 << i) != 0 {
            Cap::Badge(word)
        } else {
            match slots.filter(|s| r.filled < s.count) {
                Some(s) => {
                    r.filled += 1;
                    Cap::Slot(s.slot(r.filled - 1))
                }
                None => {
                    r.malformed = true;
                    continue;
                }
            }
        };
        r.malformed |= r.caps.push(cap).is_err();
    }
    r
}

pub(crate) fn message(label: usize, body: &Encoded, buf: &mut IpcBuffer) -> Msg {
    for (dst, cap) in buf.caps_or_badges.iter_mut().zip(body.caps.iter()) {
        *dst = cap;
    }
    Msg {
        info: MessageInfo::new(label, 0, body.caps.len(), body.len),
        badge: 0,
        mr: body.regs,
    }
}

#[derive(Clone, Copy)]
pub struct Channel {
    endpoint: Endpoint,
    cnode: CPtr,
}

impl Channel {
    pub fn connect(endpoint: Endpoint, protocol: &Protocol) -> Result<Self, ProtoError> {
        let channel = Self::adopt(endpoint);
        let (id, major, minor): (usize, usize, usize) =
            channel.call::<_, _, ProtoError>(HELLO, &(protocol.id, protocol.major, protocol.minor))?;
        if id != protocol.id || major != protocol.major || minor < protocol.minor {
            return Err(ProtoError::Version);
        }
        Ok(channel)
    }

    pub fn adopt(endpoint: Endpoint) -> Self {
        Self {
            endpoint,
            cnode: space::cnode(),
        }
    }

    pub fn endpoint(&self) -> Endpoint {
        self.endpoint
    }

    pub fn call<A: Wire, R: Wire, E: Status>(&self, ordinal: usize, args: &A) -> Result<R, E> {
        self.transact(ordinal, args).map_err(E::from_status)
    }

    fn transact<A: Wire, R: Wire>(&self, ordinal: usize, args: &A) -> Result<R, usize> {
        let _deferral = hxrt::signal::defer();
        let buf = sys::ipc_buffer();
        let body = encode(args, &mut buf.msg).map_err(ProtoError::status)?;
        let slots = if R::CAPS > 0 {
            let s = ReceiveSlots::alloc(R::CAPS).map_err(|_| ProtoError::NoMemory.status())?;
            arm(buf, self.cnode, s);
            Some(s)
        } else {
            None
        };
        let request = message(ordinal, &body, buf);
        let reply = self.endpoint.call(&request);
        if slots.is_some() {
            disarm(buf);
        }
        let got = received(reply.info, buf, slots);
        let label = reply.label();
        let status = if label & REPLY == 0 {
            ProtoError::Transport.status()
        } else if got.malformed {
            ProtoError::Malformed.status()
        } else {
            label & !REPLY
        };
        if status != 0 {
            release_all(slots, got.filled);
            return Err(status);
        }
        match decode_all::<R>(&mut Reader::new(reply.mr, &mut buf.msg, reply.info.length(), got.caps)) {
            Ok(v) => {
                if let Some(s) = slots {
                    s.release_unfilled(got.filled);
                }
                Ok(v)
            }
            Err(e) => {
                release_all(slots, got.filled);
                Err(e.status())
            }
        }
    }
}

fn release_all(slots: Option<ReceiveSlots>, filled: usize) {
    if let Some(s) = slots {
        s.release_all(filled);
    }
}

pub(crate) fn hello_reply(
    protocol: &Protocol,
    (id, major, minor): (usize, usize, usize),
) -> Result<(usize, usize, usize), ProtoError> {
    if id == protocol.id && major == protocol.major && minor <= protocol.minor {
        Ok((protocol.id, protocol.major, protocol.minor))
    } else {
        Err(ProtoError::Version)
    }
}

pub(crate) fn notify(cap: CPtr) {
    sys::nb_send(cap, &Msg::default());
}
