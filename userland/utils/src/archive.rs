use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::io::{self, Read, Write};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

pub const BLOCK: usize = 512;
const NAME_BYTES: usize = 100;
const PREFIX_BYTES: usize = 155;
const OWNER_BYTES: usize = 32;
const EXTENDED_NAME: &[u8] = b"pax-header";
const EXTENDED_AT_MOST: u64 = 1 << 20;
const LARGEST_OCTAL_SIZE: u64 = 0o77_777_777_777;
const LARGEST_OCTAL_ID: u64 = 0o7_777_777;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    File,
    HardLink,
    SymbolicLink,
    Directory,
    Fifo,
    Device,
}

#[derive(Clone, Debug)]
pub struct Entry {
    pub path: PathBuf,
    pub kind: Kind,
    pub mode: u32,
    pub uid: u32,
    pub gid: u32,
    pub owner: String,
    pub group: String,
    pub size: u64,
    pub modified: i64,
    pub link: PathBuf,
}

fn path(bytes: &[u8]) -> PathBuf {
    PathBuf::from(OsStr::from_bytes(bytes))
}

fn bytes(path: &Path) -> &[u8] {
    path.as_os_str().as_bytes()
}

fn invalid(text: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, text)
}

struct Field(usize, usize);

const NAME: Field = Field(0, NAME_BYTES);
const MODE: Field = Field(100, 8);
const UID: Field = Field(108, 8);
const GID: Field = Field(116, 8);
const SIZE: Field = Field(124, 12);
const MODIFIED: Field = Field(136, 12);
const CHECKSUM: Field = Field(148, 8);
const KIND: usize = 156;
const LINK: Field = Field(157, NAME_BYTES);
const MAGIC: Field = Field(257, 8);
const OWNER: Field = Field(265, OWNER_BYTES);
const GROUP: Field = Field(297, OWNER_BYTES);
const PREFIX: Field = Field(345, PREFIX_BYTES);
const USTAR: &[u8; 8] = b"ustar\x0000";

struct Header([u8; BLOCK]);

impl Header {
    fn field(&self, field: &Field) -> &[u8] {
        &self.0[field.0..field.0 + field.1]
    }

    fn text(&self, field: &Field) -> &[u8] {
        let all = self.field(field);
        &all[..all.iter().position(|&b| b == 0).unwrap_or(all.len())]
    }

    fn number(&self, field: &Field) -> io::Result<u64> {
        let all = self.field(field);
        if all[0] & 0x80 != 0 {
            let first = u64::from(all[0] & 0x7f);
            return all[1..]
                .iter()
                .try_fold(first, |n, &b| n.checked_mul(256)?.checked_add(u64::from(b)))
                .ok_or_else(|| invalid("a number in the archive is too large"));
        }
        let shown = std::str::from_utf8(self.text(field)).unwrap_or("?").trim();
        match shown.is_empty() {
            true => Ok(0),
            false => u64::from_str_radix(shown, 8).map_err(|_| invalid("damaged archive header")),
        }
    }

    fn sum(&self) -> u64 {
        let at_checksum = CHECKSUM.0..CHECKSUM.0 + CHECKSUM.1;
        let counted = self.0.iter().enumerate().map(|(i, &b)| match at_checksum.contains(&i) {
            true => u64::from(b' '),
            false => u64::from(b),
        });
        counted.sum()
    }

    fn put(&mut self, field: &Field, value: &[u8]) {
        let count = value.len().min(field.1);
        self.0[field.0..field.0 + count].copy_from_slice(&value[..count]);
    }

    fn put_number(&mut self, field: &Field, value: u64) {
        let digits = field.1 - 1;
        self.put(field, format!("{value:0digits$o}\0").as_bytes());
    }

    fn is_empty(&self) -> bool {
        self.0.iter().all(|&b| b == 0)
    }
}

pub struct Reader<R> {
    source: R,
    pending: u64,
}

type Extended = BTreeMap<Vec<u8>, Vec<u8>>;

fn extended_records(mut data: &[u8], out: &mut Extended) -> io::Result<()> {
    let damaged = || invalid("damaged extended header");
    while !data.is_empty() {
        let space = data.iter().position(|&b| b == b' ').ok_or_else(damaged)?;
        let length: usize = std::str::from_utf8(&data[..space])
            .ok()
            .and_then(|t| t.parse().ok())
            .ok_or_else(damaged)?;
        let record = data.get(space + 1..length).ok_or_else(damaged)?;
        let record = record.strip_suffix(b"\n").ok_or_else(damaged)?;
        let equals = record.iter().position(|&b| b == b'=').ok_or_else(damaged)?;
        out.insert(record[..equals].to_vec(), record[equals + 1..].to_vec());
        data = &data[length..];
    }
    Ok(())
}

fn whole_number<T: std::str::FromStr>(value: &[u8]) -> io::Result<T> {
    std::str::from_utf8(value)
        .ok()
        .and_then(|t| t.split('.').next())
        .and_then(|t| t.parse().ok())
        .ok_or_else(|| invalid("damaged extended header"))
}

fn apply(extended: &Extended, entry: &mut Entry) -> io::Result<()> {
    for (key, value) in extended {
        match key.as_slice() {
            b"path" => entry.path = path(value),
            b"linkpath" => entry.link = path(value),
            b"size" => entry.size = whole_number(value)?,
            b"mtime" => entry.modified = whole_number(value)?,
            b"uid" => entry.uid = whole_number(value)?,
            b"gid" => entry.gid = whole_number(value)?,
            b"uname" => entry.owner = String::from_utf8_lossy(value).into_owned(),
            b"gname" => entry.group = String::from_utf8_lossy(value).into_owned(),
            _ => {}
        }
    }
    Ok(())
}

impl<R: Read> Reader<R> {
    pub fn new(source: R) -> Self {
        Self { source, pending: 0 }
    }

    fn header(&mut self) -> io::Result<Option<Header>> {
        self.skip()?;
        let mut header = Header([0; BLOCK]);
        let mut got = 0;
        while got < BLOCK {
            match self.source.read(&mut header.0[got..])? {
                0 if got == 0 => return Ok(None),
                0 => return Err(invalid("the archive is cut short")),
                n => got += n,
            }
        }
        if header.is_empty() {
            return Ok(None);
        }
        if header.number(&CHECKSUM)? != header.sum() {
            return Err(invalid("this does not look like a tar archive"));
        }
        Ok(Some(header))
    }

    fn skip(&mut self) -> io::Result<()> {
        let left = std::mem::take(&mut self.pending);
        let skipped = io::copy(&mut self.source.by_ref().take(left), &mut io::sink())?;
        match skipped == left {
            true => Ok(()),
            false => Err(invalid("the archive is cut short")),
        }
    }

    fn small_body(&mut self, size: u64) -> io::Result<Vec<u8>> {
        if size > EXTENDED_AT_MOST {
            return Err(invalid("an extended header is too large"));
        }
        self.expect_body(size);
        let mut body = Vec::new();
        self.body(size, &mut body)?;
        Ok(body)
    }

    fn expect_body(&mut self, size: u64) {
        self.pending = size.next_multiple_of(BLOCK as u64);
    }

    pub fn body(&mut self, size: u64, out: &mut impl Write) -> io::Result<()> {
        let copied = io::copy(&mut self.source.by_ref().take(size), out)?;
        self.pending -= copied;
        match copied == size {
            true => Ok(()),
            false => Err(invalid("the archive is cut short")),
        }
    }

    pub fn next(&mut self) -> io::Result<Option<Entry>> {
        let mut extended = Extended::new();
        loop {
            let Some(header) = self.header()? else {
                return Ok(None);
            };
            let size = header.number(&SIZE)?;
            if size > i64::MAX as u64 {
                return Err(invalid("a file in the archive is too large"));
            }
            let trimmed = |mut name: Vec<u8>| {
                name.truncate(name.iter().position(|&b| b == 0).unwrap_or(name.len()));
                name
            };
            match header.0[KIND] {
                b'x' => {
                    let body = self.small_body(size)?;
                    extended_records(&body, &mut extended)?;
                }
                b'g' => {
                    self.small_body(size)?;
                }
                b'L' => {
                    let name = trimmed(self.small_body(size)?);
                    extended.insert(b"path".to_vec(), name);
                }
                b'K' => {
                    let name = trimmed(self.small_body(size)?);
                    extended.insert(b"linkpath".to_vec(), name);
                }
                _ => return self.entry(&header, size, &extended).map(Some),
            }
        }
    }

    fn entry(&mut self, header: &Header, size: u64, extended: &Extended) -> io::Result<Entry> {
        let is_ustar = header.field(&MAGIC).starts_with(b"ustar\0");
        let (prefix, name) = (header.text(&PREFIX), header.text(&NAME));
        let whole = match is_ustar && !prefix.is_empty() {
            true => [prefix, b"/", name].concat(),
            false => name.to_vec(),
        };
        let kind = match header.0[KIND] {
            0 | b'0' | b'7' if whole.ends_with(b"/") => Kind::Directory,
            0 | b'0' | b'7' => Kind::File,
            b'1' => Kind::HardLink,
            b'2' => Kind::SymbolicLink,
            b'3' | b'4' => Kind::Device,
            b'5' => Kind::Directory,
            b'6' => Kind::Fifo,
            _ => return Err(invalid("an unknown kind of entry in the archive")),
        };
        let mut entry = Entry {
            path: path(&whole),
            kind,
            mode: header.number(&MODE)? as u32 & 0o7777,
            uid: header.number(&UID)? as u32,
            gid: header.number(&GID)? as u32,
            owner: String::from_utf8_lossy(header.text(&OWNER)).into_owned(),
            group: String::from_utf8_lossy(header.text(&GROUP)).into_owned(),
            size,
            modified: header.number(&MODIFIED)? as i64,
            link: path(header.text(&LINK)),
        };
        apply(extended, &mut entry)?;
        if entry.size > i64::MAX as u64 {
            return Err(invalid("a file in the archive is too large"));
        }
        if kind != Kind::File {
            entry.size = 0;
        }
        self.expect_body(entry.size);
        Ok(entry)
    }
}

pub struct Writer<W> {
    target: W,
}

fn split_name(name: &[u8]) -> Option<(&[u8], &[u8])> {
    if name.len() <= NAME_BYTES {
        return Some((b"", name));
    }
    let slashes = (0..name.len()).filter(|&i| name[i] == b'/' && i > 0 && i + 1 < name.len());
    slashes
        .map(|i| (&name[..i], &name[i + 1..]))
        .find(|(prefix, rest)| prefix.len() <= PREFIX_BYTES && rest.len() <= NAME_BYTES)
}

fn record(key: &str, value: &[u8]) -> Vec<u8> {
    let body = key.len() + value.len() + 3;
    let mut length = body + 1;
    while length.to_string().len() + body != length {
        length = length.to_string().len() + body;
    }
    [format!("{length} {key}=").as_bytes(), value, b"\n"].concat()
}

const fn letter(kind: Kind) -> u8 {
    match kind {
        Kind::File => b'0',
        Kind::HardLink => b'1',
        Kind::SymbolicLink => b'2',
        Kind::Device => b'3',
        Kind::Directory => b'5',
        Kind::Fifo => b'6',
    }
}

impl<W: Write> Writer<W> {
    pub fn new(target: W) -> Self {
        Self { target }
    }

    fn write_header(&mut self, mut header: Header) -> io::Result<()> {
        header.put(&MAGIC, USTAR);
        let sum = header.sum();
        header.put(&CHECKSUM, format!("{sum:06o}\0 ").as_bytes());
        self.target.write_all(&header.0)
    }

    fn pad(&mut self, size: u64) -> io::Result<()> {
        let fill = size.next_multiple_of(BLOCK as u64) - size;
        self.target.write_all(&[0; BLOCK][..fill as usize])
    }

    fn write_extended(&mut self, records: &[u8]) -> io::Result<()> {
        let mut header = Header([0; BLOCK]);
        header.put(&NAME, EXTENDED_NAME);
        header.put_number(&MODE, 0o600);
        header.put_number(&UID, 0);
        header.put_number(&GID, 0);
        header.put_number(&SIZE, records.len() as u64);
        header.put_number(&MODIFIED, 0);
        header.0[KIND] = b'x';
        self.write_header(header)?;
        self.target.write_all(records)?;
        self.pad(records.len() as u64)
    }

    pub fn entry(&mut self, entry: &Entry, body: &mut impl Read) -> io::Result<()> {
        let mut extended = Vec::new();
        let mut header = Header([0; BLOCK]);
        let mut name = bytes(&entry.path).to_vec();
        if entry.kind == Kind::Directory && !name.ends_with(b"/") {
            name.push(b'/');
        }
        match split_name(&name) {
            Some((prefix, rest)) => {
                header.put(&PREFIX, prefix);
                header.put(&NAME, rest);
            }
            None => {
                header.put(&NAME, &name);
                extended.extend(record("path", &name));
            }
        }
        let link = bytes(&entry.link);
        header.put(&LINK, link);
        if link.len() > NAME_BYTES {
            extended.extend(record("linkpath", link));
        }
        let mut number = |field: &Field, key: &str, value: u64, most: u64| {
            header.put_number(field, if value > most { 0 } else { value });
            if value > most {
                extended.extend(record(key, value.to_string().as_bytes()));
            }
        };
        number(&UID, "uid", u64::from(entry.uid), LARGEST_OCTAL_ID);
        number(&GID, "gid", u64::from(entry.gid), LARGEST_OCTAL_ID);
        number(&SIZE, "size", entry.size, LARGEST_OCTAL_SIZE);
        let modified = u64::try_from(entry.modified).unwrap_or(0);
        number(&MODIFIED, "mtime", modified, LARGEST_OCTAL_SIZE);
        header.put_number(&MODE, u64::from(entry.mode));
        header.put(
            &OWNER,
            &entry.owner.as_bytes()[..entry.owner.len().min(OWNER_BYTES - 1)],
        );
        header.put(
            &GROUP,
            &entry.group.as_bytes()[..entry.group.len().min(OWNER_BYTES - 1)],
        );
        header.0[KIND] = letter(entry.kind);
        if !extended.is_empty() {
            self.write_extended(&extended)?;
        }
        self.write_header(header)?;
        let copied = io::copy(&mut body.take(entry.size), &mut self.target)?;
        io::copy(&mut io::repeat(0).take(entry.size - copied), &mut self.target)?;
        self.pad(entry.size)?;
        match copied == entry.size {
            true => Ok(()),
            false => Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "file shrank while it was archived",
            )),
        }
    }

    pub fn finish(mut self) -> io::Result<()> {
        self.target.write_all(&[0; 2 * BLOCK])?;
        self.target.flush()
    }
}
