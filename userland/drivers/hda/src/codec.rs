use alloc::vec::Vec;

use crate::widget::{Kind, Use, Widget, children};
use crate::{Error, Link, STREAM_FORMAT};

const ROOT: u8 = 0;
const VENDOR: u8 = 0x00;
const GROUP_KIND: u8 = 0x05;
const AUDIO_GROUP: u32 = 1;
const LONGEST_PATH: usize = 6;

const GET_PARAMETER: u16 = 0xf00;
const SELECT_INPUT: u16 = 0x701;
const SET_POWER: u16 = 0x705;
const SET_STREAM: u16 = 0x706;
const SET_PIN: u16 = 0x707;
const SET_EAPD: u16 = 0x70c;
const READ_SENSE: u16 = 0xf09;
const SET_FORMAT: u32 = 0x2;
const SET_AMPLIFIER: u32 = 0x3;

const FULL_POWER: u8 = 0;
const PIN_SENDS: u8 = 1 << 6;
const PIN_HEADPHONE_AMPLIFIER: u8 = 1 << 7;
const AMPLIFIER_ON: u8 = 1 << 1;
const IS_PLUGGED: u32 = 1 << 31;
const OUTPUT_SIDE: u16 = 1 << 15;
const INPUT_SIDE: u16 = 1 << 14;
const BOTH_CHANNELS: u16 = 0b11 << 12;

pub struct Port<'l, L: Link> {
    link: &'l mut L,
    address: u8,
}

impl<L: Link> Port<'_, L> {
    fn send(&mut self, node: u8, verb: u32) -> Result<u32, Error> {
        self.link
            .command(u32::from(self.address) << 28 | u32::from(node) << 20 | verb)
    }

    pub fn ask(&mut self, node: u8, verb: u16, payload: u8) -> Result<u32, Error> {
        self.send(node, u32::from(verb) << 8 | u32::from(payload))
    }

    pub fn parameter(&mut self, node: u8, parameter: u8) -> Result<u32, Error> {
        self.ask(node, GET_PARAMETER, parameter)
    }

    fn set_wide(&mut self, node: u8, verb: u32, payload: u16) -> Result<(), Error> {
        self.send(node, verb << 16 | u32::from(payload)).map(drop)
    }

    fn open_input(&mut self, node: u8, index: usize, gain: u8) -> Result<(), Error> {
        let index = (index as u16 & 0xf) << 8;
        self.set_wide(
            node,
            SET_AMPLIFIER,
            INPUT_SIDE | BOTH_CHANNELS | index | u16::from(gain),
        )
    }

    fn open_output(&mut self, node: u8, gain: u8) -> Result<(), Error> {
        self.set_wide(node, SET_AMPLIFIER, OUTPUT_SIDE | BOTH_CHANNELS | u16::from(gain))
    }
}

struct Output {
    node: u8,
    purpose: Use,
    control: u8,
    detects: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Jack {
    Speakers,
    Headphones,
}

pub struct Codec {
    address: u8,
    pub vendor: u32,
    outputs: Vec<Output>,
    active: Option<Jack>,
}

fn path_to_converter(widgets: &[Widget], node: u8, taken: &[u8], depth: usize) -> Option<Vec<(u8, usize)>> {
    let widget = widgets.iter().find(|widget| widget.node == node)?;
    if widget.is_digital || depth > LONGEST_PATH {
        return None;
    }
    match widget.kind {
        Kind::Converter => (!taken.contains(&node)).then(|| alloc::vec![(node, 0)]),
        Kind::Pin if depth > 0 => None,
        Kind::Other => None,
        _ => widget.connections.iter().enumerate().find_map(|(index, &next)| {
            let mut path = path_to_converter(widgets, next, taken, depth + 1)?;
            path.insert(0, (node, index));
            Some(path)
        }),
    }
}

impl Codec {
    pub fn open<L: Link>(link: &mut L, address: u8, stream: u8) -> Result<Self, Error> {
        let mut port = Port { link, address };
        let vendor = port.parameter(ROOT, VENDOR)?;
        for group in children(&mut port, ROOT)? {
            if port.parameter(group, GROUP_KIND)? & 0xff != AUDIO_GROUP {
                continue;
            }
            port.ask(group, SET_POWER, FULL_POWER)?;
            let nodes = children(&mut port, group)?;
            let widgets = nodes
                .map(|node| Widget::read(&mut port, group, node))
                .collect::<Result<Vec<_>, _>>()?;
            let outputs = open_outputs(&mut port, &widgets, stream)?;
            if !outputs.is_empty() {
                let mut codec = Self {
                    address,
                    vendor,
                    outputs,
                    active: None,
                };
                codec.follow_jack(link)?;
                return Ok(codec);
            }
        }
        Err(Error::NoOutput)
    }

    fn wanted<L: Link>(&self, port: &mut Port<L>) -> Result<Jack, Error> {
        let has_speakers = self.outputs.iter().any(|output| output.purpose != Use::Headphones);
        for output in self.outputs.iter().filter(|output| output.purpose == Use::Headphones) {
            let is_plugged = output.detects && port.ask(output.node, READ_SENSE, 0)? & IS_PLUGGED != 0;
            if is_plugged || !has_speakers {
                return Ok(Jack::Headphones);
            }
        }
        Ok(Jack::Speakers)
    }

    pub fn follow_jack<L: Link>(&mut self, link: &mut L) -> Result<Option<Jack>, Error> {
        let mut port = Port {
            link,
            address: self.address,
        };
        let wanted = self.wanted(&mut port)?;
        if self.active == Some(wanted) {
            return Ok(None);
        }
        for output in &self.outputs {
            let is_on = output.purpose != Use::Speaker || wanted == Jack::Speakers;
            port.ask(output.node, SET_PIN, if is_on { output.control } else { 0 })?;
        }
        self.active = Some(wanted);
        Ok(Some(wanted))
    }

    pub fn outputs(&self) -> usize {
        self.outputs.len()
    }
}

fn open_outputs<L: Link>(port: &mut Port<L>, widgets: &[Widget], stream: u8) -> Result<Vec<Output>, Error> {
    let mut outputs = Vec::new();
    let mut taken = Vec::new();
    for widget in widgets {
        let Some((pin, purpose)) = widget.pin.and_then(|pin| Some((pin, pin.purpose?))) else {
            continue;
        };
        let path = path_to_converter(widgets, widget.node, &taken, 0)
            .or_else(|| path_to_converter(widgets, widget.node, &[], 0));
        let Some(path) = path else {
            continue;
        };
        for &(node, index) in &path {
            let Some(step) = widgets.iter().find(|widget| widget.node == node) else {
                continue;
            };
            open_step(port, step, index, stream)?;
        }
        taken.extend(path.last().map(|&(node, _)| node));
        if pin.has_eapd {
            port.ask(widget.node, SET_EAPD, AMPLIFIER_ON)?;
        }
        let with_amplifier = purpose == Use::Headphones && pin.drives_headphones;
        outputs.push(Output {
            node: widget.node,
            purpose,
            control: PIN_SENDS | if with_amplifier { PIN_HEADPHONE_AMPLIFIER } else { 0 },
            detects: pin.detects,
        });
    }
    Ok(outputs)
}

fn open_step<L: Link>(port: &mut Port<L>, step: &Widget, index: usize, stream: u8) -> Result<(), Error> {
    if step.has_power {
        port.ask(step.node, SET_POWER, FULL_POWER)?;
    }
    if step.kind == Kind::Converter {
        port.set_wide(step.node, SET_FORMAT, STREAM_FORMAT)?;
        port.ask(step.node, SET_STREAM, stream << 4)?;
    }
    if step.connections.len() > 1 && step.kind != Kind::Mixer {
        port.ask(step.node, SELECT_INPUT, index as u8)?;
    }
    if let Some(gain) = step.input_gain
        && step.kind != Kind::Pin
    {
        port.open_input(step.node, index, gain)?;
    }
    match step.output_gain {
        Some(gain) => port.open_output(step.node, gain),
        None => Ok(()),
    }
}
