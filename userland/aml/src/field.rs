use alloc::vec::Vec;

use crate::namespace::{Field, NodeId, Object, Region, RegionSpace, Source};
use crate::value::Value;
use crate::{Error, Host, Interpreter, ROOT, Space, convert};

const ACCESS_MASK: u8 = 0xf;
const UPDATE_SHIFT: u8 = 5;
const UPDATE_ONES: u8 = 1;
const UPDATE_ZEROS: u8 = 2;
const MOST_FIELD_BITS: u64 = 1 << 16;
const WORD_BITS: u64 = u64::BITS as u64;
const BYTE: u64 = 8;
const SECONDARY_BUS: u64 = 0x19;

impl Field {
    pub const fn new(source: Source, first_bit: u64, bits: u64, flags: u8) -> Self {
        Self {
            source,
            first_bit,
            bits,
            access: flags & ACCESS_MASK,
            update: flags >> UPDATE_SHIFT & 0b11,
        }
    }

    fn unit_bytes(&self, space: Option<RegionSpace>) -> u64 {
        match (space, self.access) {
            (Some(RegionSpace::Fixed(Space::EmbeddedController | Space::Cmos)), _) => 1,
            (_, 2) => 2,
            (_, 3) => 4,
            (_, 4) => 8,
            _ => 1,
        }
    }
}

const fn low_bits(count: u64) -> u64 {
    if count >= WORD_BITS { u64::MAX } else { (1 << count) - 1 }
}

pub fn read_bits(bytes: &[u8], first: u64, count: u64) -> Vec<u8> {
    let mut found = alloc::vec![0; count.div_ceil(BYTE) as usize];
    for bit in 0..count {
        let at = first + bit;
        let is_set = bytes
            .get((at / BYTE) as usize)
            .is_some_and(|byte| byte >> (at % BYTE) & 1 != 0);
        if is_set {
            found[(bit / BYTE) as usize] |= 1 << (bit % BYTE);
        }
    }
    found
}

pub fn write_bits(bytes: &mut [u8], first: u64, count: u64, value: &[u8]) {
    for bit in 0..count {
        let at = first + bit;
        let is_set = value
            .get((bit / BYTE) as usize)
            .is_some_and(|byte| byte >> (bit % BYTE) & 1 != 0);
        if let Some(byte) = bytes.get_mut((at / BYTE) as usize) {
            *byte = *byte & !(1 << (at % BYTE)) | u8::from(is_set) << (at % BYTE);
        }
    }
}

impl<H: Host> Interpreter<H> {
    pub(crate) fn value_of_bits(&self, bytes: Vec<u8>, bits: u64) -> Value {
        match bits <= self.width() as u64 * BYTE {
            true => Value::Integer(convert::integer(&Value::buffer(bytes)).unwrap_or(0)),
            false => Value::buffer(bytes),
        }
    }

    fn region(&self, node: NodeId) -> Result<Region, Error> {
        match self.names.object(node) {
            Object::Region(region) => Ok(*region),
            _ => Err(Error::WrongType),
        }
    }

    fn number_of(&mut self, node: NodeId, name: &str) -> Option<u64> {
        let child = self.child(node, name)?;
        self.evaluate(child, Vec::new()).ok()?.as_integer()
    }

    fn pci_function(&mut self, region: NodeId) -> Result<Space, Error> {
        let mut places = Vec::new();
        let mut bus = 0;
        let mut at = self.names.parent(region);
        while at != ROOT {
            if self.child(at, "_HID").is_some() || self.child(at, "_BBN").is_some() {
                bus = self.number_of(at, "_BBN").unwrap_or(0) as u8;
                break;
            }
            places.extend(self.number_of(at, "_ADR"));
            at = self.names.parent(at);
        }
        let mut function = Space::PciConfig {
            bus,
            device: 0,
            function: 0,
        };
        while let Some(place) = places.pop() {
            function = Space::PciConfig {
                bus,
                device: (place >> 16) as u16,
                function: place as u16,
            };
            if !places.is_empty() {
                bus = self.host.read(function, SECONDARY_BUS, 1)? as u8;
            }
        }
        Ok(function)
    }

    fn space_of(&mut self, node: NodeId, region: &Region) -> Result<Space, Error> {
        match region.space {
            RegionSpace::Fixed(space) => Ok(space),
            RegionSpace::Unsupported => Err(Error::Refused),
            RegionSpace::PciConfig => self.pci_function(node),
        }
    }

    fn unit(&mut self, source: Source, at: u64, bytes: u64, value: Option<u64>) -> Result<u64, Error> {
        match source {
            Source::Region(node) => {
                let region = self.region(node)?;
                let end = at.checked_add(bytes).ok_or(Error::OutOfRange)?;
                if region
                    .length
                    .checked_next_multiple_of(bytes)
                    .is_some_and(|whole| end > whole)
                {
                    return Err(Error::OutOfRange);
                }
                let space = self.space_of(node, &region)?;
                let address = region.offset.checked_add(at).ok_or(Error::OutOfRange)?;
                match value {
                    Some(value) => self.host.write(space, address, bytes as u8, value).map(|()| 0),
                    None => self.host.read(space, address, bytes as u8),
                }
            }
            Source::Indexed { index, data } => {
                self.write_node_field(index, &Value::Integer(at))?;
                match value {
                    Some(value) => self.write_node_field(data, &Value::Integer(value)).map(|()| 0),
                    None => convert::integer(&self.read_node_field(data)?),
                }
            }
            Source::Banked {
                region,
                bank,
                value: selected,
            } => {
                self.write_node_field(bank, &Value::Integer(selected))?;
                self.unit(Source::Region(region), at, bytes, value)
            }
        }
    }

    fn write_node_field(&mut self, node: NodeId, value: &Value) -> Result<(), Error> {
        match *self.names.object(node) {
            Object::Field(field) => self.write_field(&field, value),
            _ => Err(Error::WrongType),
        }
    }

    fn read_node_field(&mut self, node: NodeId) -> Result<Value, Error> {
        match *self.names.object(node) {
            Object::Field(field) => self.read_field(&field),
            _ => Err(Error::WrongType),
        }
    }

    fn units(&self, field: &Field) -> Result<(u64, u64, u64), Error> {
        if field.bits > MOST_FIELD_BITS {
            return Err(Error::TooLarge);
        }
        let space = match field.source {
            Source::Region(node) | Source::Banked { region: node, .. } => Some(self.region(node)?.space),
            Source::Indexed { .. } => None,
        };
        let unit = field.unit_bytes(space);
        let end = field.first_bit.checked_add(field.bits).ok_or(Error::OutOfRange)?;
        let first = field.first_bit / (unit * BYTE);
        Ok((unit, first, end.div_ceil(unit * BYTE)))
    }

    pub(crate) fn read_field(&mut self, field: &Field) -> Result<Value, Error> {
        let (unit, first, end) = self.units(field)?;
        let mut bytes = Vec::new();
        for index in first..end {
            let word = self.unit(field.source, index * unit, unit, None)?;
            bytes.extend_from_slice(&word.to_le_bytes()[..unit as usize]);
        }
        let skipped = field.first_bit - first * unit * BYTE;
        Ok(self.value_of_bits(read_bits(&bytes, skipped, field.bits), field.bits))
    }

    pub(crate) fn write_field(&mut self, field: &Field, value: &Value) -> Result<(), Error> {
        let (unit, first, end) = self.units(field)?;
        let new = convert::bytes(value, size_of::<u64>())?;
        for index in first..end {
            let start = index * unit * BYTE;
            let from = field.first_bit.max(start);
            let to = (field.first_bit + field.bits).min(start + unit * BYTE);
            let is_whole = to - from == unit * BYTE;
            let old = match field.update {
                _ if is_whole => 0,
                UPDATE_ONES => low_bits(unit * BYTE),
                UPDATE_ZEROS => 0,
                _ => self.unit(field.source, index * unit, unit, None)?,
            };
            let mut word = old.to_le_bytes();
            let part = read_bits(&new, from - field.first_bit, to - from);
            write_bits(&mut word, from - start, to - from, &part);
            self.unit(field.source, index * unit, unit, Some(u64::from_le_bytes(word)))?;
        }
        Ok(())
    }
}
