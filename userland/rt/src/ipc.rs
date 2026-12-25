use microhx_sys::abi::message::{MSG_MAX_EXTRA_CAPS, MSG_MAX_LENGTH};
use microhx_sys::abi::{CPtr, Error, MessageInfo, ObjectType, Rights};

pub use microhx_sys::Msg;

use crate::space;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Endpoint(pub CPtr);

impl Endpoint {
    pub fn new() -> Result<Self, Error> {
        space::create(ObjectType::Endpoint, 0).map(Self)
    }

    pub fn mint(self, rights: Rights, badge: usize) -> Result<Self, Error> {
        space::mint(self.0, rights, badge).map(Self)
    }

    pub fn call(self, msg: &Msg) -> Msg {
        microhx_sys::call(self.0, msg)
    }

    pub fn send(self, msg: &Msg) {
        microhx_sys::send(self.0, msg)
    }

    pub fn recv(self, reply: Reply) -> Msg {
        microhx_sys::recv(self.0, reply.0)
    }

    pub fn reply_recv(self, msg: &Msg, reply: Reply) -> Msg {
        microhx_sys::reply_recv(self.0, msg, reply.0)
    }

    pub fn is_awaited(self) -> bool {
        space::is_lent(self.0)
    }

    pub fn destroy(self) -> Result<(), Error> {
        space::destroy(self.0)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Notification(pub CPtr);

impl Notification {
    pub fn new() -> Result<Self, Error> {
        space::create(ObjectType::Notification, 0).map(Self)
    }

    pub fn mint(self, badge: usize) -> Result<Self, Error> {
        space::mint(self.0, Rights::WRITE, badge).map(Self)
    }

    pub fn signal(self) {
        microhx_sys::signal(self.0)
    }

    pub fn wait(self) -> usize {
        microhx_sys::wait(self.0)
    }

    pub fn poll(self) -> usize {
        microhx_sys::poll(self.0)
    }

    pub fn is_awaited(self) -> bool {
        space::is_lent(self.0)
    }

    pub fn destroy(self) -> Result<(), Error> {
        space::destroy(self.0)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Reply(pub CPtr);

impl Reply {
    pub fn new() -> Result<Self, Error> {
        space::create(ObjectType::Reply, 0).map(Self)
    }

    pub fn send(self, msg: &Msg) {
        microhx_sys::send(self.0, msg)
    }

    pub fn is_awaited(self) -> bool {
        space::is_lent(self.0)
    }

    pub fn destroy(self) -> Result<(), Error> {
        space::destroy(self.0)
    }
}

struct Message {
    tag: MessageInfo,
    words: [usize; MSG_MAX_LENGTH],
    caps: [usize; MSG_MAX_EXTRA_CAPS],
    receive: (CPtr, CPtr, usize),
}

impl Message {
    fn save() -> Self {
        let buffer = microhx_sys::ipc_buffer();
        Self {
            tag: buffer.tag,
            words: buffer.msg,
            caps: buffer.caps_or_badges,
            receive: (buffer.receive_cnode, buffer.receive_index, buffer.receive_depth),
        }
    }

    fn restore(self) {
        let buffer = microhx_sys::ipc_buffer();
        buffer.tag = self.tag;
        buffer.msg = self.words;
        buffer.caps_or_badges = self.caps;
        (buffer.receive_cnode, buffer.receive_index, buffer.receive_depth) = self.receive;
    }
}

pub fn keeping_message<T>(kernel_calls: impl FnOnce() -> T) -> T {
    let _deferral = crate::signal::defer();
    let message = Message::save();
    let result = kernel_calls();
    message.restore();
    result
}
