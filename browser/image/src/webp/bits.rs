pub struct Bits<'a> {
    bytes: core::slice::Iter<'a, u8>,
    hold: u64,
    count: u32,
    missing: u32,
}

impl<'a> Bits<'a> {
    pub fn new(data: &'a [u8]) -> Self {
        Self {
            bytes: data.iter(),
            hold: 0,
            count: 0,
            missing: 0,
        }
    }

    pub fn fill(&mut self) {
        while self.count <= 56 {
            match self.bytes.next() {
                Some(byte) => self.hold |= u64::from(*byte) << self.count,
                None => self.missing += 8,
            }
            self.count += 8;
        }
    }

    pub const fn is_over(&self) -> bool {
        self.missing > self.count
    }

    pub const fn peek(&self) -> u64 {
        self.hold
    }

    pub const fn skip(&mut self, count: u32) {
        self.hold >>= count;
        self.count = self.count.saturating_sub(count);
    }

    pub fn read(&mut self, count: u32) -> u32 {
        if self.count < count {
            self.fill();
        }
        let value = self.hold & ((1 << count) - 1);
        self.skip(count);
        value as u32
    }
}

const TOP: u32 = 56;
const ENDLESS: i32 = 1 << 30;

pub struct Coder<'a> {
    bytes: core::slice::Iter<'a, u8>,
    value: u64,
    count: i32,
    range: u32,
}

impl<'a> Coder<'a> {
    pub fn new(data: &'a [u8]) -> Self {
        Self {
            bytes: data.iter(),
            value: 0,
            count: -8,
            range: 255,
        }
    }

    fn fill(&mut self) {
        let mut shift = 48 - self.count;
        while shift >= 0 {
            let Some(byte) = self.bytes.next() else {
                self.count = ENDLESS;
                return;
            };
            self.value |= u64::from(*byte) << shift;
            self.count += 8;
            shift -= 8;
        }
    }

    #[inline]
    pub fn bit(&mut self, chance: u8) -> bool {
        if self.count < 0 {
            self.fill();
        }
        let split = 1 + (((self.range - 1) * u32::from(chance)) >> 8);
        let edge = u64::from(split) << TOP;
        let is_set = self.value >= edge;
        if is_set {
            self.range -= split;
            self.value -= edge;
        } else {
            self.range = split;
        }
        let shift = self.range.leading_zeros() - 24;
        self.range <<= shift;
        self.value <<= shift;
        self.count -= shift as i32;
        is_set
    }

    pub fn flag(&mut self) -> bool {
        self.bit(128)
    }

    pub fn number(&mut self, bits: u32) -> i32 {
        (0..bits).fold(0, |value, _| value << 1 | i32::from(self.flag()))
    }

    pub fn signed(&mut self, bits: u32) -> i32 {
        let value = self.number(bits);
        if self.flag() { -value } else { value }
    }

    pub fn optional(&mut self, bits: u32) -> Option<i32> {
        self.flag().then(|| self.signed(bits))
    }
}
