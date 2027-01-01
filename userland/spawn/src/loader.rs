use alloc::vec::Vec;

use hxrt::space::{LARGE_PAGE_SIZE, PAGE_SIZE};
use hxrt::sys::abi::Error;
use microhx_boot::elf::{self, Elf, PT_GNU_RELRO, PT_TLS, RELA_SIZE};

#[cfg(target_arch = "x86_64")]
const MACHINE: u16 = elf::EM_X86_64;
#[cfg(target_arch = "aarch64")]
const MACHINE: u16 = elf::EM_AARCH64;
#[cfg(target_arch = "riscv64")]
const MACHINE: u16 = elf::EM_RISCV;

const PT_INTERP: u32 = 3;
pub const INTERPRETER: &[u8] = b"/lib/ld-hamix.so.1";

const WORD: usize = size_of::<usize>();
const HEADERS_MAX: usize = PAGE_SIZE;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LoadError {
    Read,
    Elf(elf::Invalid),
    Machine,
    Layout,
    WriteExecute,
    Relocation,
    Kernel(Error),
}

impl From<elf::Invalid> for LoadError {
    fn from(e: elf::Invalid) -> Self {
        Self::Elf(e)
    }
}

impl From<Error> for LoadError {
    fn from(e: Error) -> Self {
        Self::Kernel(e)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Access {
    pub write: bool,
    pub exec: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Page {
    pub access: Access,
    pub private: bool,
}

pub trait Source {
    fn size(&self) -> usize;
    fn read_at(&self, offset: usize, out: &mut [u8]) -> Result<(), LoadError>;
}

impl Source for [u8] {
    fn size(&self) -> usize {
        self.len()
    }

    fn read_at(&self, offset: usize, out: &mut [u8]) -> Result<(), LoadError> {
        let end = offset.checked_add(out.len()).ok_or(LoadError::Read)?;
        out.copy_from_slice(self.get(offset..end).ok_or(LoadError::Read)?);
        Ok(())
    }
}

pub fn read_headers<S: Source + ?Sized>(source: &S) -> Result<Vec<u8>, LoadError> {
    let mut headers = alloc::vec![0; source.size().min(HEADERS_MAX)];
    source.read_at(0, &mut headers)?;
    Ok(headers)
}

pub fn needs_interpreter<S: Source + ?Sized>(source: &S) -> Result<bool, LoadError> {
    let headers = read_headers(source)?;
    let Ok(elf) = Elf::parse_headers(&headers, source.size()) else {
        return Ok(false);
    };
    let Some(request) = elf.find(PT_INTERP) else {
        return Ok(false);
    };
    let mut path = [0; INTERPRETER.len() + 1];
    if request.filesz != path.len() {
        return Err(LoadError::Layout);
    }
    source.read_at(request.offset, &mut path)?;
    match path.split_last() {
        Some((0, name)) if name == INTERPRETER => Ok(true),
        _ => Err(LoadError::Layout),
    }
}

pub struct Image<'a> {
    elf: Elf<'a>,
    link_lo: usize,
    link_hi: usize,
    align: usize,
    relro: (usize, usize),
}

fn page_down(va: usize) -> usize {
    va & !(PAGE_SIZE - 1)
}

impl<'a> Image<'a> {
    pub fn parse(headers: &'a [u8], file_len: usize) -> Result<Self, LoadError> {
        let elf = Elf::parse_headers(headers, file_len)?;
        if elf.machine != MACHINE {
            return Err(LoadError::Machine);
        }
        let lo = elf.loads().map(|s| page_down(s.vaddr)).min().ok_or(LoadError::Layout)?;
        let hi = elf
            .loads()
            .map(|s| s.end().checked_next_multiple_of(PAGE_SIZE))
            .try_fold(0, |hi: usize, end| end.map(|e| hi.max(e)))
            .ok_or(LoadError::Layout)?;
        let entry_ok = elf
            .loads()
            .any(|s| s.executable() && elf.entry >= s.vaddr && elf.entry < s.end());
        let align = elf
            .program_headers()
            .filter(|p| p.kind == elf::PT_LOAD || p.kind == PT_TLS)
            .map(|p| p.align)
            .try_fold(PAGE_SIZE, |a: usize, p| match p {
                0 | 1 => Some(a),
                p if p.is_power_of_two() && p <= LARGE_PAGE_SIZE => Some(a.max(p)),
                _ => None,
            })
            .ok_or(LoadError::Layout)?;
        if lo < PAGE_SIZE || !lo.is_multiple_of(align) || !entry_ok {
            return Err(LoadError::Layout);
        }
        let relro = elf.find(PT_GNU_RELRO).map_or((0, 0), |r| (r.vaddr, r.end()));
        Ok(Self {
            elf,
            link_lo: lo,
            link_hi: hi,
            align,
            relro,
        })
    }

    pub fn link_lo(&self) -> usize {
        self.link_lo
    }

    pub fn align(&self) -> usize {
        self.align
    }

    pub fn entry_offset(&self) -> usize {
        self.elf.entry - self.link_lo
    }

    pub fn len(&self) -> usize {
        self.link_hi - self.link_lo
    }

    fn access(&self, page: usize) -> Result<(Access, bool), LoadError> {
        let mut access = Access::default();
        for seg in self.elf.loads() {
            if seg.vaddr < page + PAGE_SIZE && seg.end() > page {
                access.write |= seg.writable();
                access.exec |= seg.executable();
            }
        }
        if access.write && access.exec {
            return Err(LoadError::WriteExecute);
        }
        let private = access.write;
        let (relro_lo, relro_hi) = self.relro;
        if page >= relro_lo && page + PAGE_SIZE <= relro_hi {
            access.write = false;
        }
        Ok((access, private))
    }

    pub fn pages(&self, relocations: &[usize]) -> Result<Vec<Page>, LoadError> {
        let count = self.len() / PAGE_SIZE;
        let mut pages = Vec::with_capacity(count);
        for i in 0..count {
            let (access, private) = self.access(self.link_lo + i * PAGE_SIZE)?;
            pages.push(Page { access, private });
        }
        for &at in relocations {
            for i in [at / PAGE_SIZE, (at + WORD - 1) / PAGE_SIZE] {
                if let Some(p) = pages.get_mut(i) {
                    p.private = true;
                }
            }
        }
        Ok(pages)
    }

    pub fn fill<S: Source + ?Sized>(&self, source: &S, out: &mut [u8]) -> Result<Vec<usize>, LoadError> {
        if out.len() != self.len() {
            return Err(LoadError::Layout);
        }
        for s in self.elf.loads() {
            let start = s.vaddr - self.link_lo;
            source.read_at(s.offset, &mut out[start..start + s.filesz])?;
            out[start + s.filesz..start + s.memsz].fill(0);
        }
        let relative = elf::relative_type(MACHINE).ok_or(LoadError::Machine)?;
        let table = self.elf.relocation_table(out, self.link_lo)?;
        let mut relocated = Vec::with_capacity(table.len() / RELA_SIZE);
        for entry in table.step_by(RELA_SIZE) {
            let r = out[entry..]
                .first_chunk::<RELA_SIZE>()
                .map(elf::rela)
                .ok_or(LoadError::Relocation)?;
            let inside = self.elf.loads().any(|s| {
                s.writable() && r.offset >= s.vaddr && r.offset.checked_add(WORD).is_some_and(|e| e <= s.end())
            });
            if r.kind != relative || !inside {
                return Err(LoadError::Relocation);
            }
            let at = r.offset - self.link_lo;
            out[at..at + WORD].copy_from_slice(&r.addend.to_ne_bytes());
            relocated.push(at);
        }
        relocated.sort_unstable();
        Ok(relocated)
    }
}
