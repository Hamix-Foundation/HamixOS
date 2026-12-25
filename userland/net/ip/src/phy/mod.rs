use crate::time::Instant;

mod loopback;

pub use self::loopback::Loopback;

#[derive(Debug, PartialEq, Eq, Hash, Clone, Copy, Default)]
#[non_exhaustive]
pub struct PacketMeta {}

#[derive(Debug, Clone, Copy, Default)]

pub enum Checksum {
    #[default]
    Both,

    Rx,

    Tx,

    None,
}

impl Checksum {
    pub fn rx(&self) -> bool {
        match *self {
            Checksum::Both | Checksum::Rx => true,
            _ => false,
        }
    }

    pub fn tx(&self) -> bool {
        match *self {
            Checksum::Both | Checksum::Tx => true,
            _ => false,
        }
    }
}

#[derive(Debug, Clone, Default)]
#[non_exhaustive]
pub struct ChecksumCapabilities {
    pub ipv4: Checksum,
    pub udp: Checksum,
    pub tcp: Checksum,

    pub icmpv4: Checksum,

    pub icmpv6: Checksum,
}

impl ChecksumCapabilities {
    pub fn ignored() -> Self {
        ChecksumCapabilities {
            ipv4: Checksum::None,
            udp: Checksum::None,
            tcp: Checksum::None,

            icmpv4: Checksum::None,

            icmpv6: Checksum::None,
        }
    }
}

#[derive(Debug, Clone, Default)]
#[non_exhaustive]
pub struct DeviceCapabilities {
    pub medium: Medium,

    pub max_transmission_unit: usize,

    pub wire_ip_mtu: Option<usize>,

    pub max_burst_size: Option<usize>,

    pub checksum: ChecksumCapabilities,
}

impl DeviceCapabilities {
    pub fn ip_mtu(&self) -> usize {
        match self.medium {
            Medium::Ethernet => self.max_transmission_unit - crate::wire::EthernetFrame::<&[u8]>::header_len(),

            Medium::Ip => self.max_transmission_unit,
        }
    }
}

#[derive(Debug, Default, Eq, PartialEq, Copy, Clone)]
pub enum Medium {
    #[default]
    Ethernet,

    Ip,
}

pub trait Device {
    type RxToken<'a>: RxToken
    where
        Self: 'a;
    type TxToken<'a>: TxToken
    where
        Self: 'a;

    fn receive(&mut self, timestamp: Instant) -> Option<(Self::RxToken<'_>, Self::TxToken<'_>)>;

    fn transmit(&mut self, timestamp: Instant) -> Option<Self::TxToken<'_>>;

    fn capabilities(&self) -> DeviceCapabilities;
}

pub trait RxToken {
    fn consume<R, F>(self, f: F) -> R
    where
        F: FnOnce(&[u8]) -> R;

    fn meta(&self) -> PacketMeta {
        PacketMeta::default()
    }
}

pub trait TxToken {
    fn consume<R, F>(self, len: usize, f: F) -> R
    where
        F: FnOnce(&mut [u8]) -> R;

    #[allow(unused_variables)]
    fn set_meta(&mut self, meta: PacketMeta) {}
}
