use crate::ImageError;

#[derive(Clone, Copy)]
pub struct Reader<'a> {
    data: &'a [u8],
}

impl<'a> Reader<'a> {
    pub const fn new(data: &'a [u8]) -> Self {
        Self { data }
    }

    pub fn take(&mut self, count: usize) -> Result<&'a [u8], ImageError> {
        let (head, tail) = self.data.split_at_checked(count).ok_or(ImageError::Truncated)?;
        self.data = tail;
        Ok(head)
    }

    pub const fn rest(&self) -> &'a [u8] {
        self.data
    }

    pub fn byte(&mut self) -> Result<u8, ImageError> {
        self.take(1).map(|b| b[0])
    }

    pub fn big16(&mut self) -> Result<u16, ImageError> {
        self.take(2).map(|b| u16::from_be_bytes([b[0], b[1]]))
    }

    pub fn big32(&mut self) -> Result<u32, ImageError> {
        self.take(4).map(|b| u32::from_be_bytes([b[0], b[1], b[2], b[3]]))
    }

    pub fn little16(&mut self) -> Result<u16, ImageError> {
        self.take(2).map(|b| u16::from_le_bytes([b[0], b[1]]))
    }

    pub fn little32(&mut self) -> Result<u32, ImageError> {
        self.take(4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }
}
