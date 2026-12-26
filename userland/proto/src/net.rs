use crate::vfs::{IO_BYTES, Stat, Status};
use crate::{Bytes, Cap};

pub const SERVICE: &str = "/svc/net";
pub const STREAM: u8 = 1;
pub const DATAGRAM: u8 = 2;
pub const ECHO: u8 = 3;
pub const DATAGRAM_BYTES: usize = 65507;
pub const FAMILY_V4: u8 = 4;
pub const FAMILY_V6: u8 = 6;
pub const NET_DEVICE: u64 = 0x6e65_7400;
pub const HOST_BYTES: usize = 255;
pub const NAME_BYTES: usize = 16;
pub const RESOLVED_MAX: usize = 4;
pub const LINK_ETHERNET: u8 = 1;
pub const LINK_WIRELESS: u8 = 2;
pub const LINK_LOOPBACK: u8 = 3;
pub const OPTION_NO_DELAY: u8 = 1;
pub const OPTION_KEEP_ALIVE: u8 = 2;
pub const OPTION_LINGER: u8 = 3;
pub const OPTION_KEEP_ALIVE_INTERVAL: u8 = 4;
pub const OPTION_KEEP_ALIVE_COUNT: u8 = 5;
pub const OPTION_HOP_LIMIT: u8 = 6;
pub const OPTION_REUSE_ADDRESS: u8 = 7;
pub const OPTION_BROADCAST: u8 = 8;
pub const OPTION_LISTENING: u8 = 9;
pub const OPTION_SEND_BUFFER: u8 = 10;
pub const OPTION_RECEIVE_BUFFER: u8 = 11;

crate::structure! {
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub struct Address {
        pub family: u8,
        pub port: u16,
        pub high: u64,
        pub low: u64,
    }
}

impl Address {
    pub const fn v4(octets: [u8; 4], port: u16) -> Self {
        Self {
            family: FAMILY_V4,
            port,
            high: 0,
            low: u32::from_be_bytes(octets) as u64,
        }
    }

    pub const fn v4_octets(&self) -> [u8; 4] {
        (self.low as u32).to_be_bytes()
    }

    pub const fn v6(octets: [u8; 16], port: u16) -> Self {
        let value = u128::from_be_bytes(octets);
        Self {
            family: FAMILY_V6,
            port,
            high: (value >> 64) as u64,
            low: value as u64,
        }
    }

    pub const fn v6_octets(&self) -> [u8; 16] {
        (((self.high as u128) << 64) | self.low as u128).to_be_bytes()
    }

    pub const fn is_unspecified(&self) -> bool {
        self.high == 0 && self.low == 0
    }
}

crate::structure! {
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub struct Link {
        pub name: Bytes<NAME_BYTES>,
        pub kind: u8,
        pub enabled: bool,
        pub carrier: bool,
        pub configured: bool,
        pub hardware: u64,
        pub address: Address,
        pub prefix: u8,
        pub gateway: Address,
        pub dns: Address,
        pub received: u64,
        pub sent: u64,
    }
}

crate::structure! {
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub struct Resolved {
        pub count: u8,
        pub first: Address,
        pub second: Address,
        pub third: Address,
        pub fourth: Address,
    }
}

impl Resolved {
    pub fn push(&mut self, address: Address) -> bool {
        let slot = match self.count {
            0 => &mut self.first,
            1 => &mut self.second,
            2 => &mut self.third,
            3 => &mut self.fourth,
            _ => return false,
        };
        *slot = address;
        self.count += 1;
        true
    }

    pub fn addresses(&self) -> impl Iterator<Item = Address> + '_ {
        [self.first, self.second, self.third, self.fourth]
            .into_iter()
            .take(usize::from(self.count).min(RESOLVED_MAX))
    }
}

pub const SSID_BYTES: usize = 32;
pub const PASSPHRASE_BYTES: usize = 64;
pub const SECURITY_OPEN: u8 = 0;
pub const SECURITY_UNSUPPORTED: u8 = 1;
pub const SECURITY_WPA2: u8 = 2;
pub const SECURITY_WPA3: u8 = 3;

crate::structure! {
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub struct Station {
        pub ssid: Bytes<SSID_BYTES>,
        pub quality: u8,
        pub security: u8,
        pub channel: u8,
        pub connected: bool,
    }
}

pub const MASTER_BYTES: usize = 32;
pub const RADIO_IDLE: u8 = 0;
pub const RADIO_SCANNING: u8 = 1;
pub const RADIO_JOINING: u8 = 2;
pub const RADIO_CONNECTED: u8 = 3;
pub const FAILURE_NONE: u8 = 0;
pub const FAILURE_NOT_FOUND: u8 = 1;
pub const FAILURE_NEEDS_PASSPHRASE: u8 = 2;
pub const FAILURE_UNSUPPORTED: u8 = 3;
pub const FAILURE_REFUSED: u8 = 4;
pub const FAILURE_NO_ANSWER: u8 = 5;
pub const FAILURE_WRONG_PASSPHRASE: u8 = 6;

crate::structure! {
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub struct RadioState {
        pub state: u8,
        pub failure: u8,
        pub ssid: Bytes<SSID_BYTES>,
    }
}

crate::structure! {
    #[derive(Clone, Copy, Default, PartialEq, Eq)]
    pub struct KnownNetwork {
        pub ssid: Bytes<SSID_BYTES>,
        pub secured: bool,
        pub master: Bytes<MASTER_BYTES>,
    }
}

pub const STATE_NONE: u8 = 0;
pub const STATE_LISTEN: u8 = 1;
pub const STATE_SYN_SENT: u8 = 2;
pub const STATE_SYN_RECEIVED: u8 = 3;
pub const STATE_ESTABLISHED: u8 = 4;
pub const STATE_CLOSE_WAIT: u8 = 5;
pub const STATE_FIN_WAIT_1: u8 = 6;
pub const STATE_CLOSING: u8 = 7;
pub const STATE_LAST_ACK: u8 = 8;
pub const STATE_FIN_WAIT_2: u8 = 9;
pub const STATE_TIME_WAIT: u8 = 10;
pub const STATE_CLOSED: u8 = 11;

crate::structure! {
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub struct Conversation {
        pub next: u32,
        pub kind: u8,
        pub family: u8,
        pub state: u8,
        pub received: u32,
        pub unsent: u32,
        pub local: Address,
        pub peer: Address,
    }
}

crate::protocol! {
    name "hxnet";
    version (1, 10);
    errors {
        NotFound = 1,
        BadHandle = 7,
        Invalid = 11,
        Busy = 13,
        TooManyHandles = 14,
        Io = 15,
        NoMemory = 16,
        BrokenPipe = 17,
        NotSeekable = 18,
        NotPermitted = 20,
        WouldBlock = 22,
        NotSocket = 25,
        NotConnected = 26,
        AlreadyConnected = 27,
        ConnectionRefused = 28,
        AddressInUse = 29,
        ConnectionReset = 31,
        TimedOut = 32,
        NetworkUnreachable = 33,
        HostUnreachable = 34,
        AddressNotAvailable = 35,
        Unsupported = 36,
        InProgress = 37,
        NetworkDown = 38,
        MessageTooLong = 39,
    }
    messages {
        18 duplicate() -> Cap;
        19 close() -> ();
        20 read(count: u32) -> Bytes<IO_BYTES>;
        22 write(data: Bytes<IO_BYTES>) -> u32;
        25 stat() -> Stat;
        44 status() -> Status;
        50 poll(events: u16, signal: Option<Cap>) -> u16;
        51 read_now(count: u32) -> Bytes<IO_BYTES>;
        52 write_now(data: Bytes<IO_BYTES>) -> u32;
        71 shutdown(how: u8) -> ();
        90 peek(offset: u32, count: u32) -> Bytes<IO_BYTES>;
        91 stage_message(part: Bytes<IO_BYTES>, first: bool) -> ();
        95 message_rest() -> Bytes<IO_BYTES>;
        100 socket(kind: u8, family: u8) -> Cap;
        101 bind_to(address: Address) -> ();
        102 connect_to(address: Address, wait: bool) -> ();
        103 listen(backlog: u32) -> ();
        104 accept(wait: bool) -> (Cap, Address);
        105 local_address() -> Address;
        106 peer_address() -> Address;
        107 send_to(data: Bytes<IO_BYTES>, address: Address, wait: bool) -> u32;
        108 receive_from(count: u32, wait: bool) -> (Bytes<IO_BYTES>, Address);
        109 take_error() -> u32;
        110 link(index: u32) -> Option<Link>;
        111 resolve(host: Bytes<HOST_BYTES>) -> Resolved;
        112 set_enabled(index: u32, enabled: bool) -> ();
        113 watch(signal: Cap) -> ();
        114 kind() -> u8;
        115 set_option(name: u8, value: u32) -> ();
        116 scan(index: u32) -> u32;
        117 station(index: u32, position: u32) -> Option<Station>;
        118 join(index: u32, ssid: Bytes<SSID_BYTES>, passphrase: Bytes<PASSPHRASE_BYTES>) -> ();
        119 option(name: u8) -> u32;
        120 send_message(last: Bytes<IO_BYTES>, staged: bool, to: Option<Address>, wait: bool) -> u32;
        121 receive_message(count: u32, keep: bool) -> (Bytes<IO_BYTES>, u32, Address);
        122 conversation(position: u32) -> Option<Conversation>;
        123 stations(index: u32) -> u32;
        124 radio(index: u32) -> RadioState;
        125 leave(index: u32) -> ();
        126 known(index: u32, position: u32) -> Option<KnownNetwork>;
        127 remember(index: u32, network: KnownNetwork) -> ();
        128 forget(index: u32, ssid: Bytes<SSID_BYTES>) -> ();
        142 waiting() -> (u32, u32);
    }
}
