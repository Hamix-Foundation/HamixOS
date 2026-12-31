use alloc::vec::Vec;

use super::firmware::Trigger;
use crate::Station;

pub const ALIVE: u16 = 0x01;
pub const STARTED: u16 = 0x04;
pub const CHANNEL_CONTEXT: u16 = 0x08;
pub const STATION: u16 = 0x18;
pub const REMOVE_STATION: u16 = 0x19;
pub const TRANSMIT: u16 = 0x1c;
pub const QUEUE: u16 = 0x1d;
pub const FLUSH: u16 = 0x1e;
pub const NETWORK_CONTEXT: u16 = 0x28;
pub const TIME_EVENT: u16 = 0x29;
pub const TIME_EVENT_NEWS: u16 = 0x2a;
pub const BINDING: u16 = 0x2b;
pub const QUOTA: u16 = 0x2c;
pub const RATES: u16 = 0x4e;
pub const RADIO_CONFIGURATION: u16 = 0x6a;
pub const CALIBRATION_RESULT: u16 = 0x6b;
pub const CALIBRATION: u16 = 0x6c;
pub const DEVICE_POWER: u16 = 0x77;
pub const STORED: u16 = 0x88;
pub const TRANSMITTERS: u16 = 0x98;
pub const BLUETOOTH: u16 = 0x9b;
pub const NETWORK_POWER: u16 = 0xa9;
pub const SIGNAL: u16 = 0xc0;
pub const FRAME: u16 = 0xc1;
pub const COUNTRY: u16 = 0xc8;
pub const GROUP_FILTER: u16 = 0xd0;
pub const SMART_FIFO: u16 = 0xd1;
pub const BEACON_FILTER: u16 = 0xd2;
pub const SCAN_CONFIGURATION: u16 = 0x10c;
pub const SCAN: u16 = 0x10d;
pub const STOP_SCAN: u16 = 0x10e;
pub const SCANNED: u16 = 0x0f;
pub const PAGING: u16 = 0x14f;
pub const HEAT_LIMITS: u16 = 0x404;
pub const QUEUES_ON_DEMAND: u16 = 0x500;

pub const OWN_STATION: u8 = 0;
pub const SCAN_STATION: u8 = 1;
pub const COMMAND_QUEUE: usize = 0;
pub const SCAN_QUEUE: usize = 1;
pub const FRAME_QUEUE: usize = 5;
pub const BEST_EFFORT_FIFO: u8 = 1;
pub const SCAN_FIFO: u8 = 5;
pub const PLAIN_STREAM: u8 = 0;
pub const MANAGEMENT_STREAM: u8 = 8;
pub const STATION_ACCEPTED: u32 = 1;

const SCAN_NETWORK: u32 = 4;
const SCAN_STATION_KIND: u8 = 4;
const NONE: u32 = 0xffff_ffff;
const BINDINGS: usize = 4;
const FULL_QUOTA: u32 = 128;
const WINDOW: u8 = 64;
const SCAN_CHANNEL_LIST: core::ops::RangeInclusive<u8> = 1..=13;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Add = 1,
    Modify = 2,
    Remove = 3,
}

#[derive(Default)]
struct Order(Vec<u8>);

impl Order {
    fn bytes(mut self, bytes: &[u8]) -> Self {
        self.0.extend_from_slice(bytes);
        self
    }

    fn byte(self, value: u8) -> Self {
        self.bytes(&[value])
    }

    fn half(self, value: u16) -> Self {
        self.bytes(&value.to_le_bytes())
    }

    fn word(self, value: u32) -> Self {
        self.bytes(&value.to_le_bytes())
    }

    fn words(self, values: &[u32]) -> Self {
        values.iter().fold(self, |order, &value| order.word(value))
    }

    fn zeros(mut self, count: usize) -> Self {
        self.0.resize(self.0.len() + count, 0);
        self
    }

    fn done(self) -> Vec<u8> {
        self.0
    }
}

pub fn word(value: u32) -> Vec<u8> {
    Order::default().word(value).done()
}

pub fn radio_configuration(radio: u32, trigger: Trigger) -> Vec<u8> {
    let Trigger { flow, event } = trigger;
    Order::default().words(&[radio, flow, event]).done()
}

pub fn calibration(kind: u16, data: &[u8]) -> Vec<u8> {
    Order::default().half(kind).half(data.len() as u16).bytes(data).done()
}

pub fn stored(section: u16, offset: u16, length: u16) -> Vec<u8> {
    let order = Order::default().zeros(2).half(section);
    order.half(offset).half(length).done()
}

pub fn paging(blocks: &[u64], pages_in_last: usize) -> Vec<u8> {
    const SECURED: u32 = 1 << 9;
    const ENABLED: u32 = 1 << 8;
    const BLOCK_LOG: u32 = 15;
    const LISTED: usize = 33;
    let flags = SECURED | ENABLED | pages_in_last as u32;
    let count = blocks.len().saturating_sub(1) as u32;
    let mut order = Order::default().words(&[flags, BLOCK_LOG, count]);
    for block in blocks.iter().take(LISTED) {
        order = order.word((block >> 12) as u32);
    }
    order.zeros((LISTED - blocks.len().min(LISTED)) * 4).done()
}

pub fn bluetooth() -> Vec<u8> {
    const WIRELESS_FIRST: u32 = 3;
    const HIGH_BAND: u32 = 1 << 4;
    Order::default().words(&[WIRELESS_FIRST, HIGH_BAND]).done()
}

pub fn queue(station: u8, stream: u8, queue: usize, fifo: u8) -> Vec<u8> {
    let order = Order::default().bytes(&[0, station, stream, queue as u8, 1, 0, fifo, WINDOW]);
    order.zeros(4).done()
}

struct StationOrder {
    changes: bool,
    network: u32,
    address: Station,
    id: u8,
    flags: u32,
    flags_mask: u32,
    kind: u8,
    queues: u32,
}

impl StationOrder {
    fn done(self) -> Vec<u8> {
        const CHANGE_STREAMS: u8 = 1 << 1;
        const CHANGE_QUEUES: u8 = 1 << 7;
        const NO_AGGREGATION: u16 = 0xffff;
        let is_draining = self.flags_mask & DRAIN != 0;
        let changed = if self.changes && !is_draining {
            CHANGE_STREAMS | CHANGE_QUEUES
        } else {
            0
        };
        let order = Order::default().byte(self.changes.into()).byte(0);
        let order = order
            .half(if is_draining { 0 } else { NO_AGGREGATION })
            .word(self.network);
        let order = order.bytes(&self.address).zeros(2);
        let order = order.byte(self.id).byte(changed).zeros(2);
        let order = order.word(self.flags).word(self.flags_mask).zeros(4 + 2 + 1);
        order.byte(self.kind).zeros(4).word(self.queues).zeros(4).done()
    }
}

const DRAIN: u32 = 1 << 12;
const WIDTH_AND_STREAMS: u32 = 3 << 26 | 3 << 28;

pub fn scan_station() -> Vec<u8> {
    let order = StationOrder {
        changes: false,
        network: SCAN_NETWORK,
        address: Station::default(),
        id: SCAN_STATION,
        flags: 0,
        flags_mask: 0,
        kind: SCAN_STATION_KIND,
        queues: 1 << SCAN_QUEUE,
    };
    order.done()
}

pub fn station(network: Station, changes: bool) -> Vec<u8> {
    let order = StationOrder {
        changes,
        network: 0,
        address: if changes { Station::default() } else { network },
        id: OWN_STATION,
        flags: 0,
        flags_mask: WIDTH_AND_STREAMS,
        kind: 0,
        queues: 1 << FRAME_QUEUE,
    };
    order.done()
}

pub fn drain(is_draining: bool) -> Vec<u8> {
    let order = StationOrder {
        changes: true,
        network: 0,
        address: Station::default(),
        id: OWN_STATION,
        flags: if is_draining { DRAIN } else { 0 },
        flags_mask: DRAIN,
        kind: 0,
        queues: 0,
    };
    order.done()
}

pub fn flush() -> Vec<u8> {
    Order::default().word(OWN_STATION.into()).half(0xffff).zeros(2).done()
}

#[derive(Clone, Copy)]
pub struct Chains {
    pub transmitters: u8,
    pub receivers: u8,
}

pub fn channel_context(id: u32, action: Action, channel: u8, chains: Chains) -> Vec<u8> {
    const LOW_BAND: u8 = 1;
    const ONE_CHAIN: u32 = 1 << 10 | 1 << 12;
    let order = Order::default().words(&[id, action as u32, 0, 0]);
    let order = order.bytes(&[LOW_BAND, channel, 0, 0]);
    let order = order.word(chains.transmitters.into());
    order.word(u32::from(chains.receivers) << 1 | ONE_CHAIN).zeros(8).done()
}

pub fn binding(action: Action) -> Vec<u8> {
    Order::default().words(&[0, action as u32, 0, NONE, NONE, 0]).done()
}

pub fn quota(is_running: bool) -> Vec<u8> {
    let share = if is_running { FULL_QUOTA } else { 0 };
    let order = Order::default().words(&[0, share, 0, 0]);
    (1..BINDINGS)
        .fold(order, |order, _| order.words(&[NONE, 0, 0, 0]))
        .done()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Beacon {
    pub time: u64,
    pub heard_at: u32,
    pub interval: u16,
    pub capability: u16,
    pub group_count: u8,
    pub group_period: u8,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Membership {
    pub identifier: u16,
    pub beacon: Beacon,
}

const TIME_UNIT_US: u32 = 1024;

fn reciprocal(value: u32) -> u32 {
    u32::MAX.checked_div(value).unwrap_or(0)
}

impl Membership {
    fn describe(&self, order: Order) -> Order {
        const LISTEN_INTERVAL: u32 = 10;
        let Beacon {
            time,
            heard_at,
            interval,
            group_count,
            group_period,
            ..
        } = self.beacon;
        let interval = u32::from(interval);
        let group = interval * u32::from(group_period);
        let until_group = u32::from(group_count) * interval * TIME_UNIT_US;
        order
            .words(&[1, heard_at.wrapping_add(until_group)])
            .bytes(&time.wrapping_add(until_group.into()).to_le_bytes())
            .words(&[interval, reciprocal(interval), group, reciprocal(group)])
            .words(&[LISTEN_INTERVAL, self.identifier.into(), heard_at])
    }
}

pub fn network_context(action: Action, own: Station, network: Station, membership: Option<Membership>) -> Vec<u8> {
    const MEMBER: u32 = 5;
    const SLOW_BASIC_RATES: u32 = 0b1111;
    const FAST_BASIC_RATES: u32 = 0b1_0101;
    const SHORT_PREAMBLE: u16 = 1 << 5;
    const SHORT_SLOT: u16 = 1 << 10;
    const SHORT_PREAMBLE_FLAG: u32 = 1 << 5;
    const SHORT_SLOT_FLAG: u32 = 1 << 4;
    const HEAR_GROUP: u32 = 1 << 2;
    const HEAR_BEACONS: u32 = 1 << 6;
    const ACCESS: [(u16, u16, u8, u16); 4] = [(15, 1023, 7, 0), (15, 1023, 3, 0), (7, 15, 2, 3008), (3, 7, 2, 1504)];
    const MEMBERSHIP_BYTES: usize = 48;
    let capability = membership.map_or(0, |membership| membership.beacon.capability);
    let flag = |bit: u16, flag: u32| if capability & bit != 0 { flag } else { 0 };
    let order = Order::default().words(&[0, action as u32, MEMBER, 0]);
    let order = order.bytes(&own).zeros(2).bytes(&network).zeros(2);
    let order = order.words(&[SLOW_BASIC_RATES, FAST_BASIC_RATES, 0]);
    let order = order.word(flag(SHORT_PREAMBLE, SHORT_PREAMBLE_FLAG));
    let order = order.word(flag(SHORT_SLOT, SHORT_SLOT_FLAG));
    let mut order = order.words(&[HEAR_GROUP | HEAR_BEACONS, 0]);
    for (fifo, (least, most, spacing, burst)) in ACCESS.into_iter().enumerate() {
        order = order.half(least).half(most).byte(spacing).byte(1 << fifo).half(burst);
    }
    let order = order.zeros(8);
    let whole = order.0.len() + MEMBERSHIP_BYTES;
    let order = match membership {
        Some(membership) => membership.describe(order),
        None => order,
    };
    let missing = whole - order.0.len();
    order.zeros(missing).done()
}

pub fn protect(duration: u32, latest: u32) -> Vec<u8> {
    const TELL_START: u16 = 1 << 0;
    const TELL_END: u16 = 1 << 1;
    const AT_ONCE: u16 = 1 << 11;
    let order = Order::default().words(&[0, Action::Add as u32, 0, 0, latest, 0, 1, duration]);
    order.bytes(&[1, 0]).half(TELL_START | TELL_END | AT_ONCE).done()
}

pub fn unprotect(event: u32) -> Vec<u8> {
    let order = Order::default().words(&[0, Action::Remove as u32, event]);
    order.zeros(24).done()
}

pub fn smart_fifo(is_member: bool) -> Vec<u8> {
    const FULL: u32 = 1;
    const OFF: u32 = 3;
    const SCAN_MARK: u32 = 4096;
    const MEMBER_MARK: u32 = 4096;
    const IDLE_MARK: u32 = 8192;
    const LONG_DELAY: u32 = 1_000_000;
    const SCENARIOS: usize = 5;
    let (state, mark) = if is_member {
        (FULL, MEMBER_MARK)
    } else {
        (OFF, IDLE_MARK)
    };
    let mut order = Order::default().words(&[state, SCAN_MARK, mark]);
    order = order.words(&[LONG_DELAY; SCENARIOS * 2]);
    for scenario in 0..SCENARIOS {
        order = order.words(match (is_member, scenario) {
            (false, _) => &[400, 160],
            (true, 2) => &[10_016, 2016],
            (true, _) => &[2016, 320],
        });
    }
    order.done()
}

pub fn group_filter(network: Station) -> Vec<u8> {
    Order::default().bytes(&[1, 0, 0, 1]).bytes(&network).zeros(2).done()
}

pub fn device_power() -> Vec<u8> {
    const MAY_SLEEP: u16 = 1;
    Order::default().half(MAY_SLEEP).zeros(2).done()
}

pub fn network_power(beacon: Beacon) -> Vec<u8> {
    const MAY_SLEEP: u16 = 1;
    const KEEP_ALIVE_S: u32 = 25;
    let group = u32::from(beacon.interval) * u32::from(beacon.group_period.max(1));
    let keep_alive = (3 * group).div_ceil(1000).max(KEEP_ALIVE_S);
    let order = Order::default().word(0).half(MAY_SLEEP).half(keep_alive as u16);
    order.zeros(32).done()
}

pub fn no_beacon_filter() -> Vec<u8> {
    Order::default().zeros(44).done()
}

pub fn heat_limits() -> Vec<u8> {
    Order::default().zeros(20).done()
}

pub fn country() -> Vec<u8> {
    const WHOLE_WORLD: u16 = (b'Z' as u16) << 8 | b'Z' as u16;
    const ASK_FIRMWARE: u8 = 0x10;
    Order::default().half(WHOLE_WORLD).byte(ASK_FIRMWARE).zeros(25).done()
}

pub fn scan_configuration(own: Station, chains: Chains, listed: usize) -> Vec<u8> {
    const ACTIVATE: u32 = 1 << 0;
    const ALLOW_COUNTRY: u32 = 1 << 3;
    const SET_FIELDS: u32 = 1 << 8 | 1 << 9 | 1 << 10 | 1 << 11 | 1 << 13 | 1 << 14 | 1 << 15;
    const NOT_FRAGMENTED: u32 = 1 << 17;
    const ALL_RATES: u32 = 0xfff;
    let channels: Vec<u8> = SCAN_CHANNEL_LIST.take(listed).collect();
    let flags = ACTIVATE | ALLOW_COUNTRY | SET_FIELDS | NOT_FRAGMENTED | (channels.len() as u32) << 26;
    let order = Order::default().words(&[flags, chains.transmitters.into(), chains.receivers.into()]);
    let order = order.words(&[ALL_RATES | ALL_RATES << 16, 0, 0]);
    let order = order.bytes(&[ACTIVE_MS, PASSIVE_MS, FRAGMENTED_MS, EXTENDED_MS]);
    let order = order.bytes(&own).byte(SCAN_STATION).byte(0).bytes(&channels);
    order.zeros(listed - channels.len()).done()
}

const ACTIVE_MS: u8 = 10;
const PASSIVE_MS: u8 = 100;
const FRAGMENTED_MS: u8 = 44;
const EXTENDED_MS: u8 = 90;
const PROBE_BYTES: usize = 512;

fn probe(own: Station) -> (Vec<u8>, usize) {
    const HEADER: [u8; 4] = [0x40, 0, 0, 0];
    const EVERYONE: Station = [0xff; 6];
    let order = Order::default().bytes(&HEADER).bytes(&EVERYONE).bytes(&own);
    let order = order.bytes(&EVERYONE).zeros(2).bytes(&[0, 0]);
    let fixed = order.0.len();
    let order = order.bytes(&[1, 8, 0x82, 0x84, 0x8b, 0x96, 0x0c, 0x12, 0x18, 0x24]);
    let order = order.bytes(&[50, 4, 0x30, 0x48, 0x60, 0x6c]).bytes(&[3, 1, 0]);
    (order.done(), fixed)
}

pub fn scan(own: Station, channel: u8, is_active: bool, listed: usize) -> Vec<u8> {
    const HIGH: u32 = 2;
    const PASS_ALL: u16 = 1 << 2;
    const PASSIVE: u16 = 1 << 3;
    const TELL_ROUND: u16 = 1 << 5;
    const ADAPTIVE: u16 = 1 << 13;
    const USUAL_NETWORKS: u8 = 2;
    const BUSY_NETWORKS: u8 = 10;
    const BUDGET_MS: u16 = 100;
    const CHANNEL_BYTES: usize = 8;
    const NAMES_BYTES: usize = 20 * 34;
    let passive = if is_active { 0 } else { PASSIVE };
    let order = Order::default().words(&[0, 0, HIGH]);
    let order = order.half(PASS_ALL | TELL_ROUND | ADAPTIVE | passive).zeros(2);
    let order = order.bytes(&[ACTIVE_MS, PASSIVE_MS, FRAGMENTED_MS, USUAL_NETWORKS, BUSY_NETWORKS, 0]);
    let order = order.half(BUDGET_MS).zeros(16).word(HIGH).bytes(&[0, 1, 0, 0]);
    let order = order.word(0).bytes(&[channel, 1, 0, 0]);
    let order = order.zeros(listed.saturating_sub(1) * CHANNEL_BYTES);
    let (probe, fixed) = probe(own);
    let whole = probe.len();
    let order = order.bytes(&[0, 0, 1, 0]).zeros(8);
    let mut order = order;
    for (from, to) in [(0, fixed), (fixed, whole), (whole, whole), (whole, whole)] {
        order = order.half(from as u16).half((to - from) as u16);
    }
    order.bytes(&probe).zeros(PROBE_BYTES - whole + NAMES_BYTES).done()
}

pub const SCRATCH_AT: usize = 8;

pub struct Outgoing {
    pub length: usize,
    pub scratch: u64,
    pub is_group: bool,
    pub is_data: bool,
    pub is_padded: bool,
    pub patience: u16,
    pub antenna: u32,
}

pub fn transmit(frame: &Outgoing) -> Vec<u8> {
    const WANTS_ANSWER: u32 = 1 << 3;
    const STATION_RATES: u32 = 1 << 4;
    const IGNORE_BLUETOOTH: u32 = 1 << 12;
    const NUMBER_FRAMES: u32 = 1 << 13;
    const PADDED: u32 = 1 << 20;
    const OFFLOAD_PADDED: u16 = 1 << 13;
    const FOREVER: u32 = 0xffff_ffff;
    const REQUEST_TRIES: u8 = 3;
    const DATA_TRIES: u8 = 7;
    const OTHER_TRIES: u8 = 3;
    let flag = |is_set: bool, flag: u32| if is_set { flag } else { 0 };
    let uses_rates = frame.is_data && !frame.is_group;
    let flags = IGNORE_BLUETOOTH
        | NUMBER_FRAMES
        | flag(!frame.is_group, WANTS_ANSWER)
        | flag(uses_rates, STATION_RATES)
        | flag(frame.is_padded, PADDED);
    let order = Order::default().half(frame.length as u16);
    let order = order.half(if frame.is_padded { OFFLOAD_PADDED } else { 0 });
    let order = order.word(flags).zeros(4);
    let order = order.word(if uses_rates { 0 } else { SLOWEST | frame.antenna });
    let order = order.bytes(&[OWN_STATION, 0, 0, 0]).zeros(20).word(FOREVER);
    let order = order.word(frame.scratch as u32).byte((frame.scratch >> 32) as u8 & 0xf);
    let order = order.byte(REQUEST_TRIES);
    let order = order.byte(if uses_rates { DATA_TRIES } else { OTHER_TRIES });
    let order = order.byte(if frame.is_data { PLAIN_STREAM } else { MANAGEMENT_STREAM });
    order.half(frame.patience).zeros(2).done()
}

const SLOW: u32 = 1 << 9;
const SLOWEST: u32 = 10 | SLOW;
pub const LADDER: [u32; 10] = [3, 1, 11, 9, 7, 5, 110 | SLOW, 55 | SLOW, 20 | SLOW, SLOWEST];

pub fn rates(first: usize, antenna: u32) -> Vec<u8> {
    const TRIES: usize = 16;
    const LONGEST_BURST_US: u16 = 4000;
    let chosen = LADDER.get(first..).unwrap_or(&[SLOWEST]);
    let doubled = chosen.iter().take(1).chain(chosen);
    let chain = doubled.chain(core::iter::repeat(&SLOWEST)).take(TRIES);
    let order = Order::default().zeros(6).bytes(&[1, 3]).zeros(4);
    let order = order.half(LONGEST_BURST_US).bytes(&[3, 0x3f]).zeros(4);
    chain
        .fold(order, |order, rate| order.word(rate | antenna))
        .zeros(4)
        .done()
}
