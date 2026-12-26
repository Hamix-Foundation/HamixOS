use crate::Station;

pub const WORDS: usize = 188;
pub const BYTES: usize = WORDS * 2;
pub const PDADC_VALUES: usize = 128;
pub const PDADC_GAINS: usize = 4;
pub const RATES_PER_MODE: usize = 4;

const CHECKSUM: u16 = 0xffff;
const VERSION: usize = 4;
const LAYOUT_VERSION: u16 = 0xe;
const LAYOUT_SHIFT: u32 = 12;
const REVISION_MASK: u16 = 0xfff;
const STATION: usize = 12;
const GAIN_TYPE: usize = 31;
const HIGH_POWER: u8 = 1;
const MODAL: usize = 52;
const PIER_CHANNELS: usize = 120;
const PIERS: usize = 3;
const PIER_DATA: usize = PIER_CHANNELS + PIERS;
const GAINS: usize = 2;
const POINTS: usize = 5;
const PIER_BYTES: usize = 2 * GAINS * POINTS;
const CCK_TARGETS: usize = PIER_DATA + PIERS * PIER_BYTES;
const TARGETS: usize = 3;
const TARGET_BYTES: usize = 1 + RATES_PER_MODE;
const OFDM_TARGETS: usize = CCK_TARGETS + TARGETS * TARGET_BYTES;
const UNUSED_CHANNEL: u8 = 0xff;
const FIRST_FREQUENCY: u16 = 2300;
const HALF_DECIBELS: usize = 64;
const UNUSED_BOUNDARY: u8 = 58;
const _: () = assert!(OFDM_TARGETS + TARGETS * TARGET_BYTES <= BYTES);

pub const MOST_POWER: u8 = 63;

pub struct Eeprom([u8; BYTES]);

pub struct Drive {
    pub output: [u8; 5],
    pub first: [u8; 5],
    pub second: [u8; 5],
}

#[derive(Clone, Copy)]
pub struct Diversity {
    pub control: u8,
    pub antennas: u8,
}

pub struct Detector {
    pub gains: u32,
    pub first_gain: u32,
    pub second_gain: u32,
    pub overlap: u8,
    pub boundaries: [u8; PDADC_GAINS],
    pub values: [u8; PDADC_VALUES],
}

#[derive(Clone, Copy)]
struct Curve {
    power: [u8; POINTS],
    voltage: [u8; POINTS],
}

type Voltages = [u8; HALF_DECIBELS];

fn between(target: i32, left: i32, right: i32, at_left: i32, at_right: i32) -> i32 {
    match right == left {
        true => at_left,
        false => ((target - left) * at_right + (right - target) * at_left) / (right - left),
    }
}

fn neighbours(target: u8, list: &[u8]) -> (usize, usize) {
    let last = list.len() - 1;
    if target <= list[0] {
        return (0, 0);
    }
    if target >= list[last] {
        return (last, last);
    }
    let right = list.iter().position(|&entry| entry >= target).unwrap_or(last);
    match list[right] == target {
        true => (right, right),
        false => (right - 1, right),
    }
}

impl Curve {
    fn voltages(&self, least: u8, most: u8) -> Voltages {
        let mut table = [0; HALF_DECIBELS];
        let steps = usize::from(most.saturating_sub(least)) / 2;
        for (step, voltage) in table.iter_mut().enumerate().take(steps + 1) {
            let power = least + 2 * step as u8;
            let (left, right) = neighbours(power, &self.power);
            let (left, right) = (left.min(POINTS - 2), right.max(1));
            let at = |index: usize| (i32::from(self.power[index]), i32::from(self.voltage[index]));
            let ((low, at_low), (high, at_high)) = (at(left), at(right));
            *voltage = between(power.into(), low, high, at_low, at_high) as u8;
        }
        table
    }
}

struct Segment {
    least: u8,
    most: u8,
    voltages: Voltages,
}

impl Eeprom {
    pub fn parse(words: &[u16; WORDS]) -> Option<Self> {
        let covered = (usize::from(words[0]) / 2).min(WORDS);
        let sum = words[..covered].iter().fold(0, |sum, word| sum ^ word);
        let mut bytes = [0; BYTES];
        for (pair, word) in bytes.as_chunks_mut::<2>().0.iter_mut().zip(words) {
            *pair = word.to_le_bytes();
        }
        let found = Self(bytes);
        let is_known = found.half(VERSION) >> LAYOUT_SHIFT == LAYOUT_VERSION;
        (sum == CHECKSUM && is_known).then_some(found)
    }

    fn half(&self, at: usize) -> u16 {
        u16::from_le_bytes([self.0[at], self.0[at + 1]])
    }

    fn word(&self, at: usize) -> u32 {
        u32::from(self.half(at)) | u32::from(self.half(at + 2)) << 16
    }

    fn array<const N: usize>(&self, at: usize) -> [u8; N] {
        core::array::from_fn(|i| self.0[at + i])
    }

    fn modal(&self, at: usize) -> u8 {
        self.0[MODAL + at]
    }

    fn low(&self, at: usize) -> u8 {
        self.modal(at) & 0xf
    }

    fn high(&self, at: usize) -> u8 {
        self.modal(at) >> 4
    }

    pub fn revision(&self) -> u16 {
        self.half(VERSION) & REVISION_MASK
    }

    pub fn station(&self) -> Station {
        self.array(STATION)
    }

    pub fn is_high_power(&self) -> bool {
        self.0[GAIN_TYPE] == HIGH_POWER
    }

    pub fn has_plain_gain(&self) -> bool {
        self.0[GAIN_TYPE] == 0
    }

    pub fn chain_switch(&self) -> u32 {
        self.word(MODAL)
    }

    pub fn common_switch(&self) -> u32 {
        self.word(MODAL + 4)
    }

    pub fn switch_settling(&self) -> u8 {
        self.modal(9)
    }

    pub fn attenuation(&self) -> u8 {
        self.modal(10)
    }

    pub fn margin(&self) -> u8 {
        self.modal(11)
    }

    pub fn converter_size(&self) -> u8 {
        self.modal(12)
    }

    pub fn end_to_amplifier_off(&self) -> u8 {
        self.modal(15)
    }

    pub fn end_to_receive_on(&self) -> u8 {
        self.modal(16)
    }

    pub fn frame_to_amplifier_on(&self) -> u8 {
        self.modal(17)
    }

    pub fn busy_threshold(&self) -> u8 {
        self.modal(18)
    }

    pub fn balance(&self) -> (u8, u8) {
        (self.modal(22), self.modal(23))
    }

    pub fn frame_to_data(&self) -> u8 {
        self.modal(28)
    }

    pub fn frame_to_power(&self) -> u8 {
        self.modal(29)
    }

    pub fn first_step(&self) -> (u8, u8) {
        (self.modal(31), self.modal(32))
    }

    pub fn second_step(&self) -> (u8, u8) {
        (self.modal(34), self.modal(35))
    }

    fn layout(&self) -> u8 {
        self.modal(37)
    }

    pub fn drive(&self) -> Drive {
        let (output, first, second) = (
            [self.low(25), self.high(25)],
            [self.low(26), self.high(26)],
            [self.low(36), self.high(36)],
        );
        let spread = |[zero, one]: [u8; 2]| [zero, one, one, one, one];
        match self.layout() {
            0 => Drive {
                output: [output[0]; 5],
                first: [first[0]; 5],
                second: [first[0]; 5],
            },
            1 => Drive {
                output: spread(output),
                first: spread(first),
                second: spread(second),
            },
            _ => Drive {
                output: [output[0], output[1], self.low(38), self.high(38), self.low(39)],
                first: [first[0], first[1], self.low(40), self.high(40), self.low(41)],
                second: [second[0], second[1], self.low(42), self.high(42), self.low(43)],
            },
        }
    }

    pub fn diversity(&self) -> Option<Diversity> {
        (self.layout() >= 3).then(|| Diversity {
            control: self.high(39),
            antennas: self.high(41),
        })
    }

    pub fn desired_scale(&self) -> u8 {
        self.modal(46) & 0x1f
    }

    fn target(&self, table: usize, frequency: u16) -> [u8; RATES_PER_MODE] {
        let entry = |index: usize| {
            let [channel, powers @ ..] = self.array::<TARGET_BYTES>(table + index * TARGET_BYTES);
            (channel, powers)
        };
        let used = (0..TARGETS)
            .take_while(|&i| entry(i).0 != UNUSED_CHANNEL)
            .count()
            .max(1);
        let channels: [u8; TARGETS] = core::array::from_fn(|i| entry(i).0);
        let channel = frequency.saturating_sub(FIRST_FREQUENCY) as u8;
        let (left, right) = neighbours(channel, &channels[..used]);
        let ((low, at_low), (high, at_high)) = (entry(left), entry(right));
        core::array::from_fn(|rate| {
            let (from, to) = (at_low[rate].into(), at_high[rate].into());
            between(channel.into(), low.into(), high.into(), from, to) as u8
        })
    }

    pub fn cck_power(&self, frequency: u16) -> [u8; RATES_PER_MODE] {
        self.target(CCK_TARGETS, frequency)
    }

    pub fn ofdm_power(&self, frequency: u16) -> [u8; RATES_PER_MODE] {
        self.target(OFDM_TARGETS, frequency)
    }

    fn curve(&self, pier: usize, gain: usize) -> Curve {
        let base = PIER_DATA + pier * PIER_BYTES + gain * POINTS;
        Curve {
            power: self.array(base),
            voltage: self.array(base + GAINS * POINTS),
        }
    }

    fn segment(&self, channel: u8, gain: usize) -> Segment {
        let channels: [u8; PIERS] = self.array(PIER_CHANNELS);
        let used = channels
            .iter()
            .take_while(|&&pier| pier != UNUSED_CHANNEL)
            .count()
            .max(1);
        let (left, right) = neighbours(channel, &channels[..used]);
        let (low, high) = (self.curve(left, gain), self.curve(right, gain));
        let least = low.power[0].max(high.power[0]);
        let top = low.power[POINTS - 1].min(high.power[POINTS - 1]);
        let most = top.clamp(least, least.saturating_add(2 * (HALF_DECIBELS as u8 - 1)));
        let (at_low, at_high) = (low.voltages(least, most), high.voltages(least, most));
        let (from, to) = (channels[left].into(), channels[right].into());
        let voltages = core::array::from_fn(|i| {
            let (left, right) = (at_low[i].into(), at_high[i].into());
            between(channel.into(), from, to, left, right) as u8
        });
        Segment { least, most, voltages }
    }

    pub fn detector(&self, frequency: u16, default_overlap: u8) -> Detector {
        let mask = self.modal(20);
        let mut gains = (0..PDADC_GAINS).rev().filter(|&gain| mask >> gain & 1 != 0);
        let chosen = [gains.next(), gains.next()];
        let count = chosen.iter().flatten().count().max(1);
        let overlap = match self.revision() {
            0..2 => default_overlap,
            _ => self.modal(24),
        };
        let channel = frequency.saturating_sub(FIRST_FREQUENCY) as u8;
        let segments = [self.segment(channel, 0), self.segment(channel, 1)];
        let (boundaries, values) = spread(&segments[..count], overlap);
        Detector {
            gains: count as u32 - 1,
            first_gain: chosen[0].unwrap_or(0) as u32,
            second_gain: chosen[1].unwrap_or(0) as u32,
            overlap,
            boundaries,
            values,
        }
    }
}

fn spread(segments: &[Segment], overlap: u8) -> ([u8; PDADC_GAINS], [u8; PDADC_VALUES]) {
    let mut boundaries = [UNUSED_BOUNDARY; PDADC_GAINS];
    let mut values = [0; PDADC_VALUES];
    let mut filled = 0;
    let mut put = |value: i32| {
        if filled < PDADC_VALUES - 1 {
            values[filled] = value.clamp(0, 255) as u8;
            filled += 1;
        }
    };
    for (i, segment) in segments.iter().enumerate() {
        let edge = match segments.get(i + 1) {
            Some(next) => (u16::from(segment.most) + u16::from(next.least)) / 4,
            None => u16::from(segment.most) / 2,
        };
        boundaries[i] = edge.min(MOST_POWER.into()) as u8;
        let start = i32::from(segment.least / 2);
        let first = match i {
            0 => -start,
            _ => i32::from(boundaries[i - 1]) - start - i32::from(overlap) + 1,
        };
        let size = usize::from(segment.most - segment.least) / 2 + 1;
        let voltage = |at: usize| i32::from(segment.voltages[at]);
        let slope = |low: usize, high: usize| (voltage(high) - voltage(low)).max(1);
        let last = size - 1;
        let (rise, tail) = (slope(0, 1), slope(last.saturating_sub(1), last));
        let end = i32::from(boundaries[i]) + i32::from(overlap) - start;
        let measured = end.clamp(0, size as i32);
        for step in first..0 {
            put(voltage(0) + step * rise);
        }
        for step in first.max(0)..measured {
            put(voltage(step as usize));
        }
        for step in measured.max(first)..=end {
            put(voltage(last) + (step - measured + 1) * tail);
        }
    }
    let last = values[filled.saturating_sub(1)];
    values[filled..].fill(last);
    (boundaries, values)
}
