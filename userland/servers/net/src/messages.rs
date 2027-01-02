use alloc::vec::Vec;

use hxip::iface::{SocketHandle, SocketSet};
use hxip::socket::{icmp, udp};
use hxip::wire::{IpAddress, IpEndpoint, IpListenEndpoint, IpVersion};
use hxproto::net::Error;

const PACKETS: usize = 16;
pub const BUFFER_BYTES: usize = 64 * 1024;
const ECHO_HEADER_BYTES: usize = 8;
const ECHO_IDENTIFIER: core::ops::Range<usize> = 4..6;
const ECHO_REQUEST_V4: u8 = 8;
const ECHO_REQUEST_V6: u8 = 128;
const LONGEST_ECHO: usize = 1472;

pub fn filled<T: Clone>(value: T, length: usize) -> Result<Vec<T>, Error> {
    let mut buffer = Vec::new();
    buffer.try_reserve_exact(length).map_err(|_| Error::NoMemory)?;
    buffer.resize(length, value);
    Ok(buffer)
}

pub fn datagram_socket(version: IpVersion) -> Result<udp::Socket<'static>, Error> {
    let buffer = || {
        let packets = filled(udp::PacketMetadata::EMPTY, PACKETS)?;
        Ok::<_, Error>(udp::PacketBuffer::new(packets, filled(0, BUFFER_BYTES)?))
    };
    let mut socket = udp::Socket::new(buffer()?, buffer()?);
    socket.set_version(version);
    Ok(socket)
}

pub fn echo_socket() -> Result<icmp::Socket<'static>, Error> {
    let buffer = || {
        let packets = filled(icmp::PacketMetadata::EMPTY, PACKETS)?;
        Ok::<_, Error>(icmp::PacketBuffer::new(packets, filled(0, BUFFER_BYTES)?))
    };
    Ok(icmp::Socket::new(buffer()?, buffer()?))
}

pub enum Messages<'s> {
    Datagrams(&'s mut udp::Socket<'static>),
    Echoes(&'s mut icmp::Socket<'static>, u16),
}

fn echo_request(data: &[u8], identifier: u16, to: IpAddress) -> Result<Vec<u8>, Error> {
    let request = match to {
        IpAddress::Ipv4(_) => ECHO_REQUEST_V4,
        IpAddress::Ipv6(_) => ECHO_REQUEST_V6,
    };
    if data.len() > LONGEST_ECHO {
        return Err(Error::MessageTooLong);
    }
    if data.len() < ECHO_HEADER_BYTES || data[..2] != [request, 0] {
        return Err(Error::Invalid);
    }
    let mut packet = data.to_vec();
    packet[ECHO_IDENTIFIER].copy_from_slice(&identifier.to_be_bytes());
    Ok(packet)
}

impl<'s> Messages<'s> {
    pub fn datagrams(set: &'s mut SocketSet<'static>, handle: SocketHandle) -> Self {
        Self::Datagrams(set.get_mut(handle))
    }

    pub fn echoes(set: &'s mut SocketSet<'static>, handle: SocketHandle, identifier: u16) -> Self {
        Self::Echoes(set.get_mut(handle), identifier)
    }

    pub fn bind(&mut self, endpoint: IpListenEndpoint) -> Result<(), Error> {
        match self {
            Self::Datagrams(udp) => udp.bind(endpoint).map_err(|_| Error::Invalid),
            Self::Echoes(echo, _) => echo
                .bind(icmp::Endpoint::Ident(endpoint.port))
                .map_err(|_| Error::Invalid),
        }
    }

    pub fn receive(self) -> Option<(&'s [u8], IpEndpoint)> {
        match self {
            Self::Datagrams(udp) => udp.recv().ok().map(|(data, meta)| (data, meta.endpoint)),
            Self::Echoes(echo, _) => echo.recv().ok().map(|(data, from)| (data, IpEndpoint::new(from, 0))),
        }
    }

    pub fn first(self) -> Option<(&'s [u8], IpEndpoint)> {
        match self {
            Self::Datagrams(udp) => udp.peek().ok().map(|(data, meta)| (data, meta.endpoint)),
            Self::Echoes(echo, _) => echo.peek().ok().map(|(data, from)| (data, IpEndpoint::new(from, 0))),
        }
    }

    pub fn send(&mut self, data: &[u8], to: IpEndpoint) -> Option<Result<u32, Error>> {
        let full = match self {
            Self::Datagrams(udp) => match udp.send_slice(data, to) {
                Ok(()) => false,
                Err(udp::SendError::BufferFull) => true,
                Err(udp::SendError::Unaddressable) => return Some(Err(Error::NetworkUnreachable)),
            },
            Self::Echoes(echo, identifier) => {
                let packet = match echo_request(data, *identifier, to.addr) {
                    Ok(packet) => packet,
                    Err(e) => return Some(Err(e)),
                };
                match echo.send_slice(&packet, to.addr) {
                    Ok(()) => false,
                    Err(icmp::SendError::BufferFull) => true,
                    Err(icmp::SendError::Unaddressable) => return Some(Err(Error::NetworkUnreachable)),
                }
            }
        };
        (!full).then_some(Ok(data.len() as u32))
    }

    pub fn can_receive(&self) -> bool {
        match self {
            Self::Datagrams(udp) => udp.can_recv(),
            Self::Echoes(echo, _) => echo.can_recv(),
        }
    }

    pub fn can_send(&self) -> bool {
        match self {
            Self::Datagrams(udp) => udp.can_send(),
            Self::Echoes(echo, _) => echo.can_send(),
        }
    }

    pub fn hop_limit(&self) -> Option<u8> {
        match self {
            Self::Datagrams(udp) => udp.hop_limit(),
            Self::Echoes(echo, _) => echo.hop_limit(),
        }
    }

    pub fn set_hop_limit(&mut self, limit: u8) {
        match self {
            Self::Datagrams(udp) => udp.set_hop_limit(Some(limit)),
            Self::Echoes(echo, _) => echo.set_hop_limit(Some(limit)),
        }
    }
}
