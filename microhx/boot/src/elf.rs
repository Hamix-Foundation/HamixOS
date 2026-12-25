use core::ops::Range;

pub const PT_LOAD: u32 = 1;
pub const PT_DYNAMIC: u32 = 2;
pub const PT_TLS: u32 = 7;
pub const PT_GNU_RELRO: u32 = 0x6474_e552;

pub const PF_X: u32 = 1;
pub const PF_W: u32 = 2;

pub const EM_X86_64: u16 = 62;
pub const EM_AARCH64: u16 = 183;
pub const EM_RISCV: u16 = 243;

const HEADER_SIZE: usize = 64;
const PHDR_SIZE: usize = 56;
const DYN_SIZE: usize = 16;
pub const RELA_SIZE: usize = 24;

const DT_NULL: u64 = 0;
const DT_RELA: u64 = 7;
const DT_RELASZ: u64 = 8;
const DT_RELAENT: u64 = 9;
const DT_REL: u64 = 17;
const DT_RELR: u64 = 36;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Invalid {
    Header,
    ProgramHeaders,
    Segment,
    Dynamic,
    Relocations,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ProgramHeader {
    pub kind: u32,
    pub flags: u32,
    pub offset: usize,
    pub vaddr: usize,
    pub filesz: usize,
    pub memsz: usize,
    pub align: usize,
}

impl ProgramHeader {
    pub const fn writable(&self) -> bool {
        self.flags & PF_W != 0
    }

    pub const fn executable(&self) -> bool {
        self.flags & PF_X != 0
    }

    pub const fn end(&self) -> usize {
        self.vaddr + self.memsz
    }

    fn fits(&self, file_len: usize) -> bool {
        self.filesz <= self.memsz
            && self.offset.checked_add(self.filesz).is_some_and(|end| end <= file_len)
            && self.vaddr.checked_add(self.memsz).is_some()
    }

    fn file_offset(&self, vaddr: usize, len: usize) -> Option<usize> {
        let delta = vaddr.checked_sub(self.vaddr)?;
        (delta.checked_add(len)? <= self.filesz).then_some(self.offset + delta)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rela {
    pub offset: usize,
    pub kind: u32,
    pub addend: usize,
}

fn u16_at(d: &[u8], o: usize) -> Option<u16> {
    Some(u16::from_le_bytes(d.get(o..o.checked_add(2)?)?.try_into().ok()?))
}

fn u32_at(d: &[u8], o: usize) -> Option<u32> {
    Some(u32::from_le_bytes(d.get(o..o.checked_add(4)?)?.try_into().ok()?))
}

fn u64_at(d: &[u8], o: usize) -> Option<u64> {
    Some(u64::from_le_bytes(d.get(o..o.checked_add(8)?)?.try_into().ok()?))
}

fn word_at(d: &[u8], o: usize) -> Option<usize> {
    u64_at(d, o).and_then(|w| usize::try_from(w).ok())
}

#[derive(Clone, Copy)]
pub struct Elf<'a> {
    data: &'a [u8],
    pub entry: usize,
    pub machine: u16,
    phoff: usize,
    phentsize: usize,
    phnum: usize,
}

impl<'a> Elf<'a> {
    pub fn parse(data: &'a [u8]) -> Result<Self, Invalid> {
        Self::parse_headers(data, data.len())
    }

    pub fn parse_headers(data: &'a [u8], file_len: usize) -> Result<Self, Invalid> {
        if data.len() < HEADER_SIZE || &data[..4] != b"\x7fELF" || data[4] != 2 || data[5] != 1 {
            return Err(Invalid::Header);
        }
        let field = |o| word_at(data, o).ok_or(Invalid::Header);
        let half = |o| u16_at(data, o).map(usize::from).ok_or(Invalid::Header);
        let elf = Self {
            data,
            entry: field(24)?,
            machine: u16_at(data, 18).ok_or(Invalid::Header)?,
            phoff: field(32)?,
            phentsize: half(54)?,
            phnum: half(56)?,
        };
        let table_end = elf
            .phentsize
            .checked_mul(elf.phnum)
            .and_then(|t| t.checked_add(elf.phoff))
            .ok_or(Invalid::ProgramHeaders)?;
        if elf.phentsize < PHDR_SIZE || table_end > data.len() {
            return Err(Invalid::ProgramHeaders);
        }
        if !elf.loads().all(|s| s.fits(file_len)) {
            return Err(Invalid::Segment);
        }
        Ok(elf)
    }

    pub fn program_headers(&self) -> impl Iterator<Item = ProgramHeader> + '_ {
        (0..self.phnum).filter_map(move |i| {
            let p = self.phoff + i * self.phentsize;
            let d = self.data;
            Some(ProgramHeader {
                kind: u32_at(d, p)?,
                flags: u32_at(d, p + 4)?,
                offset: word_at(d, p + 8)?,
                vaddr: word_at(d, p + 16)?,
                filesz: word_at(d, p + 32)?,
                memsz: word_at(d, p + 40)?,
                align: word_at(d, p + 48)?,
            })
        })
    }

    pub fn loads(&self) -> impl Iterator<Item = ProgramHeader> + '_ {
        self.program_headers().filter(|p| p.kind == PT_LOAD)
    }

    pub fn find(&self, kind: u32) -> Option<ProgramHeader> {
        self.program_headers().find(|p| p.kind == kind)
    }

    pub fn bytes(&self, offset: usize, len: usize) -> Option<&'a [u8]> {
        self.data.get(offset..offset.checked_add(len)?)
    }

    fn backed(&self, vaddr: usize, len: usize) -> bool {
        self.loads().any(|s| s.file_offset(vaddr, len).is_some())
    }

    pub fn relocation_table(&self, loaded: &[u8], base: usize) -> Result<Range<usize>, Invalid> {
        let Some(dynamic) = self.find(PT_DYNAMIC) else {
            return Ok(0..0);
        };
        let table = dynamic
            .vaddr
            .checked_sub(base)
            .filter(|_| self.backed(dynamic.vaddr, dynamic.filesz))
            .and_then(|start| loaded.get(start..start.checked_add(dynamic.filesz)?))
            .ok_or(Invalid::Dynamic)?;
        let (mut start, mut size, mut entry) = (None, 0, RELA_SIZE);
        let mut terminated = false;
        for e in table.as_chunks::<DYN_SIZE>().0 {
            let (tag, value) = (
                u64_at(e, 0).ok_or(Invalid::Dynamic)?,
                word_at(e, 8).ok_or(Invalid::Dynamic)?,
            );
            match tag {
                DT_NULL => {
                    terminated = true;
                    break;
                }
                DT_RELA => start = Some(value),
                DT_RELASZ => size = value,
                DT_RELAENT => entry = value,
                DT_REL | DT_RELR => return Err(Invalid::Relocations),
                _ => {}
            }
        }
        if !terminated || entry != RELA_SIZE || !size.is_multiple_of(RELA_SIZE) {
            return Err(Invalid::Dynamic);
        }
        match start {
            None if size == 0 => Ok(0..0),
            None => Err(Invalid::Dynamic),
            Some(va) => va
                .checked_sub(base)
                .filter(|_| self.backed(va, size))
                .map(|at| at..at + size)
                .filter(|table| table.end <= loaded.len())
                .ok_or(Invalid::Relocations),
        }
    }
}

pub fn rela(e: &[u8; RELA_SIZE]) -> Rela {
    let (words, _) = e.as_chunks::<8>();
    let word = |i: usize| u64::from_le_bytes(words[i]);
    Rela {
        offset: word(0) as usize,
        kind: word(1) as u32,
        addend: word(2) as usize,
    }
}

pub const fn relative_type(machine: u16) -> Option<u32> {
    match machine {
        EM_X86_64 => Some(8),
        EM_AARCH64 => Some(1027),
        EM_RISCV => Some(3),
        _ => None,
    }
}
