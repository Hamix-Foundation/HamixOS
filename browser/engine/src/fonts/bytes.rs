#[derive(Clone, Copy)]
pub struct Bytes<'a> {
    pub data: &'a [u8],
    pub at: usize,
}

impl<'a> Bytes<'a> {
    pub const fn new(data: &'a [u8]) -> Self {
        Self { data, at: 0 }
    }

    pub fn from(data: &'a [u8], at: usize) -> Self {
        Self { data, at }
    }

    pub fn take(&mut self, count: usize) -> Option<&'a [u8]> {
        let end = self.at.checked_add(count)?;
        let taken = self.data.get(self.at..end)?;
        self.at = end;
        Some(taken)
    }

    pub fn byte(&mut self) -> Option<u8> {
        let byte = *self.data.get(self.at)?;
        self.at += 1;
        Some(byte)
    }

    pub fn word(&mut self) -> Option<u16> {
        let b = self.take(2)?;
        Some(u16::from_be_bytes([b[0], b[1]]))
    }

    pub fn signed(&mut self) -> Option<i16> {
        self.word().map(|w| w as i16)
    }

    pub fn long(&mut self) -> Option<u32> {
        let b = self.take(4)?;
        Some(u32::from_be_bytes([b[0], b[1], b[2], b[3]]))
    }

    pub fn fraction(&mut self) -> Option<f32> {
        self.signed().map(|v| f32::from(v) / 16384.0)
    }

    pub fn fixed(&mut self) -> Option<f32> {
        self.long().map(|v| (f64::from(v as i32) / 65536.0) as f32)
    }

    pub fn tag(&mut self) -> Option<[u8; 4]> {
        self.take(4)?.try_into().ok()
    }

    pub fn packed(&mut self) -> Option<u16> {
        Some(match self.byte()? {
            253 => self.word()?,
            254 => 506 + u16::from(self.byte()?),
            255 => 253 + u16::from(self.byte()?),
            code => u16::from(code),
        })
    }

    pub fn base128(&mut self) -> Option<u32> {
        let mut value = 0u32;
        for i in 0..5 {
            let byte = self.byte()?;
            if (i == 0 && byte == 0x80) || value & 0xfe00_0000 != 0 {
                return None;
            }
            value = value << 7 | u32::from(byte & 0x7f);
            if byte & 0x80 == 0 {
                return Some(value);
            }
        }
        None
    }
}
