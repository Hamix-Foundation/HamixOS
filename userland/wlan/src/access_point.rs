use alloc::collections::VecDeque;
use alloc::vec::Vec;

use crate::aes::{Aes, KEY_BYTES};
use crate::ccmp::Key;
use crate::eapol::{ACKNOWLEDGE, Draft, ENCRYPTED, INSTALL, KeyFrame, Nonce, PAIRWISE, SECURE, SIGNED};
use crate::frame::{
    ASSOCIATION_REQUEST, ASSOCIATION_RESPONSE, AUTHENTICATION, BEACON, DATA, DEAUTHENTICATION, ELEMENT_CHANNEL,
    ELEMENT_NAME, ELEMENT_RATES, ELEMENT_VENDOR, ETHERTYPE_EAPOL, FROM_NETWORK, Frame, LINK_HEADER, MANAGEMENT,
    PROBE_REQUEST, PROBE_RESPONSE, PROTECTED, Route, begin, element, find_element, is_group,
};
use crate::keys::Pairwise;
use crate::{Address, BROADCAST, PairwiseMaster, rsn, wrap};

const CAPABILITY_NETWORK: u16 = 1;
const CAPABILITY_PRIVATE: u16 = 1 << 4;
const BEACON_INTERVAL: u16 = 100;
const RATES: [u8; 4] = [0x82, 0x84, 0x8b, 0x96];
const GROUP_INDEX: u8 = 1;
const GROUP_KEY: [u8; KEY_BYTES] = [0x5a; KEY_BYTES];
const PADDING: u8 = 0xdd;
const ETHERNET_ADDRESSES: usize = 12;
const WRONG_SIGNATURE: u16 = 15;

struct Client {
    address: Address,
    replay: u64,
    nonce: Nonce,
    keys: Option<Pairwise>,
    pairwise: Option<Key>,
}

pub struct AccessPoint {
    pub name: Vec<u8>,
    pub address: Address,
    pub channel: u8,
    master: Option<PairwiseMaster>,
    client: Option<Client>,
    group: Key,
    nonce: Nonce,
    sequence: u16,
    outgoing: VecDeque<Vec<u8>>,
    received: VecDeque<Vec<u8>>,
}

impl AccessPoint {
    pub fn new(name: &[u8], address: Address, channel: u8, master: Option<PairwiseMaster>) -> Self {
        Self {
            name: name.to_vec(),
            address,
            channel,
            master,
            client: None,
            group: Key::new(GROUP_KEY, GROUP_INDEX, 0),
            nonce: [0x3c; 32],
            sequence: 0,
            outgoing: VecDeque::new(),
            received: VecDeque::new(),
        }
    }

    pub fn is_joined(&self) -> bool {
        let is_ready = |client: &Client| self.master.is_none() || client.pairwise.is_some();
        self.client.as_ref().is_some_and(is_ready)
    }

    pub fn take_outgoing(&mut self) -> Option<Vec<u8>> {
        self.outgoing.pop_front()
    }

    pub fn take_ethernet(&mut self) -> Option<Vec<u8>> {
        self.received.pop_front()
    }

    fn begin(&mut self, kind: u8, subtype: u8, flags: u8, to: Address, third: Address) -> Vec<u8> {
        self.sequence = (self.sequence + 1) & 0xfff;
        let route = Route {
            to,
            from: self.address,
            third,
        };
        begin(kind, subtype, flags, &route, self.sequence)
    }

    fn capability(&self) -> u16 {
        let privacy = if self.master.is_some() { CAPABILITY_PRIVATE } else { 0 };
        CAPABILITY_NETWORK | privacy
    }

    fn describe(&mut self, subtype: u8, to: Address) {
        let mut frame = self.begin(MANAGEMENT, subtype, 0, to, self.address);
        frame.extend_from_slice(&[0; 8]);
        frame.extend_from_slice(&BEACON_INTERVAL.to_le_bytes());
        frame.extend_from_slice(&self.capability().to_le_bytes());
        element(&mut frame, ELEMENT_NAME, &self.name);
        element(&mut frame, ELEMENT_RATES, &RATES);
        element(&mut frame, ELEMENT_CHANNEL, &[self.channel]);
        if self.master.is_some() {
            frame.extend_from_slice(&rsn::OWN);
        }
        self.outgoing.push_back(frame);
    }

    pub fn beacon(&mut self) {
        self.describe(BEACON, BROADCAST);
    }

    pub fn hear(&mut self, bytes: &[u8]) {
        let Some(frame) = Frame::parse(bytes) else {
            return;
        };
        match (frame.kind, frame.subtype) {
            (MANAGEMENT, PROBE_REQUEST) => {
                let wanted = find_element(frame.body, ELEMENT_NAME).unwrap_or_default();
                if wanted.is_empty() || wanted == self.name {
                    self.describe(PROBE_RESPONSE, frame.from);
                }
            }
            (MANAGEMENT, AUTHENTICATION) if frame.to == self.address => {
                let mut answer = self.begin(MANAGEMENT, AUTHENTICATION, 0, frame.from, self.address);
                answer.extend_from_slice(&[0, 0, 2, 0, 0, 0]);
                self.outgoing.push_back(answer);
            }
            (MANAGEMENT, ASSOCIATION_REQUEST) if frame.to == self.address => self.associate(frame.from),
            (MANAGEMENT, DEAUTHENTICATION) if frame.to == self.address => self.client = None,
            (DATA, _) if frame.to == self.address => self.accept(&frame),
            _ => {}
        }
    }

    fn associate(&mut self, address: Address) {
        let mut answer = self.begin(MANAGEMENT, ASSOCIATION_RESPONSE, 0, address, self.address);
        answer.extend_from_slice(&self.capability().to_le_bytes());
        answer.extend_from_slice(&[0, 0, 1, 0xc0]);
        element(&mut answer, ELEMENT_RATES, &RATES);
        self.outgoing.push_back(answer);
        self.client = Some(Client {
            address,
            replay: 0,
            nonce: self.nonce,
            keys: None,
            pairwise: None,
        });
        if self.master.is_some() {
            self.propose();
        }
    }

    pub fn propose(&mut self) {
        self.nonce[0] = self.nonce[0].wrapping_add(1);
        let nonce = self.nonce;
        let Some(client) = &mut self.client else {
            return;
        };
        client.nonce = nonce;
        client.replay += 1;
        client.keys = None;
        let draft = Draft {
            flags: PAIRWISE | ACKNOWLEDGE,
            key_bytes: KEY_BYTES as u16,
            replay: client.replay,
            nonce,
            counter: 0,
            data: &[],
        };
        self.send_key(&draft.build(None));
    }

    fn group_element(&self) -> Vec<u8> {
        let mut body = [0x00, 0x0f, 0xac, 0x01, GROUP_INDEX, 0].to_vec();
        body.extend_from_slice(&GROUP_KEY);
        let mut out = Vec::new();
        element(&mut out, ELEMENT_VENDOR, &body);
        out
    }

    pub fn confirm(&mut self, advertised: &[u8]) {
        let mut data = advertised.to_vec();
        data.extend_from_slice(&self.group_element());
        self.signed(PAIRWISE | INSTALL, data);
    }

    pub fn renew_group(&mut self) {
        let data = self.group_element();
        self.signed(0, data);
    }

    fn signed(&mut self, flags: u16, mut data: Vec<u8>) {
        let counter = self.group.sent();
        let Some((client, keys)) = self.client.as_mut().and_then(|client| {
            let keys = client.keys.clone()?;
            Some((client, keys))
        }) else {
            return;
        };
        if !data.len().is_multiple_of(8) {
            data.push(PADDING);
            data.resize(data.len().next_multiple_of(8), 0);
        }
        let Some(wrapped) = wrap::wrap(&Aes::new(&keys.encryption), &data) else {
            return;
        };
        client.replay += 1;
        let draft = Draft {
            flags: flags | ACKNOWLEDGE | SIGNED | SECURE | ENCRYPTED,
            key_bytes: KEY_BYTES as u16,
            replay: client.replay,
            nonce: client.nonce,
            counter,
            data: &wrapped,
        };
        self.send_key(&draft.build(Some(&keys.confirmation)));
    }

    fn send_key(&mut self, packet: &[u8]) {
        if let Some(to) = self.client.as_ref().map(|client| client.address) {
            self.send(to, self.address, ETHERTYPE_EAPOL, packet);
        }
    }

    fn answer_key(&mut self, data: &[u8]) {
        let (Some(master), Some(client), Some(frame)) = (self.master, self.client.as_mut(), KeyFrame::parse(data))
        else {
            return;
        };
        if !frame.has(SIGNED) || frame.replay != client.replay {
            return;
        }
        if frame.data.is_empty() {
            if frame.has(PAIRWISE)
                && let Some(keys) = &client.keys
                && frame.is_signed_with(&keys.confirmation)
            {
                client.pairwise = Some(Key::new(keys.temporal, 0, 0));
            }
            return;
        }
        let own = (&self.address, &client.nonce);
        let keys = Pairwise::derive(&master, own, (&client.address, &frame.nonce));
        let is_right = frame.is_signed_with(&keys.confirmation);
        let is_same_offer = frame.data == rsn::OWN;
        let address = client.address;
        client.keys = is_right.then_some(keys);
        match is_right && is_same_offer {
            true => self.confirm(&rsn::OWN),
            false => {
                let mut goodbye = self.begin(MANAGEMENT, DEAUTHENTICATION, 0, address, self.address);
                goodbye.extend_from_slice(&WRONG_SIGNATURE.to_le_bytes());
                self.outgoing.push_back(goodbye);
                self.client = None;
            }
        }
    }

    fn accept(&mut self, frame: &Frame) {
        let Some(client) = self.client.as_mut().filter(|client| client.address == frame.from) else {
            return;
        };
        let payload = match (&mut client.pairwise, frame.is_protected()) {
            (Some(key), true) => key.open(frame.header, frame.body),
            (_, false) => Some(frame.body.to_vec()),
            _ => None,
        };
        let is_plain = !frame.is_protected() && self.master.is_some();
        let Some(payload) = payload else {
            return;
        };
        let Some(data) = payload.strip_prefix(&LINK_HEADER) else {
            return;
        };
        if let Some(key) = data.strip_prefix(&ETHERTYPE_EAPOL) {
            return self.answer_key(key);
        }
        if !is_plain {
            let mut whole = [frame.third, frame.from].concat();
            whole.extend_from_slice(data);
            self.received.push_back(whole);
        }
    }

    fn send(&mut self, to: Address, from: Address, kind: [u8; 2], data: &[u8]) {
        let is_shared = is_group(&to);
        let is_secured = match is_shared {
            true => self.master.is_some(),
            false => self.client.as_ref().is_some_and(|client| client.pairwise.is_some()),
        };
        let flags = FROM_NETWORK | if is_secured { PROTECTED } else { 0 };
        let mut frame = self.begin(DATA, 0, flags, to, from);
        let payload = [&LINK_HEADER[..], &kind, data].concat();
        let pairwise = self.client.as_mut().and_then(|client| client.pairwise.as_mut());
        let key = if is_shared { Some(&mut self.group) } else { pairwise };
        let sealed = match key.filter(|_| is_secured) {
            Some(key) => key.seal(frame, &payload),
            None => {
                frame.extend_from_slice(&payload);
                Some(frame)
            }
        };
        self.outgoing.extend(sealed);
    }

    pub fn send_ethernet(&mut self, frame: &[u8]) {
        let (Some((addresses, rest)), true) = (frame.split_first_chunk::<ETHERNET_ADDRESSES>(), self.is_joined())
        else {
            return;
        };
        if let Some((&kind, data)) = rest.split_first_chunk::<2>() {
            let to = core::array::from_fn(|i| addresses[i]);
            let from = core::array::from_fn(|i| addresses[i + 6]);
            self.send(to, from, kind, data);
        }
    }
}
