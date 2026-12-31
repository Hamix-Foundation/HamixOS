use alloc::vec::Vec;

const MAGIC: u32 = 0x0a4c_5749;
const MAGIC_AT: usize = 4;
const HEADER_BYTES: usize = 88;
const RECORD_HEADER_BYTES: usize = 8;
const FLAGS: u32 = 18;
const RUNTIME_SECTION: u32 = 19;
const START_SECTION: u32 = 20;
const CALIBRATION: u32 = 22;
const RADIO: u32 = 23;
const INTERFACES: u32 = 29;
const ABILITIES: u32 = 30;
const SCAN_CHANNELS: u32 = 31;
const PAGING: u32 = 32;
const SHORT_LENGTHS: u32 = 1 << 4;
const PROCESSOR_SEPARATOR: u32 = 0xffff_cccc;
const PAGING_SEPARATOR: u32 = 0xaaaa_bbbb;
const SECTIONS_MAX: usize = 16;
const FLAG_WORDS: usize = 4;
const SCAN_CHANNELS_MAX: usize = 64;
pub const PAGE_BYTES: usize = 4096;
pub const PAGES_IN_BLOCK: usize = 8;
const PAGING_BLOCKS_MAX: usize = 32;

const NEEDED_INTERFACES: [usize; 3] = [30, 32, 38];
const REFUSED_INTERFACES: [usize; 2] = [42, 58];
const NEEDED_ABILITIES: [usize; 3] = [2, 12, 73];
const REFUSED_ABILITIES: [usize; 5] = [37, 39, 40, 44, 68];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Start,
    Runtime,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Malformed {
    Header,
    Record,
    Sections,
    Paging,
    Version,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Trigger {
    pub flow: u32,
    pub event: u32,
}

#[derive(Clone, Copy, Debug)]
pub struct Section<'a> {
    pub address: u32,
    pub data: &'a [u8],
}

#[derive(Default)]
struct Image {
    sections: Vec<(u32, usize, usize)>,
    trigger: Trigger,
}

pub struct Paging<'a> {
    pub signature: &'a [u8],
    pub code: &'a [u8],
}

pub struct Firmware {
    bytes: Vec<u8>,
    start: Image,
    runtime: Image,
    pub radio: u32,
    pub scan_channels: usize,
    pub has_short_lengths: bool,
    paging_bytes: usize,
}

fn word(bytes: &[u8], at: usize) -> Option<u32> {
    let bytes = bytes.get(at..at.checked_add(4)?)?;
    Some(u32::from_le_bytes(*bytes.first_chunk()?))
}

fn has(words: &[u32; FLAG_WORDS], bit: usize) -> bool {
    words.get(bit / 32).is_some_and(|word| word >> (bit % 32) & 1 != 0)
}

fn note_flags(words: &mut [u32; FLAG_WORDS], body: &[u8]) -> Option<()> {
    let index = word(body, 0)? as usize;
    let flags = word(body, 4)?;
    if let Some(slot) = words.get_mut(index) {
        *slot |= flags;
    }
    Some(())
}

impl Image {
    fn add(&mut self, bytes: &[u8], at: usize, length: usize) -> Result<(), Malformed> {
        let address = word(bytes, at).filter(|_| length >= 4).ok_or(Malformed::Record)?;
        if self.sections.len() == SECTIONS_MAX {
            return Err(Malformed::Sections);
        }
        self.sections.push((address, at + 4, length - 4));
        Ok(())
    }

    fn position(&self, separator: u32) -> Option<usize> {
        self.sections.iter().position(|(address, ..)| *address == separator)
    }
}

impl Firmware {
    pub fn parse(bytes: Vec<u8>) -> Result<Self, Malformed> {
        if word(&bytes, 0) != Some(0) || word(&bytes, MAGIC_AT) != Some(MAGIC) {
            return Err(Malformed::Header);
        }
        let mut firmware = Self {
            bytes: Vec::new(),
            start: Image::default(),
            runtime: Image::default(),
            radio: 0,
            scan_channels: 0,
            has_short_lengths: false,
            paging_bytes: 0,
        };
        let mut interfaces = [0; FLAG_WORDS];
        let mut abilities = [0; FLAG_WORDS];
        let mut at = HEADER_BYTES;
        while let (Some(kind), Some(length)) = (word(&bytes, at), word(&bytes, at + 4)) {
            let from = at + RECORD_HEADER_BYTES;
            let length = usize::try_from(length).map_err(|_| Malformed::Record)?;
            let to = from.checked_add(length).ok_or(Malformed::Record)?;
            let body = bytes.get(from..to).ok_or(Malformed::Record)?;
            let first = word(body, 0);
            match kind {
                RUNTIME_SECTION => firmware.runtime.add(&bytes, from, length)?,
                START_SECTION => firmware.start.add(&bytes, from, length)?,
                FLAGS => firmware.has_short_lengths = first.ok_or(Malformed::Record)? & SHORT_LENGTHS != 0,
                RADIO => firmware.radio = first.ok_or(Malformed::Record)?,
                SCAN_CHANNELS => firmware.scan_channels = first.ok_or(Malformed::Record)? as usize,
                PAGING => firmware.paging_bytes = first.ok_or(Malformed::Record)? as usize,
                CALIBRATION => firmware.note_trigger(body).ok_or(Malformed::Record)?,
                INTERFACES => note_flags(&mut interfaces, body).ok_or(Malformed::Record)?,
                ABILITIES => note_flags(&mut abilities, body).ok_or(Malformed::Record)?,
                _ => {}
            }
            at = to.next_multiple_of(4);
        }
        firmware.bytes = bytes;
        firmware.check(&interfaces, &abilities)?;
        Ok(firmware)
    }

    fn note_trigger(&mut self, body: &[u8]) -> Option<()> {
        let trigger = Trigger {
            flow: word(body, 4)?,
            event: word(body, 8)?,
        };
        match word(body, 0)? {
            0 => self.runtime.trigger = trigger,
            1 => self.start.trigger = trigger,
            _ => {}
        }
        Some(())
    }

    fn check(&self, interfaces: &[u32; FLAG_WORDS], abilities: &[u32; FLAG_WORDS]) -> Result<(), Malformed> {
        let is_known = NEEDED_INTERFACES.iter().all(|&bit| has(interfaces, bit))
            && NEEDED_ABILITIES.iter().all(|&bit| has(abilities, bit))
            && !REFUSED_INTERFACES.iter().any(|&bit| has(interfaces, bit))
            && !REFUSED_ABILITIES.iter().any(|&bit| has(abilities, bit));
        if !is_known {
            return Err(Malformed::Version);
        }
        let is_split = |image: &Image| image.position(PROCESSOR_SEPARATOR).is_some_and(|at| at > 0);
        if !is_split(&self.start) || !is_split(&self.runtime) || !(1..=SCAN_CHANNELS_MAX).contains(&self.scan_channels)
        {
            return Err(Malformed::Sections);
        }
        let is_paged = self.paging_bytes != 0;
        if is_paged != self.paging().is_some() {
            return Err(Malformed::Paging);
        }
        Ok(())
    }

    fn image(&self, kind: Kind) -> &Image {
        match kind {
            Kind::Start => &self.start,
            Kind::Runtime => &self.runtime,
        }
    }

    pub fn trigger(&self, kind: Kind) -> Trigger {
        self.image(kind).trigger
    }

    fn section(&self, &(address, at, length): &(u32, usize, usize)) -> Section<'_> {
        Section {
            address,
            data: self.bytes.get(at..at + length).unwrap_or_default(),
        }
    }

    pub fn processors(&self, kind: Kind) -> [Vec<Section<'_>>; 2] {
        let image = self.image(kind);
        let middle = image.position(PROCESSOR_SEPARATOR).unwrap_or(image.sections.len());
        let end = image.position(PAGING_SEPARATOR).unwrap_or(image.sections.len());
        [(0, middle), (middle + 1, end)].map(|(from, to)| {
            let sections = image.sections.get(from..to).unwrap_or_default();
            sections.iter().map(|section| self.section(section)).collect()
        })
    }

    pub fn paging(&self) -> Option<Paging<'_>> {
        let at = self.runtime.position(PAGING_SEPARATOR)?;
        let signature = self.section(self.runtime.sections.get(at + 1)?);
        let code = self.section(self.runtime.sections.get(at + 2)?);
        let is_whole = self.paging_bytes.is_multiple_of(PAGE_BYTES)
            && (1..=PAGING_BLOCKS_MAX * PAGES_IN_BLOCK * PAGE_BYTES).contains(&self.paging_bytes);
        let code = code.data.get(..self.paging_bytes).filter(|_| is_whole)?;
        Some(Paging {
            signature: signature.data.get(..PAGE_BYTES).unwrap_or(signature.data),
            code,
        })
    }

    pub fn transmitters(&self) -> u8 {
        (self.radio >> 16 & 0xf) as u8
    }

    pub fn receivers(&self) -> u8 {
        (self.radio >> 20 & 0xf) as u8
    }
}
