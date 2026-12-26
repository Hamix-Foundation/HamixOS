use alloc::collections::VecDeque;
use alloc::vec::Vec;

use crate::ccmp::{Key, index_of};
use crate::frame::{
    ASSOCIATION_REQUEST, ASSOCIATION_RESPONSE, AUTHENTICATION, BEACON, DATA, DEAUTHENTICATION, DISASSOCIATION,
    ELEMENT_CHANNEL, ELEMENT_MORE_RATES, ELEMENT_NAME, ELEMENT_RATES, ELEMENT_RSN, ETHERTYPE_EAPOL, FROM_NETWORK,
    Frame, LINK_HEADER, MANAGEMENT, PROBE_REQUEST, PROBE_RESPONSE, PROTECTED, Route, TO_NETWORK, begin, element,
    find_element, is_group,
};
use crate::keys::{Group, Reaction, Supplicant};
use crate::rsn::{self, Security};
use crate::{Address, BROADCAST, LONGEST_NAME, PairwiseMaster};

const SCAN_DWELL: u64 = 110;
const ANSWER_TIME: u64 = 400;
const HANDSHAKE_TIME: u64 = 4000;
const BEACON_LOSS: u64 = 10_000;
const FORGET_AFTER: u64 = 60_000;
const RETRY_AFTER: u64 = 5_000;
const ATTEMPTS: u8 = 3;
const NETWORKS_MAX: usize = 128;
const RECEIVED_MAX: usize = 256;
const LAST_ACTIVE_CHANNEL: u8 = 11;
const CHANNELS: core::ops::RangeInclusive<u8> = 1..=13;
const BEACON_FIXED: usize = 12;
const CAPABILITY_AT: usize = 10;
const CAPABILITY_NETWORK: u16 = 1;
const CAPABILITY_PRIVATE: u16 = 1 << 4;
const CAPABILITY_SHORT_PREAMBLE: u16 = 1 << 5;
const CAPABILITY_SHORT_SLOT: u16 = 1 << 10;
const LISTEN_INTERVAL: u16 = 10;
const REASON_LEAVING: u16 = 3;
const OPEN_AUTHENTICATION: u16 = 0;
const AUTHENTICATION_ANSWER: u16 = 2;
const RATES: [u8; 8] = [0x82, 0x84, 0x8b, 0x96, 0x0c, 0x12, 0x18, 0x24];
const MORE_RATES: [u8; 4] = [0x30, 0x48, 0x60, 0x6c];
const ETHERNET_HEADER: usize = 14;
const SEQUENCE_MASK: u16 = 0xfff;
const WEAKEST: i32 = -95;
const SIGNAL_RANGE: i32 = 60;

pub trait Radio {
    fn address(&self) -> Address;
    fn tune(&mut self, channel: u8);
    fn follow(&mut self, network: Option<Address>);
    fn transmit(&mut self, frame: &[u8]) -> bool;
    fn random(&mut self, out: &mut [u8]);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Idle,
    Scanning,
    Authenticating,
    Associating,
    Handshake,
    Connected,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Failure {
    NotFound,
    NeedsPassphrase,
    Unsupported,
    Refused(u16),
    NoAnswer,
    WrongPassphrase,
}

#[derive(Clone, Debug)]
pub struct Network {
    pub name: Vec<u8>,
    pub address: Address,
    pub channel: u8,
    pub signal: i8,
    pub security: Security,
    advertised: Vec<u8>,
    seen: u64,
}

impl Network {
    pub fn quality(&self) -> u8 {
        ((i32::from(self.signal) - WEAKEST) * 100 / SIGNAL_RANGE).clamp(0, 100) as u8
    }
}

struct Target {
    name: Vec<u8>,
    master: Option<PairwiseMaster>,
}

struct Link {
    network: Network,
    supplicant: Option<Supplicant>,
    pairwise: Option<Key>,
    group: Option<Key>,
    heard: u64,
}

pub struct Station {
    state: State,
    networks: Vec<Network>,
    target: Option<Target>,
    link: Option<Link>,
    channel: u8,
    deadline: u64,
    attempts: u8,
    sequence: u16,
    failure: Option<Failure>,
    received: VecDeque<Vec<u8>>,
}

impl Default for Station {
    fn default() -> Self {
        Self::new()
    }
}

fn network_of(frame: &Frame, signal: i8, tuned: u8, now: u64) -> Option<Network> {
    let capability = u16::from_le_bytes(*frame.body.get(CAPABILITY_AT..)?.first_chunk()?);
    let information = frame.body.get(BEACON_FIXED..)?;
    let name = find_element(information, ELEMENT_NAME).unwrap_or_default();
    let is_hidden = name.iter().all(|&byte| byte == 0);
    if name.len() > LONGEST_NAME || is_group(&frame.third) || capability & CAPABILITY_NETWORK == 0 {
        return None;
    }
    let channel = find_element(information, ELEMENT_CHANNEL).and_then(|body| body.first().copied());
    Some(Network {
        name: if is_hidden { Vec::new() } else { name.to_vec() },
        address: frame.third,
        channel: channel.filter(|channel| CHANNELS.contains(channel)).unwrap_or(tuned),
        signal,
        security: rsn::security(capability & CAPABILITY_PRIVATE != 0, information),
        advertised: find_element(information, ELEMENT_RSN).unwrap_or_default().to_vec(),
        seen: now,
    })
}

fn install_group(slot: &mut Option<Key>, group: &Group) {
    if !slot.as_ref().is_some_and(|key| key.is(&group.key, group.index)) {
        *slot = Some(Key::new(group.key, group.index, group.received));
    }
}

impl Station {
    pub const fn new() -> Self {
        Self {
            state: State::Idle,
            networks: Vec::new(),
            target: None,
            link: None,
            channel: 1,
            deadline: 0,
            attempts: 0,
            sequence: 0,
            failure: None,
            received: VecDeque::new(),
        }
    }

    pub const fn state(&self) -> State {
        self.state
    }

    pub const fn failure(&self) -> Option<Failure> {
        self.failure
    }

    pub const fn has_target(&self) -> bool {
        self.target.is_some()
    }

    pub fn is_connected(&self) -> bool {
        self.state == State::Connected
    }

    pub fn current(&self) -> Option<&Network> {
        self.link
            .as_ref()
            .filter(|_| self.is_connected())
            .map(|link| &link.network)
    }

    pub fn networks(&self) -> Vec<&Network> {
        let mut best: Vec<&Network> = Vec::new();
        for network in self.networks.iter().filter(|network| !network.name.is_empty()) {
            match best.iter_mut().find(|known| known.name == network.name) {
                Some(known) if known.signal < network.signal => *known = network,
                Some(_) => {}
                None => best.push(network),
            }
        }
        best.sort_by_key(|network| core::cmp::Reverse(network.signal));
        best
    }

    pub fn next_deadline(&self) -> Option<u64> {
        match self.state {
            State::Idle => self.target.as_ref().map(|_| self.deadline),
            State::Connected => self.link.as_ref().map(|link| link.heard + BEACON_LOSS + 1),
            _ => Some(self.deadline),
        }
    }

    fn next_sequence(&mut self) -> u16 {
        self.sequence = (self.sequence + 1) & SEQUENCE_MASK;
        self.sequence
    }

    pub fn scan(&mut self, now: u64, radio: &mut impl Radio) -> bool {
        let is_free = self.state == State::Idle;
        if is_free {
            self.networks
                .retain(|network| now.saturating_sub(network.seen) < FORGET_AFTER);
            self.state = State::Scanning;
            self.listen_on(*CHANNELS.start(), now, radio);
        }
        is_free || self.state == State::Scanning
    }

    fn listen_on(&mut self, channel: u8, now: u64, radio: &mut impl Radio) {
        self.channel = channel;
        self.deadline = now + SCAN_DWELL;
        radio.follow(None);
        radio.tune(channel);
        if channel > LAST_ACTIVE_CHANNEL {
            return;
        }
        let route = Route {
            to: BROADCAST,
            from: radio.address(),
            third: BROADCAST,
        };
        let mut probe = begin(MANAGEMENT, PROBE_REQUEST, 0, &route, self.next_sequence());
        let wanted = self.target.as_ref().map_or(&[][..], |target| &target.name);
        element(&mut probe, ELEMENT_NAME, wanted);
        element(&mut probe, ELEMENT_RATES, &RATES);
        element(&mut probe, ELEMENT_MORE_RATES, &MORE_RATES);
        radio.transmit(&probe);
    }

    pub fn join(&mut self, name: &[u8], master: Option<PairwiseMaster>, now: u64, radio: &mut impl Radio) {
        self.leave(radio);
        self.failure = None;
        self.target = Some(Target {
            name: name.to_vec(),
            master,
        });
        self.scan(now, radio);
    }

    pub fn leave(&mut self, radio: &mut impl Radio) {
        if matches!(self.state, State::Associating | State::Handshake | State::Connected)
            && let Some(address) = self.link.as_ref().map(|link| link.network.address)
        {
            let mut goodbye = self.manage(DEAUTHENTICATION, address, radio);
            goodbye.extend_from_slice(&REASON_LEAVING.to_le_bytes());
            radio.transmit(&goodbye);
        }
        self.target = None;
        self.drop_link(radio);
    }

    fn drop_link(&mut self, radio: &mut impl Radio) {
        self.link = None;
        self.received.clear();
        self.state = State::Idle;
        radio.follow(None);
    }

    fn manage(&mut self, subtype: u8, network: Address, radio: &impl Radio) -> Vec<u8> {
        let route = Route {
            to: network,
            from: radio.address(),
            third: network,
        };
        begin(MANAGEMENT, subtype, 0, &route, self.next_sequence())
    }

    fn fail(&mut self, failure: Failure, now: u64, radio: &mut impl Radio) {
        self.drop_link(radio);
        self.failure = Some(failure);
        self.attempts += 1;
        let is_hopeless = matches!(failure, Failure::NeedsPassphrase | Failure::Unsupported);
        let is_wrong = failure == Failure::WrongPassphrase && self.attempts >= ATTEMPTS;
        match is_hopeless || is_wrong {
            true => {
                self.target = None;
                self.attempts = 0;
            }
            false if self.attempts < ATTEMPTS => self.deadline = now,
            false => {
                self.attempts = 0;
                self.deadline = now + RETRY_AFTER;
            }
        }
    }

    fn approach(&mut self, now: u64, radio: &mut impl Radio) {
        let Some(target) = &self.target else {
            return;
        };
        let candidates = self.networks.iter().filter(|network| network.name == target.name);
        let wanted = if target.master.is_some() {
            Security::Wpa2
        } else {
            Security::Open
        };
        let best = candidates.max_by_key(|network| (network.security == wanted, network.signal));
        let Some(network) = best.cloned() else {
            return self.fail(Failure::NotFound, now, radio);
        };
        let supplicant = match (network.security, target.master) {
            (Security::Open, None) => None,
            (Security::Wpa2, Some(master)) => Some(Supplicant::new(
                master,
                radio.address(),
                network.address,
                &network.advertised,
            )),
            (Security::Wpa2 | Security::Wpa3, None) => return self.fail(Failure::NeedsPassphrase, now, radio),
            _ => return self.fail(Failure::Unsupported, now, radio),
        };
        radio.tune(network.channel);
        radio.follow(Some(network.address));
        let mut request = self.manage(AUTHENTICATION, network.address, radio);
        for word in [OPEN_AUTHENTICATION, 1, 0] {
            request.extend_from_slice(&word.to_le_bytes());
        }
        self.link = Some(Link {
            network,
            supplicant,
            pairwise: None,
            group: None,
            heard: now,
        });
        self.await_answer(State::Authenticating, ANSWER_TIME, now);
        radio.transmit(&request);
    }

    fn await_answer(&mut self, state: State, time: u64, now: u64) {
        self.state = state;
        self.deadline = now + time;
    }

    fn associate(&mut self, now: u64, radio: &mut impl Radio) {
        let Some(network) = self.link.as_ref().map(|link| link.network.clone()) else {
            return;
        };
        let is_secured = network.security != Security::Open;
        let privacy = if is_secured { CAPABILITY_PRIVATE } else { 0 };
        let capability = CAPABILITY_NETWORK | CAPABILITY_SHORT_PREAMBLE | CAPABILITY_SHORT_SLOT | privacy;
        let mut request = self.manage(ASSOCIATION_REQUEST, network.address, radio);
        request.extend_from_slice(&capability.to_le_bytes());
        request.extend_from_slice(&LISTEN_INTERVAL.to_le_bytes());
        element(&mut request, ELEMENT_NAME, &network.name);
        element(&mut request, ELEMENT_RATES, &RATES);
        element(&mut request, ELEMENT_MORE_RATES, &MORE_RATES);
        if is_secured {
            request.extend_from_slice(&rsn::OWN);
        }
        self.await_answer(State::Associating, ANSWER_TIME, now);
        radio.transmit(&request);
    }

    fn connected(&mut self) {
        self.state = State::Connected;
        self.attempts = 0;
        self.failure = None;
    }

    pub fn tick(&mut self, now: u64, radio: &mut impl Radio) {
        if self.next_deadline().is_none_or(|deadline| now < deadline) {
            return;
        }
        match self.state {
            State::Idle => {
                self.scan(now, radio);
            }
            State::Scanning if self.channel < *CHANNELS.end() => self.listen_on(self.channel + 1, now, radio),
            State::Scanning => {
                self.state = State::Idle;
                self.approach(now, radio);
            }
            State::Authenticating | State::Associating => self.fail(Failure::NoAnswer, now, radio),
            State::Handshake => self.fail(Failure::WrongPassphrase, now, radio),
            State::Connected => self.fail(Failure::NotFound, now, radio),
        }
    }

    pub fn receive(&mut self, bytes: &[u8], signal: i8, now: u64, radio: &mut impl Radio) {
        let Some(frame) = Frame::parse(bytes) else {
            return;
        };
        match (frame.kind, frame.subtype) {
            (MANAGEMENT, BEACON | PROBE_RESPONSE) => self.notice(&frame, signal, now),
            (MANAGEMENT, subtype) if self.is_from_network(&frame) && frame.to == radio.address() => {
                self.managed(subtype, frame.body, now, radio);
            }
            (DATA, _) if frame.carries_data() && self.is_for_us(&frame, radio.address()) => {
                self.accept(&frame, now, radio);
            }
            _ => {}
        }
    }

    fn is_for_us(&self, frame: &Frame, own: Address) -> bool {
        let is_addressed = frame.to == own || is_group(&frame.to);
        is_addressed && frame.flags & FROM_NETWORK != 0 && self.is_from_network(frame)
    }

    fn is_from_network(&self, frame: &Frame) -> bool {
        self.link
            .as_ref()
            .is_some_and(|link| link.network.address == frame.from)
    }

    fn notice(&mut self, frame: &Frame, signal: i8, now: u64) {
        let Some(mut found) = network_of(frame, signal, self.channel, now) else {
            return;
        };
        if let Some(link) = self.link.as_mut().filter(|link| link.network.address == found.address) {
            link.heard = now;
            link.network.signal = signal;
        }
        let has_room = self.networks.len() < NETWORKS_MAX;
        match self.networks.iter_mut().find(|known| known.address == found.address) {
            Some(known) => {
                if found.name.is_empty() {
                    found.name = core::mem::take(&mut known.name);
                }
                *known = found;
            }
            None if has_room => self.networks.push(found),
            None => {}
        }
    }

    fn managed(&mut self, subtype: u8, body: &[u8], now: u64, radio: &mut impl Radio) {
        let word = |at: usize| {
            let bytes = body.get(at..).and_then(<[u8]>::first_chunk);
            bytes.map(|bytes| u16::from_le_bytes(*bytes))
        };
        match (subtype, self.state) {
            (AUTHENTICATION, State::Authenticating) if word(2) == Some(AUTHENTICATION_ANSWER) => match word(4) {
                Some(0) => self.associate(now, radio),
                Some(status) => self.fail(Failure::Refused(status), now, radio),
                None => {}
            },
            (ASSOCIATION_RESPONSE, State::Associating) => match word(2) {
                Some(0) if self.link.as_ref().is_some_and(|link| link.supplicant.is_some()) => {
                    self.await_answer(State::Handshake, HANDSHAKE_TIME, now);
                }
                Some(0) => self.connected(),
                Some(status) => self.fail(Failure::Refused(status), now, radio),
                None => {}
            },
            (DEAUTHENTICATION | DISASSOCIATION, State::Handshake) => self.fail(Failure::WrongPassphrase, now, radio),
            (DEAUTHENTICATION | DISASSOCIATION, _) => {
                let status = word(0).unwrap_or_default();
                self.fail(Failure::Refused(status), now, radio);
            }
            _ => {}
        }
    }

    fn accept(&mut self, frame: &Frame, now: u64, radio: &mut impl Radio) {
        let Some(link) = &mut self.link else {
            return;
        };
        let key = match is_group(&frame.to) {
            true => &mut link.group,
            false => &mut link.pairwise,
        };
        let opened;
        let payload = match (frame.is_protected(), key) {
            (true, Some(key)) if index_of(frame.body) == Some(key.index()) => {
                match key.open(frame.header, frame.body) {
                    Some(plain) => opened = plain,
                    None => return,
                }
                &opened[..]
            }
            (true, _) => return,
            (false, _) => frame.body,
        };
        let Some((&kind, data)) = payload
            .strip_prefix(&LINK_HEADER)
            .and_then(<[u8]>::split_first_chunk::<2>)
        else {
            return;
        };
        let is_secured = link.supplicant.is_some();
        if kind == ETHERTYPE_EAPOL {
            let is_allowed = frame.is_protected() || link.pairwise.is_none();
            if is_allowed && !is_group(&frame.to) {
                self.negotiate(data, now, radio);
            }
            return;
        }
        if self.state != State::Connected || is_secured != frame.is_protected() || self.received.len() == RECEIVED_MAX {
            return;
        }
        let mut whole = Vec::with_capacity(ETHERNET_HEADER + data.len());
        whole.extend_from_slice(&frame.to);
        whole.extend_from_slice(&frame.third);
        whole.extend_from_slice(&kind);
        whole.extend_from_slice(data);
        self.received.push_back(whole);
    }

    fn negotiate(&mut self, data: &[u8], now: u64, radio: &mut impl Radio) {
        if !matches!(self.state, State::Handshake | State::Connected) {
            return;
        }
        let supplicant = self.link.as_mut().and_then(|link| link.supplicant.as_mut());
        let reaction = supplicant.and_then(|supplicant| supplicant.receive(data, |nonce| radio.random(nonce)));
        let Some(Reaction { reply, pairwise, group }) = reaction else {
            return;
        };
        if let Some(reply) = reply {
            let to = self.link.as_ref().map_or(BROADCAST, |link| link.network.address);
            self.send(to, radio.address(), ETHERTYPE_EAPOL, &reply, radio);
        }
        let Some(link) = &mut self.link else {
            return;
        };
        if let Some(group) = group {
            install_group(&mut link.group, &group);
        }
        if let Some(key) = pairwise {
            link.pairwise = Some(Key::new(key, 0, 0));
            link.heard = now;
            self.connected();
        }
    }

    fn send(&mut self, to: Address, from: Address, kind: [u8; 2], data: &[u8], radio: &mut impl Radio) -> bool {
        let sequence = self.next_sequence();
        let Some(link) = &mut self.link else {
            return false;
        };
        let flags = TO_NETWORK | if link.pairwise.is_some() { PROTECTED } else { 0 };
        let route = Route {
            to: link.network.address,
            from,
            third: to,
        };
        let mut frame = begin(DATA, 0, flags, &route, sequence);
        let mut payload = Vec::with_capacity(LINK_HEADER.len() + kind.len() + data.len());
        payload.extend_from_slice(&LINK_HEADER);
        payload.extend_from_slice(&kind);
        payload.extend_from_slice(data);
        let sealed = match &mut link.pairwise {
            Some(key) => key.seal(frame, &payload),
            None => {
                frame.extend_from_slice(&payload);
                Some(frame)
            }
        };
        sealed.is_some_and(|frame| radio.transmit(&frame))
    }

    pub fn send_ethernet(&mut self, frame: &[u8], radio: &mut impl Radio) -> bool {
        let Some((header, data)) = frame.split_first_chunk::<ETHERNET_HEADER>() else {
            return false;
        };
        let to = core::array::from_fn(|i| header[i]);
        self.is_connected() && self.send(to, radio.address(), [header[12], header[13]], data, radio)
    }

    pub fn take_ethernet(&mut self) -> Option<Vec<u8>> {
        self.received.pop_front()
    }
}
