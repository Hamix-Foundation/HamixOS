use alloc::rc::Rc;
use alloc::vec::Vec;

use crate::Error;

pub type Segment = [u8; 4];

const ROOT_CHAR: u8 = b'\\';
const PARENT_CHAR: u8 = b'^';
const TWO_SEGMENTS: u8 = 0x2e;
const MANY_SEGMENTS: u8 = 0x2f;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Path {
    pub is_absolute: bool,
    pub parents: usize,
    pub segments: Vec<Segment>,
}

const fn is_lead(byte: u8) -> bool {
    byte.is_ascii_uppercase() || byte == b'_'
}

pub const fn starts_name(byte: u8) -> bool {
    is_lead(byte) || matches!(byte, ROOT_CHAR | PARENT_CHAR | TWO_SEGMENTS | MANY_SEGMENTS)
}

impl Path {
    pub fn parse(text: &str) -> Result<Self, Error> {
        let (is_absolute, text) = match text.strip_prefix('\\') {
            Some(rest) => (true, rest),
            None => (false, text),
        };
        let rest = text.trim_start_matches('^');
        let parents = text.len() - rest.len();
        let segment = |part: &str| {
            let bytes = part.as_bytes();
            let is_fine = (1..=4).contains(&bytes.len())
                && is_lead(bytes[0])
                && bytes.iter().all(|&byte| is_lead(byte) || byte.is_ascii_digit());
            let padded = core::array::from_fn(|at| bytes.get(at).copied().unwrap_or(b'_'));
            is_fine.then_some(padded).ok_or(Error::BadName)
        };
        let segments = match rest {
            "" => Vec::new(),
            _ => rest.split('.').map(segment).collect::<Result<_, _>>()?,
        };
        Ok(Self {
            is_absolute,
            parents,
            segments,
        })
    }
}

#[derive(Clone)]
pub struct Reader {
    code: Rc<[u8]>,
    pub at: usize,
    pub end: usize,
}

impl Reader {
    pub fn new(code: Rc<[u8]>) -> Self {
        let end = code.len();
        Self { code, at: 0, end }
    }

    pub const fn is_done(&self) -> bool {
        self.at >= self.end
    }

    pub fn peek(&self) -> Result<u8, Error> {
        match self.at < self.end {
            true => self.code.get(self.at).copied().ok_or(Error::Truncated),
            false => Err(Error::Truncated),
        }
    }

    pub fn peek_second(&self) -> Option<u8> {
        let at = self.at + 1;
        (at < self.end).then(|| self.code.get(at).copied()).flatten()
    }

    pub fn byte(&mut self) -> Result<u8, Error> {
        let byte = self.peek()?;
        self.at += 1;
        Ok(byte)
    }

    pub fn integer(&mut self, bytes: usize) -> Result<u64, Error> {
        (0..bytes).try_fold(0, |all, index| Ok(all | u64::from(self.byte()?) << (8 * index)))
    }

    pub fn string(&mut self) -> Result<Vec<u8>, Error> {
        let mut text = Vec::new();
        loop {
            match self.byte()? {
                0 => return Ok(text),
                byte => text.push(byte),
            }
        }
    }

    pub fn rest(&mut self) -> Vec<u8> {
        let rest = self.code.get(self.at..self.end).unwrap_or_default().to_vec();
        self.at = self.end;
        rest
    }

    pub fn length(&mut self) -> Result<usize, Error> {
        let lead = self.byte()?;
        let more = usize::from(lead >> 6);
        if more == 0 {
            return Ok(usize::from(lead & 0x3f));
        }
        let high = self.integer(more)? as usize;
        Ok(high << 4 | usize::from(lead & 0x0f))
    }

    pub fn package(&mut self) -> Result<Self, Error> {
        let start = self.at;
        let length = self.length()?;
        let end = start.checked_add(length).ok_or(Error::Truncated)?;
        if end < self.at || end > self.end {
            return Err(Error::Truncated);
        }
        let inside = Self {
            code: self.code.clone(),
            at: self.at,
            end,
        };
        self.at = end;
        Ok(inside)
    }

    fn segment(&mut self) -> Result<Segment, Error> {
        let mut segment = [0; 4];
        for byte in &mut segment {
            *byte = self.byte()?;
        }
        let is_fine = is_lead(segment[0]) && segment.iter().all(|&byte| is_lead(byte) || byte.is_ascii_digit());
        is_fine.then_some(segment).ok_or(Error::BadName)
    }

    pub fn segment_name(&mut self) -> Result<Segment, Error> {
        self.segment()
    }

    pub fn path(&mut self) -> Result<Path, Error> {
        let mut path = Path::default();
        if self.peek()? == ROOT_CHAR {
            self.at += 1;
            path.is_absolute = true;
        }
        while self.peek()? == PARENT_CHAR {
            self.at += 1;
            path.parents += 1;
        }
        let count = match self.peek()? {
            0 => {
                self.at += 1;
                0
            }
            TWO_SEGMENTS => {
                self.at += 1;
                2
            }
            MANY_SEGMENTS => {
                self.at += 1;
                usize::from(self.byte()?)
            }
            _ => 1,
        };
        for _ in 0..count {
            path.segments.push(self.segment()?);
        }
        Ok(path)
    }
}
