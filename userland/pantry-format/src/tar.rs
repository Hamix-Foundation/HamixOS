use alloc::string::String;
use alloc::vec::Vec;

const BLOCK: usize = 512;
const NAME: core::ops::Range<usize> = 0..100;
const MODE: core::ops::Range<usize> = 100..108;
const OWNER: core::ops::Range<usize> = 108..116;
const GROUP: core::ops::Range<usize> = 116..124;
const SIZE: core::ops::Range<usize> = 124..136;
const MTIME: core::ops::Range<usize> = 136..148;
const CHECKSUM: core::ops::Range<usize> = 148..156;
const KIND: usize = 156;
const MAGIC: core::ops::Range<usize> = 257..265;
const PREFIX: core::ops::Range<usize> = 345..500;
const USTAR: &[u8; 8] = b"ustar\x0000";
const FILE: u8 = b'0';
const DIRECTORY: u8 = b'5';
const PERMISSIONS: u32 = 0o777;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TarError {
    Truncated,
    Checksum,
    Magic,
    Number,
    Name,
    Kind(u8),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    File,
    Directory,
}

#[derive(Debug)]
pub struct Entry<'a> {
    pub path: String,
    pub kind: Kind,
    pub mode: u32,
    pub data: &'a [u8],
}

fn octal(field: &mut [u8], value: u64) {
    let digits = field.len() - 1;
    let mut v = value;
    for slot in field[..digits].iter_mut().rev() {
        *slot = b'0' + (v & 7) as u8;
        v >>= 3;
    }
    field[digits] = 0;
}

fn parse_octal(field: &[u8]) -> Result<u64, TarError> {
    let text = field
        .split(|&b| b == 0 || b == b' ')
        .find(|part| !part.is_empty())
        .unwrap_or(b"0");
    text.iter().try_fold(0u64, |acc, &b| match b {
        b'0'..=b'7' => acc
            .checked_mul(8)
            .map(|v| v + u64::from(b - b'0'))
            .ok_or(TarError::Number),
        _ => Err(TarError::Number),
    })
}

fn checksum(header: &[u8]) -> u64 {
    header
        .iter()
        .enumerate()
        .map(|(i, &b)| {
            if CHECKSUM.contains(&i) {
                u64::from(b' ')
            } else {
                u64::from(b)
            }
        })
        .sum()
}

fn split_name(path: &str) -> Option<(&str, &str)> {
    if path.len() < NAME.len() {
        return Some(("", path));
    }
    let cut = path
        .char_indices()
        .filter(|&(i, c)| c == '/' && i < PREFIX.len() && path.len() - i - 1 < NAME.len())
        .map(|(i, _)| i)
        .next()?;
    Some((&path[..cut], &path[cut + 1..]))
}

fn append_header(out: &mut Vec<u8>, path: &str, kind: u8, mode: u32, size: u64) -> Result<(), TarError> {
    let (prefix, name) = split_name(path).ok_or(TarError::Name)?;
    let mut header = [0u8; BLOCK];
    header[NAME][..name.len()].copy_from_slice(name.as_bytes());
    octal(&mut header[MODE], u64::from(mode & PERMISSIONS));
    octal(&mut header[OWNER], 0);
    octal(&mut header[GROUP], 0);
    octal(&mut header[SIZE], size);
    octal(&mut header[MTIME], 0);
    header[KIND] = kind;
    header[MAGIC].copy_from_slice(USTAR);
    header[PREFIX][..prefix.len()].copy_from_slice(prefix.as_bytes());
    let sum = checksum(&header);
    octal(&mut header[CHECKSUM][..7], sum);
    header[CHECKSUM.end - 1] = b' ';
    out.extend_from_slice(&header);
    Ok(())
}

pub fn append_directory(out: &mut Vec<u8>, path: &str, mode: u32) -> Result<(), TarError> {
    append_header(out, &alloc::format!("{path}/"), DIRECTORY, mode, 0)
}

pub fn append_file(out: &mut Vec<u8>, path: &str, mode: u32, data: &[u8]) -> Result<(), TarError> {
    append_header(out, path, FILE, mode, data.len() as u64)?;
    out.extend_from_slice(data);
    out.resize(out.len().next_multiple_of(BLOCK), 0);
    Ok(())
}

pub fn finish(out: &mut Vec<u8>) {
    out.resize(out.len() + 2 * BLOCK, 0);
}

fn text(field: &[u8]) -> Result<&str, TarError> {
    let end = field.iter().position(|&b| b == 0).unwrap_or(field.len());
    core::str::from_utf8(&field[..end]).map_err(|_| TarError::Name)
}

pub struct Entries<'a> {
    rest: &'a [u8],
    done: bool,
}

pub fn entries(archive: &[u8]) -> Entries<'_> {
    Entries {
        rest: archive,
        done: false,
    }
}

impl<'a> Entries<'a> {
    fn read(&mut self) -> Result<Option<Entry<'a>>, TarError> {
        let header = self.rest.get(..BLOCK).ok_or(TarError::Truncated)?;
        if header.iter().all(|&b| b == 0) {
            return Ok(None);
        }
        if parse_octal(&header[CHECKSUM])? != checksum(header) {
            return Err(TarError::Checksum);
        }
        if &header[MAGIC][..5] != b"ustar" {
            return Err(TarError::Magic);
        }
        let size = usize::try_from(parse_octal(&header[SIZE])?).map_err(|_| TarError::Number)?;
        let mode = u32::try_from(parse_octal(&header[MODE])?).map_err(|_| TarError::Number)? & PERMISSIONS;
        let kind = match header[KIND] {
            FILE | 0 => Kind::File,
            DIRECTORY => Kind::Directory,
            other => return Err(TarError::Kind(other)),
        };
        let (prefix, name) = (text(&header[PREFIX])?, text(&header[NAME])?);
        let path = match prefix.is_empty() {
            true => String::from(name),
            false => alloc::format!("{prefix}/{name}"),
        };
        let padded = size.checked_next_multiple_of(BLOCK).ok_or(TarError::Number)?;
        let body = self.rest.get(BLOCK..).ok_or(TarError::Truncated)?;
        let data = body.get(..size).ok_or(TarError::Truncated)?;
        self.rest = body.get(padded..).ok_or(TarError::Truncated)?;
        Ok(Some(Entry { path, kind, mode, data }))
    }
}

impl<'a> Iterator for Entries<'a> {
    type Item = Result<Entry<'a>, TarError>;

    fn next(&mut self) -> Option<Self::Item> {
        if self.done {
            return None;
        }
        let item = self.read().transpose();
        if !matches!(item, Some(Ok(_))) {
            self.done = true;
        }
        item
    }
}
