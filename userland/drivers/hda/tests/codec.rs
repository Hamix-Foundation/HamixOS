#[path = "common/alc293.rs"]
mod alc293;

use std::collections::BTreeMap;

use alc293::NODES;
use hxhda::{Codec, Error, Jack, Link};

const VENDOR: u32 = 0x10ec_0293;
const GROUP: u8 = 1;
const STREAM: u8 = 3;

#[derive(Default)]
struct Machine {
    set: BTreeMap<(u8, u32), u32>,
    is_plugged: bool,
}

impl Machine {
    fn parameter(&self, node: u8, which: u32) -> u32 {
        let known = NODES.iter().find(|known| known.node == node);
        match (node, which) {
            (0, 0x00) => VENDOR,
            (0, 0x04) => 0x0001_0001,
            (GROUP, 0x04) => 0x0002_0000 | NODES.len() as u32,
            (GROUP, 0x05) => 1,
            _ => known.map_or(0, |known| match which {
                0x09 => known.abilities,
                0x0c => known.pin,
                0x0d => known.input,
                0x0e => known.connections.len() as u32,
                0x12 => known.output,
                _ => 0,
            }),
        }
    }

    fn value(&self, node: u8, verb: u32) -> Option<u32> {
        self.set.get(&(node, verb)).copied()
    }
}

impl Link for Machine {
    fn command(&mut self, word: u32) -> Result<u32, Error> {
        assert_eq!(word >> 28, 0);
        let (node, verb, payload) = ((word >> 20) as u8, word >> 8 & 0xfff, word & 0xff);
        let known = NODES.iter().find(|known| known.node == node);
        Ok(match verb {
            0xf00 => self.parameter(node, payload),
            0xf02 => known.map_or(0, |known| {
                let rest = known.connections.iter().skip(payload as usize).take(4);
                rest.rev().fold(0, |all, &next| all << 8 | u32::from(next))
            }),
            0xf1c => known.map_or(0, |known| known.configuration),
            0xf09 => u32::from(self.is_plugged) << 31,
            0x700..=0x7ff => {
                self.set.insert((node, verb), payload);
                0
            }
            _ => {
                let wide = word & 0xffff;
                let key = match word >> 16 & 0xf {
                    3 => 0x3_0000 | wide & 0xcf00,
                    other => other << 16,
                };
                self.set.insert((node, key), wide);
                0
            }
        })
    }
}

#[test]
fn the_speaker_and_the_headphones_of_the_l560_get_sound() {
    let mut machine = Machine::default();
    let codec = Codec::open(&mut machine, 0, STREAM).expect("a codec with outputs");
    assert_eq!((codec.vendor, codec.outputs()), (VENDOR, 2));
    for converter in [0x02, 0x03] {
        assert_eq!(machine.value(converter, 0x706), Some(u32::from(STREAM) << 4));
        assert_eq!(machine.value(converter, 0x2_0000), Some(0x0011));
        assert_eq!(machine.value(converter, 0x3_8000), Some(0xb057));
    }
    assert_eq!(machine.value(0x0c, 0x3_4000), Some(0x7000));
    assert_eq!(machine.value(0x0d, 0x3_4000), Some(0x7000));
    assert_eq!(machine.value(0x15, 0x701), Some(1));
    for pin in [0x14, 0x15] {
        assert_eq!(machine.value(pin, 0x3_8000), Some(0xb000));
        assert_eq!(machine.value(pin, 0x70c), Some(2));
        assert_eq!(machine.value(pin, 0x705), Some(0));
    }
    assert_eq!(machine.value(0x14, 0x707), Some(0x40));
    assert_eq!(machine.value(0x15, 0x707), Some(0xc0));
}

#[test]
fn pins_without_a_socket_stay_closed() {
    let mut machine = Machine::default();
    Codec::open(&mut machine, 0, STREAM).expect("a codec with outputs");
    for pin in [0x16, 0x18, 0x1b, 0x1e] {
        assert_eq!(machine.value(pin, 0x707), None);
    }
}

#[test]
fn headphones_silence_the_speaker() {
    let mut machine = Machine::default();
    let mut codec = Codec::open(&mut machine, 0, STREAM).expect("a codec with outputs");
    assert_eq!(codec.follow_jack(&mut machine), Ok(None));
    machine.is_plugged = true;
    assert_eq!(codec.follow_jack(&mut machine), Ok(Some(Jack::Headphones)));
    assert_eq!(machine.value(0x14, 0x707), Some(0));
    machine.is_plugged = false;
    assert_eq!(codec.follow_jack(&mut machine), Ok(Some(Jack::Speakers)));
    assert_eq!(machine.value(0x14, 0x707), Some(0x40));
}

struct Noise(u32);

impl Link for Noise {
    fn command(&mut self, _: u32) -> Result<u32, Error> {
        self.0 = self.0.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        Ok(self.0.rotate_left(13))
    }
}

#[test]
fn a_lying_codec_does_not_break_the_driver() {
    for seed in 0..300 {
        let _ = Codec::open(&mut Noise(seed), 0, STREAM);
    }
}

struct Silence;

impl Link for Silence {
    fn command(&mut self, _: u32) -> Result<u32, Error> {
        Err(Error::Silent)
    }
}

#[test]
fn a_silent_codec_is_an_error() {
    assert_eq!(Codec::open(&mut Silence, 0, STREAM).err(), Some(Error::Silent));
}
