use alloc::vec::Vec;

use hxnic::wireless::Antenna;
use hxnic::{Card, Station};

const EXPERIMENTAL: [u8; 2] = [0x88, 0xb5];
const BROADCAST: Station = [0xff; 6];
const PIECE_HEADER: usize = 4;
const PIECE_BYTES: usize = 1400;
const LONGEST: usize = 4096;

pub struct RadioModel<C> {
    card: C,
    channel: u8,
    partial: Vec<u8>,
}

impl<C: Card> RadioModel<C> {
    pub const fn new(card: C) -> Self {
        Self {
            card,
            channel: 1,
            partial: Vec::new(),
        }
    }
}

impl<C: Card> Antenna for RadioModel<C> {
    fn name(&self) -> &'static str {
        "radio model"
    }

    fn station(&self) -> Station {
        self.card.station()
    }

    fn tune(&mut self, channel: u8) {
        self.channel = channel;
    }

    fn follow(&mut self, _: Option<Station>) {}

    fn can_transmit(&mut self) -> bool {
        self.card.outgoing().is_some()
    }

    fn transmit(&mut self, frame: &[u8]) -> bool {
        let (own, channel) = (self.card.station(), self.channel);
        let last = frame.len().div_ceil(PIECE_BYTES).saturating_sub(1);
        frame.chunks(PIECE_BYTES).enumerate().all(|(i, piece)| {
            let header = [channel, 0, u8::from(i == last), 0];
            let size = (piece.len() as u16).to_be_bytes();
            let parts: [&[u8]; 6] = [&BROADCAST, &own, &EXPERIMENTAL, &header, &size, piece];
            let whole = parts.concat();
            let Some(out) = self.card.outgoing().and_then(|out| out.get_mut(..whole.len())) else {
                return false;
            };
            out.copy_from_slice(&whole);
            self.card.submit(whole.len());
            true
        })
    }

    fn receive(&mut self) -> Option<(Vec<u8>, i8)> {
        loop {
            let packet = self.card.take_frame()?;
            let Some(rest) = packet[12.min(packet.len())..].strip_prefix(&EXPERIMENTAL) else {
                continue;
            };
            let Some((&[channel, signal, last, _], rest)) = rest.split_first_chunk::<PIECE_HEADER>() else {
                continue;
            };
            let Some((&size, rest)) = rest.split_first_chunk::<2>() else {
                continue;
            };
            let Some(piece) = rest.get(..u16::from_be_bytes(size).into()) else {
                continue;
            };
            if channel != self.channel || self.partial.len() + piece.len() > LONGEST {
                self.partial.clear();
                continue;
            }
            self.partial.extend_from_slice(piece);
            if last != 0 {
                return Some((core::mem::take(&mut self.partial), signal as i8));
            }
        }
    }

    fn acknowledge(&mut self) {
        self.card.acknowledge();
    }
}
