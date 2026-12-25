use core::ffi::c_int;

use hxproto::net::Address;
use hxproto::vfs::{IO_BYTES, LocalName};
use hxproto::{Bytes, Cap};
use hxrt::sys::abi::CPtr;

use crate::errno::{EINVAL, Errno};
use crate::event::Direction;
use crate::spin::Spin;
use crate::state;

use super::inet;
use super::socket::Socket;

static EXCHANGE: Spin<()> = Spin::new(());

pub fn is_quiet() -> bool {
    EXCHANGE.is_free()
}

#[derive(Clone, Copy)]
pub enum Target {
    Peer,
    Internet(Address),
    Local(CPtr, LocalName),
}

#[derive(Clone, Copy)]
pub enum Origin {
    Unknown,
    Internet(Address),
    Local(LocalName),
}

pub struct Arrival {
    pub copied: usize,
    pub total: usize,
    pub from: Origin,
}

fn deliver(socket: &Socket, last: Bytes<IO_BYTES>, staged: bool, to: &Target, wait: bool) -> Result<u32, Errno> {
    let cap = socket.entry.file;
    let sent = match (*to, socket.inet) {
        (Target::Peer, true) => inet::socket(cap).send_message(last, staged, None, wait)?,
        (Target::Internet(address), true) => inet::socket(cap).send_message(last, staged, Some(address), wait)?,
        (Target::Peer, false) => state::file(cap).send_message(last, staged, wait)?,
        (Target::Local(base, path), false) => {
            state::file(base).send_message_to(Cap::Slot(cap), path, last, staged, wait)?
        }
        _ => return Err(Errno(EINVAL)),
    };
    Ok(sent)
}

fn stage(socket: &Socket, part: &[u8], first: bool) -> Result<(), Errno> {
    let part = Bytes::from_slice(part).ok_or(Errno(EINVAL))?;
    match socket.inet {
        true => inet::socket(socket.entry.file).stage_message(part, first)?,
        false => state::file(socket.entry.file).stage_message(part, first)?,
    }
    Ok(())
}

fn deliver_long(socket: &Socket, data: &[u8], to: &Target) -> Result<u32, Errno> {
    EXCHANGE.with(|()| {
        let (staged, last) = data.split_at((data.len() - 1) / IO_BYTES * IO_BYTES);
        for (i, part) in staged.chunks(IO_BYTES).enumerate() {
            stage(socket, part, i == 0)?;
        }
        let last = Bytes::from_slice(last).ok_or(Errno(EINVAL))?;
        deliver(socket, last, true, to, false)
    })
}

pub(crate) fn send(socket: &Socket, data: &[u8], to: &Target, flags: c_int) -> Result<usize, Errno> {
    let sent = match Bytes::from_slice(data) {
        Some(short) => socket.patiently(Direction::Write, flags, |wait| deliver(socket, short, false, to, wait)),
        None => socket.repeatedly(Direction::Write, flags, || deliver_long(socket, data, to)),
    };
    sent.map(|n| n as usize)
}

fn fetch(socket: &Socket, out: &mut [u8], peek: bool) -> Result<Arrival, Errno> {
    let wanted = u32::try_from(out.len()).unwrap_or(u32::MAX);
    EXCHANGE.with(|()| {
        let cap = socket.entry.file;
        let (first, total, from) = match socket.inet {
            true => {
                let (data, total, from) = inet::socket(cap).receive_message(wanted, peek)?;
                (data, total, Origin::Internet(from))
            }
            false => {
                let (data, total, from) = state::file(cap).receive_message(wanted, peek)?;
                (data, total, Origin::Local(from))
            }
        };
        let total = total as usize;
        let copied = total.min(out.len());
        let mut part = first;
        let mut filled = 0;
        while filled < copied && !part.as_slice().is_empty() {
            let bytes = part.as_slice();
            let end = (filled + bytes.len()).min(copied);
            out[filled..end].copy_from_slice(&bytes[..end - filled]);
            filled = end;
            if filled < copied {
                part = match socket.inet {
                    true => inet::socket(cap).message_rest()?,
                    false => state::file(cap).message_rest()?,
                };
            }
        }
        Ok(Arrival {
            copied: filled,
            total,
            from,
        })
    })
}

pub(crate) fn receive(socket: &Socket, out: &mut [u8], peek: bool, flags: c_int) -> Result<Arrival, Errno> {
    socket.repeatedly(Direction::Read, flags, || fetch(socket, out, peek))
}
