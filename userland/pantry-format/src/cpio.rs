use crate::is_clean;

const MAGIC: &[u8] = b"070701";
const TRAILER: &str = "TRAILER!!!";
const ALIGN: usize = 4;
const FIELD_DIGITS: usize = 8;
const FIELDS: usize = 13;
const HEADER: usize = MAGIC.len() + FIELDS * FIELD_DIGITS;
const KIND_MASK: u32 = 0o170_000;
const KIND_FILE: u32 = 0o100_000;
const KIND_DIRECTORY: u32 = 0o040_000;
const KIND_SYMLINK: u32 = 0o120_000;
const MODE_MASK: u32 = 0o7777;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CpioError {
    Truncated,
    Magic,
    Number,
    Name,
    Kind(u32),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    File,
    Directory,
    Symlink,
}

#[derive(Clone, Copy, Debug)]
pub struct Entry<'a> {
    pub inode: u32,
    pub path: &'a str,
    pub kind: Kind,
    pub mode: u32,
    pub uid: u32,
    pub gid: u32,
    pub data: &'a [u8],
}

pub struct Entries<'a> {
    rest: &'a [u8],
    done: bool,
}

pub const fn entries(archive: &[u8]) -> Entries<'_> {
    Entries {
        rest: archive,
        done: false,
    }
}

fn number(header: &[u8], index: usize) -> Result<u32, CpioError> {
    let at = MAGIC.len() + index * FIELD_DIGITS;
    header[at..at + FIELD_DIGITS]
        .iter()
        .try_fold(0, |value, &digit| Some(value << 4 | char::from(digit).to_digit(16)?))
        .ok_or(CpioError::Number)
}

impl<'a> Entries<'a> {
    fn read(&mut self) -> Result<Option<Entry<'a>>, CpioError> {
        let header = self.rest.get(..HEADER).ok_or(CpioError::Truncated)?;
        if !header.starts_with(MAGIC) {
            return Err(CpioError::Magic);
        }
        let (size, name_bytes) = (number(header, 6)? as usize, number(header, 11)? as usize);
        let name_end = HEADER.checked_add(name_bytes).ok_or(CpioError::Number)?;
        let name = self.rest.get(HEADER..name_end).ok_or(CpioError::Truncated)?;
        let name = name.strip_suffix(&[0]).ok_or(CpioError::Name)?;
        let path = core::str::from_utf8(name).map_err(|_| CpioError::Name)?;
        if path == TRAILER {
            return Ok(None);
        }
        if !is_clean(path) {
            return Err(CpioError::Name);
        }
        let start = name_end.checked_next_multiple_of(ALIGN).ok_or(CpioError::Number)?;
        let end = start.checked_add(size).ok_or(CpioError::Number)?;
        let next = end.checked_next_multiple_of(ALIGN).ok_or(CpioError::Number)?;
        let data = self.rest.get(start..end).ok_or(CpioError::Truncated)?;
        self.rest = self.rest.get(next..).ok_or(CpioError::Truncated)?;
        let mode = number(header, 1)?;
        let kind = match mode & KIND_MASK {
            KIND_FILE => Kind::File,
            KIND_DIRECTORY => Kind::Directory,
            KIND_SYMLINK => Kind::Symlink,
            other => return Err(CpioError::Kind(other)),
        };
        Ok(Some(Entry {
            inode: number(header, 0)?,
            path,
            kind,
            mode: mode & MODE_MASK,
            uid: number(header, 2)?,
            gid: number(header, 3)?,
            data,
        }))
    }
}

impl<'a> Iterator for Entries<'a> {
    type Item = Result<Entry<'a>, CpioError>;

    fn next(&mut self) -> Option<Self::Item> {
        if self.done {
            return None;
        }
        let item = self.read().transpose();
        self.done = !matches!(item, Some(Ok(_)));
        item
    }
}
