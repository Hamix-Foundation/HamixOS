use crate::iface::Context;
use crate::time::Instant;

pub mod dhcpv4;

pub mod dns;

pub mod icmp;

pub mod raw;

pub mod tcp;

pub mod udp;

#[derive(Debug, PartialOrd, Ord, PartialEq, Eq, Clone, Copy)]

pub(crate) enum PollAt {
    Now,

    Time(Instant),

    Ingress,
}

#[derive(Debug)]
#[allow(clippy::large_enum_variant)]
pub enum Socket<'a> {
    Raw(raw::Socket<'a>),

    Icmp(icmp::Socket<'a>),

    Udp(udp::Socket<'a>),

    Tcp(tcp::Socket<'a>),

    Dhcpv4(dhcpv4::Socket<'a>),

    Dns(dns::Socket<'a>),
}

impl<'a> Socket<'a> {
    pub(crate) fn poll_at(&self, cx: &mut Context) -> PollAt {
        match self {
            Socket::Raw(s) => s.poll_at(cx),

            Socket::Icmp(s) => s.poll_at(cx),

            Socket::Udp(s) => s.poll_at(cx),

            Socket::Tcp(s) => s.poll_at(cx),

            Socket::Dhcpv4(s) => s.poll_at(cx),

            Socket::Dns(s) => s.poll_at(cx),
        }
    }
}

pub trait AnySocket<'a> {
    fn upcast(self) -> Socket<'a>;
    fn downcast<'c>(socket: &'c Socket<'a>) -> Option<&'c Self>
    where
        Self: Sized;
    fn downcast_mut<'c>(socket: &'c mut Socket<'a>) -> Option<&'c mut Self>
    where
        Self: Sized;
}

macro_rules! from_socket {
    ($socket:ty, $variant:ident) => {
        impl<'a> AnySocket<'a> for $socket {
            fn upcast(self) -> Socket<'a> {
                Socket::$variant(self)
            }

            fn downcast<'c>(socket: &'c Socket<'a>) -> Option<&'c Self> {
                #[allow(unreachable_patterns)]
                match socket {
                    Socket::$variant(socket) => Some(socket),
                    _ => None,
                }
            }

            fn downcast_mut<'c>(socket: &'c mut Socket<'a>) -> Option<&'c mut Self> {
                #[allow(unreachable_patterns)]
                match socket {
                    Socket::$variant(socket) => Some(socket),
                    _ => None,
                }
            }
        }
    };
}

from_socket!(raw::Socket<'a>, Raw);

from_socket!(icmp::Socket<'a>, Icmp);

from_socket!(udp::Socket<'a>, Udp);

from_socket!(tcp::Socket<'a>, Tcp);

from_socket!(dhcpv4::Socket<'a>, Dhcpv4);

from_socket!(dns::Socket<'a>, Dns);
