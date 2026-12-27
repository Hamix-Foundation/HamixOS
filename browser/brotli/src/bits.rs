use crate::BrotliError;

pub struct Bits<'a> {
    data: &'a [u8],
    at: usize,
    hold: u64,
    count: u32,
}

impl<'a> Bits<'a> {
    pub const fn new(data: &'a [u8]) -> Self {
        Self {
            data,
            at: 0,
            hold: 0,
            count: 0,
        }
    }

    fn refill(&mut self) {
        while self.count <= 56 {
            let Some(byte) = self.data.get(self.at) else {
                return;
            };
            self.hold |= u64::from(*byte) << self.count;
            self.at += 1;
            self.count += 8;
        }
    }

    pub fn peek(&mut self, bits: u32) -> usize {
        if self.count < bits {
            self.refill();
        }
        (self.hold & ((1 << bits) - 1)) as usize
    }

    pub fn skip(&mut self, bits: u32) -> Result<(), BrotliError> {
        if self.count < bits {
            return Err(BrotliError::Truncated);
        }
        self.hold >>= bits;
        self.count -= bits;
        Ok(())
    }

    pub fn take(&mut self, bits: u32) -> Result<usize, BrotliError> {
        let value = self.peek(bits);
        self.skip(bits).map(|()| value)
    }

    pub fn flag(&mut self) -> Result<bool, BrotliError> {
        self.take(1).map(|b| b == 1)
    }

    pub fn align(&mut self) -> Result<(), BrotliError> {
        match self.take(self.count % 8)? {
            0 => Ok(()),
            _ => Err(BrotliError::Malformed),
        }
    }

    pub fn bytes(&mut self, length: usize) -> Result<&'a [u8], BrotliError> {
        self.at -= (self.count / 8) as usize;
        (self.hold, self.count) = (0, 0);
        let end = self.at.checked_add(length).ok_or(BrotliError::Truncated)?;
        let bytes = self.data.get(self.at..end).ok_or(BrotliError::Truncated)?;
        self.at = end;
        Ok(bytes)
    }
}
