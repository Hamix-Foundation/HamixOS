#![no_std]

extern crate alloc;

pub mod audio;
pub mod battery;
pub mod blk;
pub mod console;
pub mod cred;
mod describe;
pub mod device;
pub mod disk_key;
pub mod drafts;
pub mod fs;
#[cfg(target_os = "hamixos")]
pub mod genuine;
pub mod gpu;
pub mod gpu_info;
#[cfg(target_os = "hamixos")]
pub mod holder;
pub mod init;
pub mod initrd;
pub mod input;
pub mod input_feed;
mod macros;
pub mod mm;
pub mod net;
pub mod platform;
pub mod pledge;
pub mod power;
pub mod proc;
pub mod ring;
pub mod role;
pub mod root;
pub mod selftest;
pub mod setup;
pub mod slot;
pub mod swap;
pub mod time;
#[cfg(target_os = "hamixos")]
pub mod transport;
pub mod vfs;
#[cfg(target_os = "hamixos")]
pub mod waiters;
#[cfg(target_os = "hamixos")]
pub mod watchers;
pub mod window;
pub mod wire;

pub use describe::{
    DuplicateStructure, Message, Param, Protocol, Shape, Structure, Visit, WIRE_VERSION, describe_wire, protocol_id,
};
pub use wire::{Bytes, Cap, Caps, Encoded, Reader, Wire, Writer};

use microhx_abi::message::{MSG_MAX_EXTRA_CAPS, MSG_MAX_LENGTH};

pub const PROTOCOLS: &[&Protocol] = &[
    &root::PROTOCOL,
    &mm::PROTOCOL,
    &initrd::PROTOCOL,
    &proc::PROTOCOL,
    &platform::PROTOCOL,
    &device::PROTOCOL,
    &power::PROTOCOL,
    &battery::PROTOCOL,
    &gpu_info::PROTOCOL,
    &console::PROTOCOL,
    &gpu::PROTOCOL,
    &input::PROTOCOL,
    &input_feed::PROTOCOL,
    &vfs::PROTOCOL,
    &time::PROTOCOL,
    &selftest::PROTOCOL,
    &slot::PROTOCOL,
    &disk_key::PROTOCOL,
    &swap::PROTOCOL,
    &window::PROTOCOL,
    &net::PROTOCOL,
    &audio::PROTOCOL,
    &blk::PROTOCOL,
    &fs::PROTOCOL,
];

pub const HELLO: usize = 0;
pub const RING_OPEN: usize = 1;
pub const RING_PAGE: usize = 2;
pub const RING_CLOSE: usize = 3;
pub const FIRST_ORDINAL: usize = 16;
pub const RING_SIGNAL: usize = 1 << (usize::BITS - 1);
pub const REPLY: usize = 1 << 31;
pub const PROTOCOL_ERROR_BASE: usize = 1 << 16;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProtoError {
    Malformed = 1,
    TooLong = 2,
    TooManyCaps = 3,
    Unsendable = 4,
    UnknownMessage = 5,
    Version = 6,
    BadStatus = 7,
    Transport = 8,
    NoMemory = 9,
    Busy = 10,
    Broken = 11,
}

impl ProtoError {
    const ALL: [Self; 11] = [
        Self::Malformed,
        Self::TooLong,
        Self::TooManyCaps,
        Self::Unsendable,
        Self::UnknownMessage,
        Self::Version,
        Self::BadStatus,
        Self::Transport,
        Self::NoMemory,
        Self::Busy,
        Self::Broken,
    ];

    pub const fn status(self) -> usize {
        PROTOCOL_ERROR_BASE + self as usize
    }

    pub fn from_word(status: usize) -> Option<Self> {
        Self::ALL.into_iter().find(|e| e.status() == status)
    }
}

impl Status for ProtoError {
    fn status(&self) -> usize {
        ProtoError::status(*self)
    }

    fn from_code(_: usize) -> Option<Self> {
        None
    }
}

pub trait Status: Sized + From<ProtoError> {
    fn status(&self) -> usize;
    fn from_code(code: usize) -> Option<Self>;

    fn from_status(status: usize) -> Self {
        if status >= PROTOCOL_ERROR_BASE {
            return ProtoError::from_word(status).unwrap_or(ProtoError::BadStatus).into();
        }
        Self::from_code(status).unwrap_or_else(|| ProtoError::BadStatus.into())
    }
}

pub const fn valid_code(code: usize) -> bool {
    code != 0 && code < PROTOCOL_ERROR_BASE
}

pub struct Caller<'a> {
    pub badge: usize,
    deferral: Option<&'a dyn Defer>,
}

pub trait Defer {
    fn defer(&self) -> Option<Deferred>;
}

impl<'a> Caller<'a> {
    pub const fn new(badge: usize) -> Self {
        Self { badge, deferral: None }
    }

    pub const fn deferrable(badge: usize, deferral: &'a dyn Defer) -> Self {
        Self {
            badge,
            deferral: Some(deferral),
        }
    }

    pub const fn known_as(&self, badge: usize) -> Self {
        Self {
            badge,
            deferral: self.deferral,
        }
    }

    pub fn defer(&self) -> Option<Deferred> {
        self.deferral.and_then(|d| d.defer())
    }
}

#[cfg(target_os = "hamixos")]
pub use transport::Deferred;

#[cfg(not(target_os = "hamixos"))]
pub struct Deferred;

pub const MAX_CAPS: usize = 3;

const _: () = assert!(MAX_CAPS <= MSG_MAX_EXTRA_CAPS);

pub const fn fits<T: Wire>() -> bool {
    T::MAX_WORDS <= MSG_MAX_LENGTH && T::CAPS <= MAX_CAPS
}

pub trait Request {
    const ORDINAL: usize;
    type Args: Wire;
    type Reply: Wire;
    type Error: Status;
}

pub trait Dispatch {
    const PROTOCOL: &'static Protocol;

    fn dispatch(&mut self, caller: &Caller, ordinal: usize, request: Reader<'_>) -> Response;
}

pub struct Response {
    pub status: usize,
    pub body: Encoded,
    pub unclaimed: Caps<Cap>,
}

impl Response {
    pub fn reject(status: usize, request: Reader<'_>) -> Self {
        Self {
            status,
            body: Encoded::default(),
            unclaimed: request.into_unclaimed_caps(),
        }
    }

    fn ok(body: Encoded) -> Self {
        Self {
            status: 0,
            body,
            unclaimed: Caps::new(),
        }
    }

    fn failed(status: usize) -> Self {
        Self {
            status,
            body: Encoded::default(),
            unclaimed: Caps::new(),
        }
    }
}

pub fn decode_all<T: Wire>(r: &mut Reader) -> Result<T, ProtoError> {
    let v = T::decode(r)?;
    r.finish()?;
    Ok(v)
}

pub fn encode<T: Wire>(value: &T, spill: &mut [usize]) -> Result<Encoded, ProtoError> {
    let mut w = Writer::new(spill);
    value.encode(&mut w);
    w.finish()
}

pub fn respond<A: Wire, R: Wire, E: Status>(
    mut request: Reader<'_>,
    handler: impl FnOnce(A) -> Result<R, E>,
) -> Response {
    let args = match decode_all::<A>(&mut request) {
        Ok(a) => a,
        Err(e) => return Response::reject(e.status(), request),
    };
    let spill = request.into_spill();
    match handler(args) {
        Ok(v) => match encode(&v, spill) {
            Ok(body) => Response::ok(body),
            Err(e) => Response::failed(e.status()),
        },
        Err(e) => Response::failed(e.status()),
    }
}
