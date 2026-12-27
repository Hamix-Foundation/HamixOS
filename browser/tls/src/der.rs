use crate::TlsError;

pub const BOOLEAN: u8 = 0x01;
pub const INTEGER: u8 = 0x02;
pub const BIT_STRING: u8 = 0x03;
pub const OCTET_STRING: u8 = 0x04;
pub const OBJECT: u8 = 0x06;
pub const UTC_TIME: u8 = 0x17;
pub const GENERALIZED_TIME: u8 = 0x18;
pub const SEQUENCE: u8 = 0x30;

const MALFORMED: TlsError = TlsError::BadCertificate;

#[derive(Clone, Copy)]
pub struct Reader<'a>(&'a [u8]);

pub struct Element<'a> {
    pub tag: u8,
    pub body: &'a [u8],
    pub whole: &'a [u8],
}

impl<'a> Reader<'a> {
    pub const fn new(bytes: &'a [u8]) -> Self {
        Self(bytes)
    }

    pub const fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn peek(&self) -> Option<u8> {
        self.0.first().copied()
    }

    pub fn next(&mut self) -> Result<Element<'a>, TlsError> {
        let [tag, first, rest @ ..] = self.0 else {
            return Err(MALFORMED);
        };
        let (length, header) = match first {
            0..=0x7f => (usize::from(*first), 2),
            0x81..=0x83 => {
                let count = usize::from(first & 0x7f);
                let digits = rest.get(..count).ok_or(MALFORMED)?;
                let length = digits.iter().fold(0usize, |all, b| all << 8 | usize::from(*b));
                if length < 0x80 || digits[0] == 0 {
                    return Err(MALFORMED);
                }
                (length, 2 + count)
            }
            _ => return Err(MALFORMED),
        };
        let whole = self.0.get(..header + length).ok_or(MALFORMED)?;
        self.0 = &self.0[header + length..];
        Ok(Element {
            tag: *tag,
            body: &whole[header..],
            whole,
        })
    }

    pub fn expect(&mut self, tag: u8) -> Result<&'a [u8], TlsError> {
        let element = self.next()?;
        match element.tag == tag {
            true => Ok(element.body),
            false => Err(MALFORMED),
        }
    }

    pub fn enter(&mut self, tag: u8) -> Result<Self, TlsError> {
        self.expect(tag).map(Self)
    }

    pub fn optional(&mut self, tag: u8) -> Result<Option<&'a [u8]>, TlsError> {
        match self.peek() == Some(tag) {
            true => self.expect(tag).map(Some),
            false => Ok(None),
        }
    }

    pub fn unsigned(&mut self) -> Result<&'a [u8], TlsError> {
        match self.expect(INTEGER)? {
            [] => Err(MALFORMED),
            [0, rest @ ..] if !rest.is_empty() => Ok(rest),
            [top, ..] if *top >= 0x80 => Err(MALFORMED),
            all => Ok(all),
        }
    }

    pub fn bits(&mut self) -> Result<&'a [u8], TlsError> {
        match self.expect(BIT_STRING)? {
            [0, rest @ ..] => Ok(rest),
            _ => Err(MALFORMED),
        }
    }
}
