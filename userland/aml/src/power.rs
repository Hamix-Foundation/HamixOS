use alloc::vec::Vec;

use crate::{Error, Host, Interpreter, NodeId, Value};

const UNKNOWN: u64 = u32::MAX as u64;
const PRESENT: u64 = 1 << 4;
const DISCHARGING: u64 = 1;
const CHARGING: u64 = 1 << 1;
const MINUTES_PER_HOUR: u64 = 60;
const PERCENT: u64 = 100;
const SMALL_PORT: u8 = 0x47;
const SMALL_FIXED_PORT: u8 = 0x4b;
const LARGE_ITEM: u8 = 0x80;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Flow {
    #[default]
    Idle,
    Discharging,
    Charging,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Battery {
    pub flow: Flow,
    pub rate: u32,
    pub charge: u32,
    pub full: u32,
    pub design: u32,
    pub cycles: u32,
}

struct Numbers(Vec<Value>);

impl Numbers {
    fn ask<H: Host>(machine: &mut Interpreter<H>, node: NodeId, method: &str) -> Result<Self, Error> {
        let answer = machine.call(node, method, Vec::new())?;
        answer.items().map(Self).ok_or(Error::WrongType)
    }

    fn known(&self, index: usize) -> Option<u64> {
        let number = self.0.get(index)?.as_integer()? & UNKNOWN;
        (number != UNKNOWN).then_some(number)
    }
}

impl Battery {
    pub fn read<H: Host>(machine: &mut Interpreter<H>, node: NodeId) -> Result<Option<Self>, Error> {
        if machine.child(node, "_STA").is_some() {
            let status = machine.call(node, "_STA", Vec::new())?;
            if status.as_integer().unwrap_or(0) & PRESENT == 0 {
                return Ok(None);
            }
        }
        let (facts, first, cycles) = match Numbers::ask(machine, node, "_BIX") {
            Ok(facts) => {
                let cycles = facts.known(8);
                (facts, 1, cycles)
            }
            Err(_) => (Numbers::ask(machine, node, "_BIF")?, 0, None),
        };
        let state = Numbers::ask(machine, node, "_BST")?;
        let is_current = facts.known(first) == Some(1);
        let voltage = facts.known(first + 4).filter(|&voltage| voltage != 0);
        let voltage = voltage.or(state.known(3)).unwrap_or(0);
        let power = |amount: Option<u64>| {
            let amount = amount.unwrap_or(0);
            let amount = if is_current { amount * voltage / 1000 } else { amount };
            u32::try_from(amount).unwrap_or(u32::MAX)
        };
        let flags = state.known(0).unwrap_or(0);
        Ok(Some(Self {
            flow: match flags {
                _ if flags & DISCHARGING != 0 => Flow::Discharging,
                _ if flags & CHARGING != 0 => Flow::Charging,
                _ => Flow::Idle,
            },
            rate: power(state.known(1)),
            charge: power(state.known(2)),
            full: power(facts.known(first + 2).or(facts.known(first + 1))),
            design: power(facts.known(first + 1)),
            cycles: cycles.unwrap_or(0) as u32,
        }))
    }

    pub fn percent(&self) -> u8 {
        share(self.charge, self.full)
    }

    pub fn health(&self) -> u8 {
        share(self.full, self.design)
    }

    pub fn minutes(&self) -> u32 {
        let left = match self.flow {
            Flow::Idle => 0,
            Flow::Discharging => self.charge,
            Flow::Charging => self.full.saturating_sub(self.charge),
        };
        let minutes = (u64::from(left) * MINUTES_PER_HOUR).checked_div(self.rate.into());
        minutes.map_or(0, |minutes| u32::try_from(minutes).unwrap_or(0))
    }
}

fn share(part: u32, whole: u32) -> u8 {
    let percent = (u64::from(part) * PERCENT + u64::from(whole) / 2).checked_div(whole.into());
    percent.unwrap_or(0).min(PERCENT) as u8
}

pub fn soft_off<H: Host>(machine: &mut Interpreter<H>) -> Result<(u8, u8), Error> {
    let states = Numbers::ask(machine, crate::ROOT, "_S5")?;
    let kind = |index| states.known(index).map(|kind| (kind & 0b111) as u8);
    let first = kind(0).ok_or(Error::WrongType)?;
    Ok((first, kind(1).unwrap_or(first)))
}

pub fn ports_of(resources: &[u8]) -> Vec<u16> {
    let mut ports = Vec::new();
    let mut rest = resources;
    while let Some(&tag) = rest.first() {
        let word = |at: usize| Some(u16::from_le_bytes([*rest.get(at)?, *rest.get(at + 1)?]));
        let size = match tag & LARGE_ITEM {
            0 => 1 + usize::from(tag & 0b111),
            _ => 3 + usize::from(word(1).unwrap_or(0)),
        };
        let port = match tag {
            SMALL_PORT => word(2),
            SMALL_FIXED_PORT => word(1),
            _ => None,
        };
        ports.extend(port);
        rest = rest.get(size..).unwrap_or_default();
    }
    ports
}
