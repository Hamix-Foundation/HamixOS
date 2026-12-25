use alloc::vec::Vec;
use core::ffi::{c_int, c_uint};

use hxproto::net::{Address, Conversation, DATAGRAM, FAMILY_V6, STREAM};

use super::inet::{SOCK_DGRAM, SOCK_STREAM};
use super::{AF_INET, AF_INET6, inet};
use crate::errno::{ENOMEM, Errno};

const SOCK_RAW: c_int = 3;
const STORAGE_BYTES: usize = 128;

#[repr(C, align(8))]
struct Storage([u8; STORAGE_BYTES]);

#[repr(C)]
struct KinfoSocket {
    family: c_int,
    kind: c_int,
    state: c_int,
    received: c_uint,
    unsent: c_uint,
    padding: c_uint,
    local: Storage,
    remote: Storage,
}

fn storage_of(address: &Address) -> Storage {
    let mut storage = Storage([0; STORAGE_BYTES]);
    let mut length = STORAGE_BYTES as u32;
    inet::write_address(address, storage.0.as_mut_ptr().cast(), &raw mut length);
    storage
}

fn describe(found: &Conversation) -> KinfoSocket {
    KinfoSocket {
        family: if found.family == FAMILY_V6 { AF_INET6 } else { AF_INET },
        kind: match found.kind {
            STREAM => SOCK_STREAM,
            DATAGRAM => SOCK_DGRAM,
            _ => SOCK_RAW,
        },
        state: c_int::from(found.state),
        received: found.received,
        unsent: found.unsent,
        padding: 0,
        local: storage_of(&found.local),
        remote: storage_of(&found.peer),
    }
}

pub fn conversations() -> Result<Vec<u8>, Errno> {
    let net = inet::service()?;
    let mut all = Vec::new();
    let mut position = 0;
    while let Some(found) = net.conversation(position)? {
        let entry = describe(&found);
        let raw = unsafe { core::slice::from_raw_parts((&raw const entry).cast::<u8>(), size_of::<KinfoSocket>()) };
        all.try_reserve(raw.len()).map_err(|_| Errno(ENOMEM))?;
        all.extend_from_slice(raw);
        if found.next <= position {
            break;
        }
        position = found.next;
    }
    Ok(all)
}
