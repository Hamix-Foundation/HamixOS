pub const MAGIC: &[u8; 6] = b"070701";
pub const HEADER_SIZE: usize = 110;
pub const TRAILER: &str = "TRAILER!!!";
pub const ALIGN: usize = 4;
pub const MODE_TYPE_MASK: u32 = 0o170000;
pub const MODE_REGULAR: u32 = 0o100000;
pub const MODE_DIRECTORY: u32 = 0o040000;
pub const MODE_SYMLINK: u32 = 0o120000;

const FIELD_LEN: usize = 8;
const FIELD_INODE: usize = 0;
const FIELD_MODE: usize = 1;
const FIELD_UID: usize = 2;
const FIELD_GID: usize = 3;
const FIELD_LINKS: usize = 4;
const FIELD_FILESIZE: usize = 6;
const FIELD_NAMESIZE: usize = 11;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Invalid {
    Magic,
    Field,
    Name,
    Truncated,
    NoTrailer,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Entry<'a> {
    pub name: &'a str,
    pub mode: u32,
    pub uid: u32,
    pub gid: u32,
    pub inode: u32,
    pub links: u32,
    pub data: &'a [u8],
}

impl Entry<'_> {
    pub fn is_regular(&self) -> bool {
        self.mode & MODE_TYPE_MASK == MODE_REGULAR
    }

    pub fn is_directory(&self) -> bool {
        self.mode & MODE_TYPE_MASK == MODE_DIRECTORY
    }

    pub fn is_symlink(&self) -> bool {
        self.mode & MODE_TYPE_MASK == MODE_SYMLINK
    }

    fn is_link_without_data(&self) -> bool {
        self.is_regular() && self.links > 1 && self.data.is_empty()
    }
}

#[derive(Clone, Copy)]
pub struct Archive<'a> {
    bytes: &'a [u8],
}

fn hex(field: &[u8]) -> Result<u32, Invalid> {
    field.iter().try_fold(0u32, |acc, &c| {
        let digit = (c as char).to_digit(16).ok_or(Invalid::Field)?;
        Ok(acc << 4 | digit)
    })
}

fn padded(len: usize) -> Option<usize> {
    len.checked_next_multiple_of(ALIGN)
}

impl<'a> Archive<'a> {
    pub const fn new(bytes: &'a [u8]) -> Self {
        Self { bytes }
    }

    pub fn entries(&self) -> Entries<'a> {
        Entries {
            rest: self.bytes,
            done: false,
        }
    }

    pub fn find(&self, path: &str) -> Result<Option<Entry<'a>>, Invalid> {
        for entry in self.entries() {
            let entry = entry?;
            if entry.name.trim_start_matches("./").trim_start_matches('/') == path.trim_start_matches('/') {
                return self.resolve(entry).map(Some);
            }
        }
        Ok(None)
    }

    pub fn resolve(&self, entry: Entry<'a>) -> Result<Entry<'a>, Invalid> {
        if !entry.is_link_without_data() {
            return Ok(entry);
        }
        for other in self.entries() {
            let other = other?;
            if other.inode == entry.inode && other.is_regular() && !other.data.is_empty() {
                return Ok(Entry {
                    data: other.data,
                    ..entry
                });
            }
        }
        Ok(entry)
    }

    pub fn validate(&self) -> Result<usize, Invalid> {
        self.entries().try_fold(0, |n, e| e.map(|_| n + 1))
    }
}

pub struct Entries<'a> {
    rest: &'a [u8],
    done: bool,
}

impl<'a> Entries<'a> {
    fn field(header: &[u8], index: usize) -> Result<u32, Invalid> {
        let at = MAGIC.len() + index * FIELD_LEN;
        hex(&header[at..at + FIELD_LEN])
    }

    fn parse(&mut self) -> Result<Option<Entry<'a>>, Invalid> {
        let bytes = self.rest;
        if bytes.is_empty() {
            return Err(Invalid::NoTrailer);
        }
        let header = bytes.get(..HEADER_SIZE).ok_or(Invalid::Truncated)?;
        if &header[..MAGIC.len()] != MAGIC {
            return Err(Invalid::Magic);
        }
        let mode = Self::field(header, FIELD_MODE)?;
        let inode = Self::field(header, FIELD_INODE)?;
        let uid = Self::field(header, FIELD_UID)?;
        let gid = Self::field(header, FIELD_GID)?;
        let links = Self::field(header, FIELD_LINKS)?;
        let size = Self::field(header, FIELD_FILESIZE)? as usize;
        let name_size = Self::field(header, FIELD_NAMESIZE)? as usize;
        if name_size == 0 {
            return Err(Invalid::Name);
        }
        let name_end = HEADER_SIZE.checked_add(name_size).ok_or(Invalid::Truncated)?;
        let raw = bytes.get(HEADER_SIZE..name_end).ok_or(Invalid::Truncated)?;
        let (last, name) = raw.split_last().ok_or(Invalid::Name)?;
        if *last != 0 || name.contains(&0) {
            return Err(Invalid::Name);
        }
        let name = core::str::from_utf8(name).map_err(|_| Invalid::Name)?;
        let data_start = padded(name_end).ok_or(Invalid::Truncated)?;
        let data_end = data_start.checked_add(size).ok_or(Invalid::Truncated)?;
        let data = bytes.get(data_start..data_end).ok_or(Invalid::Truncated)?;
        let next = padded(data_end).ok_or(Invalid::Truncated)?.min(bytes.len());
        self.rest = &bytes[next..];
        if name == TRAILER {
            self.done = true;
            return Ok(None);
        }
        Ok(Some(Entry {
            name,
            mode,
            uid,
            gid,
            inode,
            links,
            data,
        }))
    }
}

impl<'a> Iterator for Entries<'a> {
    type Item = Result<Entry<'a>, Invalid>;

    fn next(&mut self) -> Option<Self::Item> {
        if self.done {
            return None;
        }
        match self.parse() {
            Ok(entry) => entry.map(Ok),
            Err(e) => {
                self.done = true;
                Some(Err(e))
            }
        }
    }
}
