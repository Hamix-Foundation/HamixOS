use alloc::vec::Vec;

use crate::codec::Port;
use crate::{Error, Link};

const NODES: u8 = 0x04;
const CAPABILITIES: u8 = 0x09;
const PIN_CAPABILITIES: u8 = 0x0c;
const INPUT_AMPLIFIER: u8 = 0x0d;
const CONNECTIONS: u8 = 0x0e;
const OUTPUT_AMPLIFIER: u8 = 0x12;
const GET_CONNECTIONS: u16 = 0xf02;
const GET_CONFIGURATION: u16 = 0xf1c;

const HAS_INPUT_AMPLIFIER: u32 = 1 << 1;
const HAS_OUTPUT_AMPLIFIER: u32 = 1 << 2;
const OWN_AMPLIFIER: u32 = 1 << 3;
const HAS_CONNECTIONS: u32 = 1 << 8;
const IS_DIGITAL: u32 = 1 << 9;
const HAS_POWER: u32 = 1 << 10;
const LONG_LIST: u32 = 1 << 7;
const LONG_RANGE: u32 = 1 << 15;
const SHORT_RANGE: u32 = 1 << 7;
const MOST_CONNECTIONS: usize = 64;

const PIN_DETECTS: u32 = 1 << 2;
const PIN_HEADPHONES: u32 = 1 << 3;
const PIN_OUTPUT: u32 = 1 << 4;
const PIN_EAPD: u32 = 1 << 16;

const NOT_CONNECTED: u32 = 1;
const NO_DETECTION: u32 = 1 << 8;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Converter,
    Mixer,
    Selector,
    Pin,
    Other,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Use {
    LineOut,
    Speaker,
    Headphones,
}

#[derive(Clone, Copy, Debug)]
pub struct Pin {
    pub purpose: Option<Use>,
    pub has_eapd: bool,
    pub drives_headphones: bool,
    pub detects: bool,
}

#[derive(Debug)]
pub struct Widget {
    pub node: u8,
    pub kind: Kind,
    pub is_digital: bool,
    pub has_power: bool,
    pub output_gain: Option<u8>,
    pub input_gain: Option<u8>,
    pub connections: Vec<u8>,
    pub pin: Option<Pin>,
}

pub fn children<L: Link>(port: &mut Port<L>, node: u8) -> Result<core::ops::Range<u8>, Error> {
    let answer = port.parameter(node, NODES)?;
    let first = (answer >> 16) as u8;
    Ok(first..first.saturating_add(answer as u8))
}

fn unity_gain(amplifier: u32) -> u8 {
    let steps = (amplifier >> 8) as u8 & 0x7f;
    (amplifier as u8 & 0x7f).min(steps)
}

fn connections<L: Link>(port: &mut Port<L>, node: u8) -> Result<Vec<u8>, Error> {
    let length = port.parameter(node, CONNECTIONS)?;
    let count = (length & 0x7f) as usize;
    let (per_answer, bits, range) = match length & LONG_LIST {
        0 => (4, 8, SHORT_RANGE),
        _ => (2, 16, LONG_RANGE),
    };
    let mut found: Vec<u8> = Vec::new();
    for first in (0..count).step_by(per_answer) {
        let answer = port.ask(node, GET_CONNECTIONS, first as u8)?;
        for index in 0..per_answer.min(count - first) {
            let entry = answer >> (index * bits) & (range << 1).wrapping_sub(1);
            let node = (entry & !range) as u8;
            match found.last() {
                Some(&last) if entry & range != 0 => found.extend(last.saturating_add(1)..=node),
                _ => found.push(node),
            }
        }
        if found.len() > MOST_CONNECTIONS {
            found.truncate(MOST_CONNECTIONS);
            break;
        }
    }
    Ok(found)
}

fn pin<L: Link>(port: &mut Port<L>, node: u8) -> Result<Pin, Error> {
    let abilities = port.parameter(node, PIN_CAPABILITIES)?;
    let configuration = port.ask(node, GET_CONFIGURATION, 0)?;
    let is_wired = configuration >> 30 != NOT_CONNECTED && abilities & PIN_OUTPUT != 0;
    let purpose = match configuration >> 20 & 0xf {
        0 => Some(Use::LineOut),
        1 => Some(Use::Speaker),
        2 => Some(Use::Headphones),
        _ => None,
    };
    Ok(Pin {
        purpose: purpose.filter(|_| is_wired),
        has_eapd: abilities & PIN_EAPD != 0,
        drives_headphones: abilities & PIN_HEADPHONES != 0,
        detects: abilities & PIN_DETECTS != 0 && configuration & NO_DETECTION == 0,
    })
}

impl Widget {
    pub fn read<L: Link>(port: &mut Port<L>, group: u8, node: u8) -> Result<Self, Error> {
        let abilities = port.parameter(node, CAPABILITIES)?;
        let kind = match abilities >> 20 & 0xf {
            0 => Kind::Converter,
            2 => Kind::Mixer,
            3 => Kind::Selector,
            4 => Kind::Pin,
            _ => Kind::Other,
        };
        let owner = if abilities & OWN_AMPLIFIER != 0 { node } else { group };
        let mut gain = |has: u32, parameter: u8| match abilities & has {
            0 => Ok(None),
            _ => port.parameter(owner, parameter).map(|answer| Some(unity_gain(answer))),
        };
        let output_gain = gain(HAS_OUTPUT_AMPLIFIER, OUTPUT_AMPLIFIER)?;
        let input_gain = gain(HAS_INPUT_AMPLIFIER, INPUT_AMPLIFIER)?;
        Ok(Self {
            node,
            kind,
            is_digital: abilities & IS_DIGITAL != 0,
            has_power: abilities & HAS_POWER != 0,
            output_gain,
            input_gain,
            connections: match abilities & HAS_CONNECTIONS {
                0 => Vec::new(),
                _ => connections(port, node)?,
            },
            pin: match kind {
                Kind::Pin => Some(pin(port, node)?),
                _ => None,
            },
        })
    }
}
