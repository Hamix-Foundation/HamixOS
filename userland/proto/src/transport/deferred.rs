use alloc::sync::Arc;
use alloc::vec::Vec;
use core::cell::Cell;

use hxrt::ipc::Reply;
use hxrt::sync::Mutex;
use hxrt::sys;

use super::message;
use crate::{Defer, Encoded, ProtoError, REPLY, Request, Status, encode};

pub(crate) type ReplyPool = Arc<Mutex<Vec<Reply>>>;

pub struct Deferred {
    reply: Option<Reply>,
    pool: ReplyPool,
}

impl Deferred {
    pub fn reply<M: Request>(mut self, result: Result<M::Reply, M::Error>) {
        let buf = sys::ipc_buffer();
        let (status, body) = match result.map_err(|e| e.status()) {
            Ok(value) => match encode(&value, &mut buf.msg) {
                Ok(body) => (0, body),
                Err(e) => (e.status(), Encoded::default()),
            },
            Err(status) => (status, Encoded::default()),
        };
        self.send(status, &body);
    }

    pub fn is_awaited(&self) -> bool {
        self.reply.is_some_and(Reply::is_awaited)
    }

    fn send(&mut self, status: usize, body: &Encoded) {
        let Some(reply) = self.reply.take() else { return };
        let msg = message(REPLY | status, body, sys::ipc_buffer());
        reply.send(&msg);
        self.pool.lock().push(reply);
    }
}

impl Drop for Deferred {
    fn drop(&mut self) {
        self.send(ProtoError::Broken.status(), &Encoded::default());
    }
}

pub(crate) struct Deferral<'a> {
    current: Cell<Option<Reply>>,
    pool: &'a ReplyPool,
}

impl<'a> Deferral<'a> {
    pub(crate) fn new(current: Reply, pool: &'a ReplyPool) -> Self {
        Self {
            current: Cell::new(Some(current)),
            pool,
        }
    }

    pub(crate) fn taken(&self) -> bool {
        self.current.take().is_none()
    }
}

impl Defer for Deferral<'_> {
    fn defer(&self) -> Option<Deferred> {
        self.current.take().map(|reply| Deferred {
            reply: Some(reply),
            pool: self.pool.clone(),
        })
    }
}
