use alloc::vec::Vec;

use super::threads::Variable;
use crate::image::ProgramHeader;

pub const PT_LOAD: u32 = 1;
pub const PT_DYNAMIC: u32 = 2;
pub const PT_TLS: u32 = 7;
pub const PT_GNU_RELRO: u32 = 0x6474_e552;
pub const PF_X: u32 = 1;
pub const PF_W: u32 = 2;
pub const PF_R: u32 = 4;
pub const ET_DYN: u16 = 3;
pub const HEADER_BYTES: usize = 64;
pub const SEGMENT_BYTES: usize = 56;
pub const MAX_SEGMENTS: usize = 64;

#[cfg(target_arch = "x86_64")]
pub const MACHINE: u16 = 62;
#[cfg(target_arch = "aarch64")]
pub const MACHINE: u16 = 183;
#[cfg(target_arch = "riscv64")]
pub const MACHINE: u16 = 243;

const MAGIC: [u8; 4] = [0x7f, b'E', b'L', b'F'];
const CLASS_64: u8 = 2;
const LITTLE_ENDIAN: u8 = 1;

const DT_NULL: u64 = 0;
const DT_NEEDED: u64 = 1;
const DT_PLTRELSZ: u64 = 2;
const DT_HASH: u64 = 4;
const DT_STRTAB: u64 = 5;
const DT_SYMTAB: u64 = 6;
const DT_RELA: u64 = 7;
const DT_RELASZ: u64 = 8;
const DT_RELAENT: u64 = 9;
const DT_STRSZ: u64 = 10;
const DT_SYMENT: u64 = 11;
const DT_INIT: u64 = 12;
const DT_FINI: u64 = 13;
const DT_SONAME: u64 = 14;
const DT_REL: u64 = 17;
const DT_PLTREL: u64 = 20;
const DT_TEXTREL: u64 = 22;
const DT_JMPREL: u64 = 23;
const DT_INIT_ARRAY: u64 = 25;
const DT_FINI_ARRAY: u64 = 26;
const DT_INIT_ARRAYSZ: u64 = 27;
const DT_FINI_ARRAYSZ: u64 = 28;
const DT_FLAGS: u64 = 30;
const DT_RELRSZ: u64 = 35;
const DT_RELR: u64 = 36;
const DT_RELRENT: u64 = 37;
const DT_GNU_HASH: u64 = 0x6fff_fef5;
const DF_TEXTREL: u64 = 0x4;
const DF_STATIC_TLS: u64 = 0x10;
const RELA_ENTRY: u64 = 24;
const SYMBOL_ENTRY: u64 = 24;
const WORD: u64 = 8;
const MAX_DYNAMIC: usize = 4096;

pub const SYMBOL_BYTES: usize = 24;
pub const SHN_UNDEF: u16 = 0;
pub const SHN_ABS: u16 = 0xfff1;
pub const STB_LOCAL: u8 = 0;
pub const STB_WEAK: u8 = 2;
pub const STT_TLS: u8 = 6;
pub const STT_GNU_IFUNC: u8 = 10;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Problem {
    NotElf,
    WrongMachine,
    NotShared,
    BadLayout,
    BadDynamic,
    StaticThreadLocal,
    TextRelocations,
    WritableCode,
    SharedPage,
    NoExecute,
    ThreadStorage,
    NoEntry,
}

impl Problem {
    pub const fn text(self) -> &'static str {
        match self {
            Self::NotElf => "not a 64-bit little-endian ELF file",
            Self::WrongMachine => "built for another processor",
            Self::NotShared => "not a shared object",
            Self::BadLayout => "malformed program headers",
            Self::BadDynamic => "malformed dynamic section",
            Self::StaticThreadLocal => "thread-local variables with the initial-exec model are not supported",
            Self::TextRelocations => "text relocations are not allowed (W^X)",
            Self::WritableCode => "a segment is both writable and executable",
            Self::SharedPage => "two segments with different access share a page",
            Self::NoExecute => "the file system is mounted noexec",
            Self::ThreadStorage => "the thread-local data of the program does not fit",
            Self::NoEntry => "not an executable: no entry point",
        }
    }
}

fn u16_at(bytes: &[u8], at: usize) -> u16 {
    u16::from_le_bytes([bytes[at], bytes[at + 1]])
}

fn u32_at(bytes: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]])
}

fn u64_at(bytes: &[u8], at: usize) -> u64 {
    let mut word = [0; 8];
    word.copy_from_slice(&bytes[at..at + 8]);
    u64::from_le_bytes(word)
}

#[derive(Clone, Copy, Debug)]
pub struct Header {
    pub entry: u64,
    pub segments_at: u64,
    pub segment_count: usize,
}

impl Header {
    pub fn parse(bytes: &[u8; HEADER_BYTES]) -> Result<Self, Problem> {
        if bytes[..4] != MAGIC || bytes[4] != CLASS_64 || bytes[5] != LITTLE_ENDIAN {
            return Err(Problem::NotElf);
        }
        if u16_at(bytes, 18) != MACHINE {
            return Err(Problem::WrongMachine);
        }
        if u16_at(bytes, 16) != ET_DYN {
            return Err(Problem::NotShared);
        }
        let count = usize::from(u16_at(bytes, 56));
        if usize::from(u16_at(bytes, 54)) != SEGMENT_BYTES || count == 0 || count > MAX_SEGMENTS {
            return Err(Problem::BadLayout);
        }
        Ok(Self {
            entry: u64_at(bytes, 24),
            segments_at: u64_at(bytes, 32),
            segment_count: count,
        })
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Segment {
    pub kind: u32,
    pub flags: u32,
    pub offset: u64,
    pub vaddr: u64,
    pub file_bytes: u64,
    pub memory_bytes: u64,
    pub align: u64,
}

impl Segment {
    pub fn parse(bytes: &[u8]) -> Self {
        Self {
            kind: u32_at(bytes, 0),
            flags: u32_at(bytes, 4),
            offset: u64_at(bytes, 8),
            vaddr: u64_at(bytes, 16),
            file_bytes: u64_at(bytes, 32),
            memory_bytes: u64_at(bytes, 40),
            align: u64_at(bytes, 48),
        }
    }

    pub fn end(&self) -> Option<u64> {
        self.vaddr.checked_add(self.memory_bytes)
    }
}

impl From<&ProgramHeader> for Segment {
    fn from(h: &ProgramHeader) -> Self {
        Self {
            kind: h.kind,
            flags: h.flags,
            offset: h.offset,
            vaddr: h.vaddr,
            file_bytes: h.file_size,
            memory_bytes: h.memory_size,
            align: h.align,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Region {
    pub start: usize,
    pub end: usize,
}

impl Region {
    pub const fn contains(&self, at: usize, bytes: usize) -> bool {
        match at.checked_add(bytes) {
            Some(end) => at >= self.start && end <= self.end,
            None => false,
        }
    }

    pub fn word(&self, at: usize) -> Option<u64> {
        self.contains(at, 8)
            .then(|| unsafe { core::ptr::read_unaligned(at as *const u64) })
    }

    pub fn half(&self, at: usize) -> Option<u32> {
        self.contains(at, 4)
            .then(|| unsafe { core::ptr::read_unaligned(at as *const u32) })
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Table {
    pub start: usize,
    pub bytes: usize,
}

impl Table {
    pub fn entries(&self, size: usize) -> impl Iterator<Item = usize> {
        (self.start..self.start + self.bytes - self.bytes % size).step_by(size)
    }
}

#[derive(Clone, Copy, Debug)]
pub enum Hash {
    Gnu(usize),
    Sysv(usize),
    Missing,
}

#[derive(Clone, Debug)]
pub struct Dynamic {
    pub strings: Table,
    pub symbols: usize,
    pub hash: Hash,
    pub rela: Table,
    pub plt: Table,
    pub relr: Table,
    pub init: Option<usize>,
    pub fini: Option<usize>,
    pub init_array: Table,
    pub fini_array: Table,
    pub needed: Vec<usize>,
    pub soname: Option<usize>,
}

struct Raw {
    tag: u64,
    value: u64,
}

fn entries(region: Region, at: usize) -> Result<Vec<Raw>, Problem> {
    let mut found = Vec::new();
    for index in 0..MAX_DYNAMIC {
        let entry = at + index * 16;
        let tag = region.word(entry).ok_or(Problem::BadDynamic)?;
        let value = region.word(entry + 8).ok_or(Problem::BadDynamic)?;
        if tag == DT_NULL {
            return Ok(found);
        }
        found.push(Raw { tag, value });
    }
    Err(Problem::BadDynamic)
}

impl Dynamic {
    pub fn parse(region: Region, at: usize, bias: usize) -> Result<Self, Problem> {
        let mut d = Self {
            strings: Table::default(),
            symbols: 0,
            hash: Hash::Missing,
            rela: Table::default(),
            plt: Table::default(),
            relr: Table::default(),
            init: None,
            fini: None,
            init_array: Table::default(),
            fini_array: Table::default(),
            needed: Vec::new(),
            soname: None,
        };
        let address = |value: u64| {
            let at = bias.wrapping_add(value as usize);
            region.contains(at, 1).then_some(at).ok_or(Problem::BadDynamic)
        };
        let mut plt_is_rela = true;
        for Raw { tag, value } in entries(region, at)? {
            let bytes = value as usize;
            match tag {
                DT_NEEDED => d.needed.push(bytes),
                DT_SONAME => d.soname = Some(bytes),
                DT_STRTAB => d.strings.start = address(value)?,
                DT_STRSZ => d.strings.bytes = bytes,
                DT_SYMTAB => d.symbols = address(value)?,
                DT_SYMENT if value != SYMBOL_ENTRY => return Err(Problem::BadDynamic),
                DT_HASH if !matches!(d.hash, Hash::Gnu(_)) => d.hash = Hash::Sysv(address(value)?),
                DT_GNU_HASH => d.hash = Hash::Gnu(address(value)?),
                DT_RELA => d.rela.start = address(value)?,
                DT_RELASZ => d.rela.bytes = bytes,
                DT_RELAENT if value != RELA_ENTRY => return Err(Problem::BadDynamic),
                DT_JMPREL => d.plt.start = address(value)?,
                DT_PLTRELSZ => d.plt.bytes = bytes,
                DT_PLTREL => plt_is_rela = value == DT_RELA,
                DT_RELR => d.relr.start = address(value)?,
                DT_RELRSZ => d.relr.bytes = bytes,
                DT_RELRENT if value != WORD => return Err(Problem::BadDynamic),
                DT_INIT => d.init = Some(address(value)?),
                DT_FINI => d.fini = Some(address(value)?),
                DT_INIT_ARRAY => d.init_array.start = address(value)?,
                DT_INIT_ARRAYSZ => d.init_array.bytes = bytes,
                DT_FINI_ARRAY => d.fini_array.start = address(value)?,
                DT_FINI_ARRAYSZ => d.fini_array.bytes = bytes,
                DT_TEXTREL => return Err(Problem::TextRelocations),
                DT_FLAGS if value & DF_TEXTREL != 0 => return Err(Problem::TextRelocations),
                DT_FLAGS if value & DF_STATIC_TLS != 0 => return Err(Problem::StaticThreadLocal),
                DT_REL => return Err(Problem::BadDynamic),
                _ => {}
            }
        }
        let tables = [d.strings, d.rela, d.plt, d.relr, d.init_array, d.fini_array];
        let fits = tables
            .iter()
            .all(|t| t.bytes == 0 || (t.start != 0 && region.contains(t.start, t.bytes)));
        if !plt_is_rela || !fits || (d.symbols != 0 && d.strings.bytes == 0) {
            return Err(Problem::BadDynamic);
        }
        Ok(d)
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Symbol {
    pub name: u32,
    pub info: u8,
    pub section: u16,
    pub value: u64,
}

impl Symbol {
    pub const fn binding(&self) -> u8 {
        self.info >> 4
    }

    pub const fn kind(&self) -> u8 {
        self.info & 0xf
    }

    pub const fn defined(&self) -> bool {
        self.section != SHN_UNDEF
    }
}

#[derive(Clone, Copy, Debug)]
pub enum Definition {
    Address(usize),
    ThreadLocal(Variable),
}

#[derive(Clone, Copy, Debug)]
pub struct Symbols {
    pub region: Region,
    pub bias: usize,
    pub table: usize,
    pub strings: Table,
    pub hash: Hash,
}

fn sysv_hash(name: &[u8]) -> u32 {
    name.iter().fold(0u32, |h, &c| {
        let h = (h << 4).wrapping_add(u32::from(c));
        let high = h & 0xf000_0000;
        (h ^ (high >> 24)) & !high
    })
}

fn gnu_hash(name: &[u8]) -> u32 {
    name.iter()
        .fold(5381u32, |h, &c| h.wrapping_mul(33).wrapping_add(u32::from(c)))
}

impl Symbols {
    pub fn symbol(&self, index: usize) -> Option<Symbol> {
        let at = self.table.checked_add(index.checked_mul(SYMBOL_BYTES)?)?;
        if !self.region.contains(at, SYMBOL_BYTES) {
            return None;
        }
        let bytes = unsafe { core::slice::from_raw_parts(at as *const u8, SYMBOL_BYTES) };
        Some(Symbol {
            name: u32_at(bytes, 0),
            info: bytes[4],
            section: u16_at(bytes, 6),
            value: u64_at(bytes, 8),
        })
    }

    pub fn name(&self, offset: u32) -> Option<&'static [u8]> {
        let offset = offset as usize;
        if offset >= self.strings.bytes {
            return None;
        }
        let start = self.strings.start + offset;
        let rest = unsafe { core::slice::from_raw_parts(start as *const u8, self.strings.bytes - offset) };
        rest.iter().position(|&b| b == 0).map(|end| &rest[..end])
    }

    pub fn definition(&self, symbol: &Symbol, module: usize) -> Definition {
        match symbol.kind() {
            STT_TLS => Definition::ThreadLocal(Variable {
                module,
                offset: symbol.value as usize,
            }),
            _ => Definition::Address(self.address(symbol)),
        }
    }

    pub fn address(&self, symbol: &Symbol) -> usize {
        match symbol.section {
            SHN_ABS => symbol.value as usize,
            _ => self.bias.wrapping_add(symbol.value as usize),
        }
    }

    fn matches(&self, index: usize, name: &[u8]) -> Option<Symbol> {
        let symbol = self.symbol(index)?;
        let usable = symbol.defined() && symbol.binding() != STB_LOCAL;
        (usable && self.name(symbol.name) == Some(name)).then_some(symbol)
    }

    pub fn find(&self, name: &[u8]) -> Option<Symbol> {
        match self.hash {
            Hash::Gnu(at) => self.find_gnu(at, name),
            Hash::Sysv(at) => self.find_sysv(at, name),
            Hash::Missing => None,
        }
    }

    fn find_sysv(&self, at: usize, name: &[u8]) -> Option<Symbol> {
        let buckets = self.region.half(at)? as usize;
        let chains = self.region.half(at + 4)? as usize;
        if buckets == 0 {
            return None;
        }
        let mut index = self.region.half(at + 8 + 4 * (sysv_hash(name) as usize % buckets))? as usize;
        for _ in 0..chains {
            if index == 0 || index >= chains {
                return None;
            }
            if let Some(found) = self.matches(index, name) {
                return Some(found);
            }
            index = self.region.half(at + 8 + 4 * buckets + 4 * index)? as usize;
        }
        None
    }

    fn find_gnu(&self, at: usize, name: &[u8]) -> Option<Symbol> {
        let buckets = self.region.half(at)? as usize;
        let offset = self.region.half(at + 4)? as usize;
        let blooms = self.region.half(at + 8)? as usize;
        let shift = self.region.half(at + 12)?;
        if buckets == 0 || blooms == 0 || shift >= 64 {
            return None;
        }
        let hash = gnu_hash(name);
        let bloom = self.region.word(at + 16 + 8 * ((hash as usize / 64) % blooms))?;
        let mask = (1u64 << (hash % 64)) | (1u64 << ((hash >> shift) % 64));
        if bloom & mask != mask {
            return None;
        }
        let bucket_table = at + 16 + 8 * blooms;
        let chain_table = bucket_table + 4 * buckets;
        let mut index = self.region.half(bucket_table + 4 * (hash as usize % buckets))? as usize;
        if index < offset {
            return None;
        }
        loop {
            let link = self.region.half(chain_table + 4 * (index - offset))?;
            if link | 1 == hash | 1
                && let Some(found) = self.matches(index, name)
            {
                return Some(found);
            }
            if link & 1 != 0 {
                return None;
            }
            index += 1;
        }
    }

    pub fn count(&self) -> usize {
        match self.hash {
            Hash::Sysv(at) => self.region.half(at + 4).unwrap_or(0) as usize,
            Hash::Gnu(at) => self.gnu_count(at).unwrap_or(0),
            Hash::Missing => 0,
        }
    }

    fn gnu_count(&self, at: usize) -> Option<usize> {
        let buckets = self.region.half(at)? as usize;
        let offset = self.region.half(at + 4)? as usize;
        let blooms = self.region.half(at + 8)? as usize;
        let bucket_table = at + 16 + 8 * blooms;
        let chain_table = bucket_table + 4 * buckets;
        let last = (0..buckets)
            .filter_map(|b| self.region.half(bucket_table + 4 * b))
            .max()? as usize;
        if last < offset {
            return Some(offset);
        }
        let mut index = last;
        while self.region.half(chain_table + 4 * (index - offset))? & 1 == 0 {
            index += 1;
        }
        Some(index + 1)
    }
}
