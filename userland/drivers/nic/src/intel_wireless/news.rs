use alloc::collections::VecDeque;
use alloc::vec::Vec;

use super::orders::{self, Beacon, Membership};
use super::queues::Packet;
use crate::Station;

const HEARD_MAX: usize = 256;
const CALIBRATION_GROUPS: usize = 9;
const CALIBRATION_KINDS: core::ops::RangeInclusive<u16> = 1..=5;
const CALIBRATION_WITHOUT_GROUPS: u16 = 3;
const UNUSED_KIND: u16 = 3;
const LONG_GROUP: u16 = 1;
const ALIVE_MARK: u16 = 0xcafe;
const SCHEDULER_AT: usize = 40;
const EVENT_ENDED: u32 = 1 << 1;
const FRAME_GOOD: u32 = 0b11;
const FRAME_BYTES_MIN: usize = 24;
const SIGNAL_TIME_AT: usize = 4;
const SIGNAL_STRENGTH_AT: usize = 28;
const WEAKEST: u8 = 128;
const TRANSMITTED_AT: usize = 36;
const TRANSMITTED_STATUS_BYTES: usize = 4;
const TRANSMITTED_RETRIES_AT: usize = 3;
const TRANSMITTED_GOOD: [u8; 2] = [1, 2];

const ASSOCIATED: u8 = 0x10;
const REASSOCIATED: u8 = 0x30;
const BEACON: u8 = 0x80;
const SENDER_AT: usize = 10;
const NETWORK_AT: usize = 16;
const BODY_AT: usize = 24;
const ELEMENTS_AT: usize = BODY_AT + 12;
const ELEMENT_GROUP_MAP: u8 = 5;
const IDENTIFIER_MASK: u16 = 0x3fff;

fn half(bytes: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(*bytes.get(at..)?.first_chunk()?))
}

fn word(bytes: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(*bytes.get(at..)?.first_chunk()?))
}

#[derive(Default)]
pub struct Calibration {
    parts: Vec<(u16, u16, Vec<u8>)>,
}

impl Calibration {
    fn note(&mut self, body: &[u8]) -> Option<()> {
        let kind = half(body, 0).filter(|kind| CALIBRATION_KINDS.contains(kind) && *kind != UNUSED_KIND)?;
        let data = body.get(4..)?.get(..half(body, 2)?.into())?;
        let group = match kind > CALIBRATION_WITHOUT_GROUPS {
            true => half(data, 0).filter(|&group| usize::from(group) < CALIBRATION_GROUPS)?,
            false => 0,
        };
        self.parts.retain(|(old, of, _)| (*old, *of) != (kind, group));
        self.parts.push((kind, group, data.to_vec()));
        Some(())
    }

    pub fn orders(&self) -> Vec<Vec<u8>> {
        let mut parts: Vec<_> = self.parts.iter().collect();
        parts.sort_by_key(|(kind, group, _)| (*kind, *group));
        let orders = parts.into_iter();
        orders.map(|(kind, _, data)| orders::calibration(*kind, data)).collect()
    }

    pub fn is_empty(&self) -> bool {
        self.parts.is_empty()
    }
}

pub struct Answer {
    pub index: u8,
    pub has_failed: bool,
    pub body: Vec<u8>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Transmitted {
    pub next: usize,
    pub was_hard: bool,
}

pub struct Followed {
    pub network: Station,
    beacon: Option<Beacon>,
    identifier: Option<u16>,
    pub is_settled: bool,
}

impl Followed {
    pub fn new(network: Station) -> Self {
        Self {
            network,
            beacon: None,
            identifier: None,
            is_settled: false,
        }
    }

    pub fn membership(&self) -> Option<Membership> {
        Some(Membership {
            identifier: self.identifier?,
            beacon: self.beacon?,
        })
    }

    pub fn note(&mut self, frame: &[u8], heard_at: u32) -> Option<()> {
        let is_theirs = frame.get(SENDER_AT..SENDER_AT + 6)? == self.network;
        if !is_theirs || frame.get(NETWORK_AT..NETWORK_AT + 6)? != self.network {
            return None;
        }
        match frame.first()? {
            &ASSOCIATED | &REASSOCIATED if half(frame, BODY_AT + 2)? == 0 => {
                self.identifier = Some(half(frame, BODY_AT + 4)? & IDENTIFIER_MASK);
                self.is_settled = false;
            }
            &BEACON => {
                let map = hxwlan::frame::find_element(frame.get(ELEMENTS_AT..)?, ELEMENT_GROUP_MAP)?;
                self.beacon = Some(Beacon {
                    time: u64::from_le_bytes(*frame.get(BODY_AT..)?.first_chunk()?),
                    heard_at,
                    interval: half(frame, BODY_AT + 8)?,
                    capability: half(frame, BODY_AT + 10)?,
                    group_count: *map.first()?,
                    group_period: *map.get(1)?,
                });
            }
            _ => {}
        }
        Some(())
    }
}

#[derive(Default)]
pub struct News {
    pub scheduler: Option<u32>,
    pub is_refused: bool,
    pub has_started: bool,
    pub calibration: Calibration,
    pub answer: Option<Answer>,
    pub is_scanning: bool,
    pub time_event: Option<u32>,
    pub transmitted: Vec<Transmitted>,
    pub heard: VecDeque<(Vec<u8>, i8)>,
    pub followed: Option<Followed>,
    signal: i8,
    time: u32,
}

fn strength(energy: u32) -> i8 {
    let [a, b, c, _] = energy.to_le_bytes();
    let best = [a, b, c].into_iter().filter(|&loss| loss != 0).min();
    0i8.saturating_sub_unsigned(best.unwrap_or(WEAKEST).min(WEAKEST))
}

impl News {
    pub fn restart(&mut self) {
        let calibration = core::mem::take(&mut self.calibration);
        *self = Self {
            calibration,
            ..Self::default()
        };
    }

    pub fn note(&mut self, packet: &Packet, command_queue: usize) {
        let code = match packet.code >> 8 {
            LONG_GROUP => packet.code & 0xff,
            _ => packet.code,
        };
        let body = packet.body;
        let _ = match code {
            _ if packet.is_answer && usize::from(packet.queue) == command_queue => {
                self.answer = Some(Answer {
                    index: packet.index,
                    has_failed: packet.has_failed,
                    body: body.to_vec(),
                });
                None
            }
            orders::ALIVE => self.note_alive(body),
            orders::STARTED => {
                self.has_started = true;
                None
            }
            orders::CALIBRATION_RESULT => self.calibration.note(body),
            orders::SCANNED => {
                self.is_scanning = false;
                None
            }
            orders::SIGNAL => self.note_signal(body),
            orders::FRAME => self.note_frame(body),
            orders::TRANSMIT if usize::from(packet.queue) == orders::FRAME_QUEUE => self.note_transmitted(body),
            orders::TIME_EVENT_NEWS => self.note_time_event(body),
            _ => None,
        };
    }

    fn note_alive(&mut self, body: &[u8]) -> Option<()> {
        self.is_refused = half(body, 0)? != ALIVE_MARK;
        self.scheduler = word(body, SCHEDULER_AT);
        Some(())
    }

    fn note_signal(&mut self, body: &[u8]) -> Option<()> {
        self.time = word(body, SIGNAL_TIME_AT)?;
        self.signal = strength(word(body, SIGNAL_STRENGTH_AT)?);
        Some(())
    }

    fn note_frame(&mut self, body: &[u8]) -> Option<()> {
        let length = usize::from(half(body, 0)?);
        let frame = body.get(4..)?.get(..length)?;
        let is_good = word(body, 4 + length)? & FRAME_GOOD == FRAME_GOOD;
        if !is_good || length < FRAME_BYTES_MIN {
            return None;
        }
        if let Some(followed) = &mut self.followed {
            followed.note(frame, self.time);
        }
        if self.heard.len() == HEARD_MAX {
            self.heard.pop_front();
        }
        self.heard.push_back((frame.to_vec(), self.signal));
        Some(())
    }

    fn note_transmitted(&mut self, body: &[u8]) -> Option<()> {
        let count = usize::from(*body.first()?);
        let next = word(body, TRANSMITTED_AT + count * TRANSMITTED_STATUS_BYTES)?;
        let is_good = TRANSMITTED_GOOD.contains(body.get(TRANSMITTED_AT)?);
        self.transmitted.push(Transmitted {
            next: next as usize % super::queues::ENTRIES,
            was_hard: !is_good || *body.get(TRANSMITTED_RETRIES_AT)? > 0,
        });
        Some(())
    }

    fn note_time_event(&mut self, body: &[u8]) -> Option<()> {
        let event = word(body, 8)?;
        if self.time_event == Some(event) && word(body, 16)? & EVENT_ENDED != 0 {
            self.time_event = None;
        }
        Some(())
    }
}
