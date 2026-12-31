use alloc::vec;
use alloc::vec::Vec;

use hxwlan::rsn::Security;
use hxwlan::{Failure, PairwiseMaster, Radio, State, pairwise_master};

use crate::{Card, ETHERNET_MTU, Station};

const SEARCH_EVERY: u64 = 15_000;
const KNOWN_MAX: usize = 64;

pub trait Antenna {
    fn name(&self) -> &'static str;
    fn station(&self) -> Station;
    fn tune(&mut self, channel: u8);
    fn follow(&mut self, network: Option<Station>);
    fn can_transmit(&mut self) -> bool;
    fn transmit(&mut self, frame: &[u8]) -> bool;
    fn receive(&mut self) -> Option<(Vec<u8>, i8)>;
    fn acknowledge(&mut self);
}

pub(crate) fn header_bytes(control: &[u8; 2]) -> usize {
    const DATA: u8 = 2;
    const SERVICE: u8 = 0x80;
    const RELAYED: u8 = 3;
    let is_data = control[0] >> 2 & 3 == DATA;
    let relay = if control[1] & RELAYED == RELAYED { 6 } else { 0 };
    let service = if control[0] & SERVICE != 0 { 2 } else { 0 };
    match is_data {
        true => 24 + relay + service,
        false => 24,
    }
}

pub(crate) fn padding(header: usize) -> usize {
    header.next_multiple_of(4) - header
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Seen {
    pub name: Vec<u8>,
    pub quality: u8,
    pub security: Security,
    pub channel: u8,
    pub is_current: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Known {
    pub name: Vec<u8>,
    pub master: Option<PairwiseMaster>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Condition {
    pub state: State,
    pub failure: Option<Failure>,
    pub name: Vec<u8>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BadPassphrase;

pub trait Wireless {
    fn scan(&mut self);
    fn networks(&self) -> Vec<Seen>;
    fn join(&mut self, name: &[u8], passphrase: &[u8]) -> Result<(), BadPassphrase>;
    fn leave(&mut self);
    fn resume(&mut self);
    fn condition(&self) -> Condition;
    fn known(&self) -> &[Known];
    fn remember(&mut self, known: Known);
    fn forget(&mut self, name: &[u8]) -> bool;
    fn tick(&mut self, now: u64) -> Option<u64>;
    fn take_change(&mut self) -> bool;
}

struct Air<A> {
    antenna: A,
    random: fn(&mut [u8]),
}

impl<A: Antenna> Radio for Air<A> {
    fn address(&self) -> Station {
        self.antenna.station()
    }

    fn tune(&mut self, channel: u8) {
        self.antenna.tune(channel);
    }

    fn follow(&mut self, network: Option<Station>) {
        self.antenna.follow(network);
    }

    fn transmit(&mut self, frame: &[u8]) -> bool {
        self.antenna.transmit(frame)
    }

    fn random(&mut self, out: &mut [u8]) {
        (self.random)(out);
    }
}

pub struct WirelessCard<A> {
    air: Air<A>,
    station: hxwlan::Station,
    now: u64,
    next_search: u64,
    outgoing: Vec<u8>,
    known: Vec<Known>,
    refused: Vec<Vec<u8>>,
    wanted: Option<Known>,
    is_paused: bool,
    noticed: Option<Condition>,
    has_changed: bool,
}

impl<A: Antenna> WirelessCard<A> {
    pub fn new(antenna: A, random: fn(&mut [u8])) -> Self {
        Self {
            air: Air { antenna, random },
            station: hxwlan::Station::new(),
            now: 0,
            next_search: 0,
            outgoing: vec![0; ETHERNET_MTU],
            known: Vec::new(),
            refused: Vec::new(),
            wanted: None,
            is_paused: true,
            noticed: None,
            has_changed: false,
        }
    }

    fn start_joining(&mut self, target: Known) {
        self.station.join(&target.name, target.master, self.now, &mut self.air);
        self.wanted = Some(target);
    }

    fn follow_station(&mut self) {
        let condition = self.condition();
        if self.noticed.as_ref() == Some(&condition) {
            return;
        }
        if condition.state == State::Connected
            && let Some(wanted) = self.wanted.clone()
        {
            self.remember(wanted);
        }
        if condition.state == State::Idle && !self.station.has_target() {
            self.refused.extend(self.wanted.take().map(|wanted| wanted.name));
        }
        self.noticed = Some(condition);
        self.has_changed = true;
    }

    fn best_known(&self) -> Option<Known> {
        let is_usable = |name: &[u8]| !self.refused.iter().any(|refused| refused == name);
        self.station.networks().into_iter().find_map(|network| {
            let known = self.known.iter().find(|known| known.name == network.name)?;
            let is_same_kind = known.master.is_some() == (network.security != Security::Open);
            (is_same_kind && is_usable(&known.name)).then(|| known.clone())
        })
    }

    fn search(&mut self) {
        if let Some(known) = self.best_known() {
            self.start_joining(known);
        } else if self.now >= self.next_search {
            self.next_search = self.now + SEARCH_EVERY;
            self.station.scan(self.now, &mut self.air);
        }
    }

    fn is_searching(&self) -> bool {
        let is_free = self.station.state() == State::Idle && !self.station.has_target();
        is_free && !self.is_paused && !self.known.is_empty()
    }
}

impl<A: Antenna> Card for WirelessCard<A> {
    fn name(&self) -> &'static str {
        self.air.antenna.name()
    }

    fn station(&self) -> Station {
        self.air.antenna.station()
    }

    fn carrier(&self) -> bool {
        self.station.is_connected()
    }

    fn acknowledge(&mut self) {
        self.air.antenna.acknowledge();
    }

    fn take_frame(&mut self) -> Option<Vec<u8>> {
        while let Some((frame, signal)) = self.air.antenna.receive() {
            self.station.receive(&frame, signal, self.now, &mut self.air);
        }
        self.follow_station();
        self.station.take_ethernet()
    }

    fn outgoing(&mut self) -> Option<&mut [u8]> {
        self.air.antenna.can_transmit().then_some(&mut self.outgoing[..])
    }

    fn submit(&mut self, length: usize) {
        let frame = &self.outgoing[..length.min(ETHERNET_MTU)];
        self.station.send_ethernet(frame, &mut self.air);
    }

    fn wireless(&mut self) -> Option<&mut dyn Wireless> {
        Some(self)
    }

    fn wireless_ref(&self) -> Option<&dyn Wireless> {
        Some(self)
    }
}

impl<A: Antenna> Wireless for WirelessCard<A> {
    fn scan(&mut self) {
        self.station.scan(self.now, &mut self.air);
        self.follow_station();
    }

    fn networks(&self) -> Vec<Seen> {
        let current = self.station.current().map(|network| network.address);
        let seen = |network: &hxwlan::Network| Seen {
            name: network.name.clone(),
            quality: network.quality(),
            security: network.security,
            channel: network.channel,
            is_current: current == Some(network.address),
        };
        self.station.networks().into_iter().map(seen).collect()
    }

    fn join(&mut self, name: &[u8], passphrase: &[u8]) -> Result<(), BadPassphrase> {
        let known = self.known.iter().find(|known| known.name == name);
        let master = match (passphrase, known) {
            ([], known) => known.and_then(|known| known.master),
            _ => Some(pairwise_master(passphrase, name).ok_or(BadPassphrase)?),
        };
        self.is_paused = false;
        self.refused.retain(|refused| refused != name);
        self.start_joining(Known {
            name: name.to_vec(),
            master,
        });
        self.follow_station();
        Ok(())
    }

    fn leave(&mut self) {
        self.is_paused = true;
        self.wanted = None;
        self.station.leave(&mut self.air);
        self.follow_station();
    }

    fn resume(&mut self) {
        self.is_paused = false;
        self.next_search = self.now;
    }

    fn condition(&self) -> Condition {
        let current = self.station.current().map(|network| network.name.clone());
        let wanted = self.wanted.as_ref().map(|wanted| wanted.name.clone());
        Condition {
            state: self.station.state(),
            failure: self.station.failure(),
            name: current.or(wanted).unwrap_or_default(),
        }
    }

    fn known(&self) -> &[Known] {
        &self.known
    }

    fn remember(&mut self, known: Known) {
        self.forget(&known.name);
        if self.known.len() == KNOWN_MAX {
            self.known.remove(0);
        }
        self.known.push(known);
        self.has_changed = true;
    }

    fn forget(&mut self, name: &[u8]) -> bool {
        let before = self.known.len();
        self.known.retain(|known| known.name != name);
        self.refused.retain(|refused| refused != name);
        let was_known = self.known.len() != before;
        self.has_changed |= was_known;
        was_known
    }

    fn tick(&mut self, now: u64) -> Option<u64> {
        self.now = now;
        self.station.tick(now, &mut self.air);
        if self.is_searching() {
            self.search();
        }
        self.follow_station();
        match self.is_searching() {
            true => Some(self.next_search),
            false => self.station.next_deadline(),
        }
    }

    fn take_change(&mut self) -> bool {
        core::mem::take(&mut self.has_changed)
    }
}
