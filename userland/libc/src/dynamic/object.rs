use core::ffi::{CStr, c_void};

use alloc::vec::Vec;

use hxrt::pages::{self, Protection};
use hxrt::space::PAGE_SIZE;

use super::elf::{
    Definition, Dynamic, HEADER_BYTES, Header, PF_R, PF_W, PF_X, PT_DYNAMIC, PT_GNU_RELRO, PT_LOAD, PT_TLS, Problem,
    Region, SEGMENT_BYTES, STB_LOCAL, STB_WEAK, STT_GNU_IFUNC, Segment, Symbol, Symbols,
};
use super::threads::{self, Template, Variable};
use crate::errno::Errno;
use crate::fcntl::{AT_FDCWD, O_CLOEXEC, O_RDONLY};
use crate::image::ProgramHeader;

const MAX_IMAGE: u64 = 1 << 32;
const RELA_BYTES: usize = 24;
const WORD: usize = 8;

#[cfg(target_arch = "x86_64")]
mod kinds {
    pub const NONE: u32 = 0;
    pub const ABSOLUTE: u32 = 1;
    pub const GLOBAL_DATA: u32 = 6;
    pub const JUMP_SLOT: u32 = 7;
    pub const RELATIVE: u32 = 8;
    pub const THREAD_MODULE: u32 = 16;
    pub const THREAD_OFFSET: u32 = 17;
    pub const SLOT_ADDEND: bool = false;
}

#[cfg(target_arch = "aarch64")]
mod kinds {
    pub const NONE: u32 = 0;
    pub const ABSOLUTE: u32 = 257;
    pub const GLOBAL_DATA: u32 = 1025;
    pub const JUMP_SLOT: u32 = 1026;
    pub const RELATIVE: u32 = 1027;
    pub const THREAD_MODULE: u32 = 1028;
    pub const THREAD_OFFSET: u32 = 1029;
    pub const THREAD_DESCRIPTOR: u32 = 1031;
    pub const SLOT_ADDEND: bool = true;
}

#[cfg(target_arch = "riscv64")]
mod kinds {
    pub const NONE: u32 = 0;
    pub const ABSOLUTE: u32 = 2;
    pub const GLOBAL_DATA: u32 = u32::MAX;
    pub const JUMP_SLOT: u32 = 5;
    pub const RELATIVE: u32 = 3;
    pub const THREAD_MODULE: u32 = 7;
    pub const THREAD_OFFSET: u32 = 9;
    pub const SLOT_ADDEND: bool = false;
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LoadError {
    Open,
    Read,
    Memory,
    Format(Problem),
    Undefined(Vec<u8>),
    UnsupportedSymbol(Vec<u8>),
    UnsupportedRelocation(u32),
}

pub struct Object {
    pub path: Vec<u8>,
    pub region: Region,
    pub bias: usize,
    pub dynamic: Dynamic,
    pub symbols: Symbols,
    pub headers: Vec<ProgramHeader>,
    pub thread_template: Option<Template>,
    pub entry: Option<usize>,
    segments: Vec<Segment>,
}

type Resolver<'a> = &'a dyn Fn(&[u8]) -> Option<Definition>;

struct File(i32);

impl File {
    fn open(path: &CStr) -> Result<Self, LoadError> {
        crate::fcntl::open_at(AT_FDCWD, path.as_ptr(), O_RDONLY | O_CLOEXEC, 0)
            .map(Self)
            .map_err(|_| LoadError::Open)
    }

    fn check_executable(&self) -> Result<(), LoadError> {
        let options = crate::state::lock()
            .and_then(|s| s.fd(self.0))
            .and_then(|opened| crate::state::file(opened.file).mount_options().map_err(Errno::from));
        match options {
            Ok(options) if options.no_execute => Err(LoadError::Format(Problem::NoExecute)),
            Ok(_) => Ok(()),
            Err(_) => Err(LoadError::Read),
        }
    }

    fn read_exact(&self, into: *mut u8, bytes: usize, offset: u64) -> Result<(), LoadError> {
        let mut done = 0;
        while done < bytes {
            let at = i64::try_from(offset + done as u64).map_err(|_| LoadError::Read)?;
            let got = unsafe { crate::unistd::pread(self.0, into.add(done).cast::<c_void>(), bytes - done, at) };
            match got {
                n if n <= 0 => return Err(LoadError::Read),
                n => done += n as usize,
            }
        }
        Ok(())
    }
}

impl Drop for File {
    fn drop(&mut self) {
        crate::unistd::close(self.0);
    }
}

const fn page_down(at: u64) -> u64 {
    at & !(PAGE_SIZE as u64 - 1)
}

fn page_up(at: u64) -> Option<u64> {
    Some(page_down(at.checked_add(PAGE_SIZE as u64 - 1)?))
}

fn read_headers(file: &File) -> Result<(u64, Vec<ProgramHeader>), LoadError> {
    let mut header = [0u8; HEADER_BYTES];
    file.read_exact(header.as_mut_ptr(), HEADER_BYTES, 0)?;
    let header = Header::parse(&header).map_err(LoadError::Format)?;
    let mut table = alloc::vec![ProgramHeader::default(); header.segment_count];
    file.read_exact(
        table.as_mut_ptr().cast(),
        header.segment_count * SEGMENT_BYTES,
        header.segments_at,
    )?;
    Ok((header.entry, table))
}

fn check_segments(segments: &[Segment]) -> Result<(), LoadError> {
    let loads = || segments.iter().filter(|s| s.kind == PT_LOAD);
    let malformed = loads()
        .any(|s| s.file_bytes > s.memory_bytes || s.end().is_none() || s.offset.checked_add(s.file_bytes).is_none());
    if malformed || loads().next().is_none() {
        return Err(LoadError::Format(Problem::BadLayout));
    }
    if loads().any(|s| s.flags & PF_W != 0 && s.flags & PF_X != 0) {
        return Err(LoadError::Format(Problem::WritableCode));
    }
    Ok(())
}

fn span(segments: &[Segment]) -> Result<(u64, u64), LoadError> {
    let loads = segments.iter().filter(|s| s.kind == PT_LOAD);
    let low = loads.clone().map(|s| page_down(s.vaddr)).min().unwrap_or(0);
    let high = loads.filter_map(|s| s.end()).max().and_then(page_up).unwrap_or(0);
    match high > low && high - low <= MAX_IMAGE {
        true => Ok((low, high)),
        false => Err(LoadError::Format(Problem::BadLayout)),
    }
}

fn pages_of(segment: &Segment, bias: usize) -> Option<(usize, usize)> {
    let start = page_down(segment.vaddr);
    let end = page_up(segment.end()?)?;
    Some((bias.wrapping_add(start as usize), (end - start) as usize))
}

fn protection(flags: u32) -> Protection {
    let bits = [(PF_R, 1u8), (PF_W, 2), (PF_X, 4)]
        .iter()
        .filter(|(flag, _)| flags & flag != 0)
        .fold(0, |bits, (_, bit)| bits | bit);
    Protection::from_mask(bits)
}

impl Object {
    pub fn load(path: &CStr) -> Result<Self, LoadError> {
        let file = File::open(path)?;
        file.check_executable()?;
        let (entry, headers) = read_headers(&file)?;
        let segments: Vec<Segment> = headers.iter().map(Segment::from).collect();
        check_segments(&segments)?;
        let (low, high) = span(&segments)?;
        let size = (high - low) as usize;
        let writable = Protection::new(3).map_err(|_| LoadError::Memory)?;
        let va = pages::map(size, writable).map_err(|_| LoadError::Memory)?;
        let region = Region {
            start: va,
            end: va + size,
        };
        let bias = va.wrapping_sub(low as usize);
        let loaded = Self::fill(&file, &segments, bias).and_then(|()| {
            let dynamic = segments
                .iter()
                .find(|s| s.kind == PT_DYNAMIC)
                .ok_or(LoadError::Format(Problem::BadDynamic))?;
            let at = bias.wrapping_add(dynamic.vaddr as usize);
            let template = segments
                .iter()
                .find(|s| s.kind == PT_TLS && s.memory_bytes > 0)
                .map(|s| Template::parse(s, region, bias))
                .transpose();
            Dynamic::parse(region, at, bias)
                .and_then(|dynamic| Ok((dynamic, template?)))
                .map_err(LoadError::Format)
        });
        let (dynamic, thread_template) = match loaded {
            Ok(parts) => parts,
            Err(e) => {
                let _ = pages::unmap(va, size);
                return Err(e);
            }
        };
        let symbols = Symbols {
            region,
            bias,
            table: dynamic.symbols,
            strings: dynamic.strings,
            hash: dynamic.hash,
        };
        Ok(Self {
            path: path.to_bytes_with_nul().to_vec(),
            region,
            bias,
            dynamic,
            symbols,
            headers,
            thread_template,
            entry: (entry != 0).then(|| bias.wrapping_add(entry as usize)),
            segments,
        })
    }

    fn fill(file: &File, segments: &[Segment], bias: usize) -> Result<(), LoadError> {
        for s in segments.iter().filter(|s| s.kind == PT_LOAD && s.file_bytes > 0) {
            let into = bias.wrapping_add(s.vaddr as usize) as *mut u8;
            file.read_exact(into, s.file_bytes as usize, s.offset)?;
        }
        Ok(())
    }

    pub fn unmap(&self) {
        let _ = pages::unmap(self.region.start, self.region.end - self.region.start);
    }

    pub fn string(&self, offset: usize) -> Option<&'static [u8]> {
        self.symbols.name(u32::try_from(offset).ok()?)
    }

    pub fn relocate(&self, module: usize, resolve: Resolver) -> Result<(), LoadError> {
        self.apply_relr()?;
        for table in [self.dynamic.rela, self.dynamic.plt] {
            for entry in table.entries(RELA_BYTES) {
                self.apply_rela(entry, module, resolve)?;
            }
        }
        Ok(())
    }

    fn write(&self, at: usize, value: usize) -> Result<(), LoadError> {
        match self.region.contains(at, WORD) {
            true => {
                unsafe { core::ptr::write_unaligned(at as *mut usize, value) };
                Ok(())
            }
            false => Err(LoadError::Format(Problem::BadDynamic)),
        }
    }

    fn apply_relr(&self) -> Result<(), LoadError> {
        let mut next = 0usize;
        for entry in self.dynamic.relr.entries(WORD) {
            let word = self.region.word(entry).ok_or(LoadError::Format(Problem::BadDynamic))? as usize;
            if word & 1 == 0 {
                let at = self.bias.wrapping_add(word);
                self.write(at, self.region.word(at).unwrap_or(0) as usize + self.bias)?;
                next = at + WORD;
                continue;
            }
            for bit in 1..usize::BITS as usize {
                if word >> bit & 1 != 0 {
                    let at = next + (bit - 1) * WORD;
                    let value = self.region.word(at).ok_or(LoadError::Format(Problem::BadDynamic))? as usize;
                    self.write(at, value + self.bias)?;
                }
            }
            next += (usize::BITS as usize - 1) * WORD;
        }
        Ok(())
    }

    fn definition(&self, index: usize, module: usize, resolve: Resolver) -> Result<Definition, LoadError> {
        let bad = LoadError::Format(Problem::BadDynamic);
        let symbol: Symbol = self.symbols.symbol(index).ok_or(bad.clone())?;
        let name = self.symbols.name(symbol.name).ok_or(bad)?;
        if symbol.kind() == STT_GNU_IFUNC {
            return Err(LoadError::UnsupportedSymbol(name.to_vec()));
        }
        if symbol.binding() == STB_LOCAL && symbol.defined() {
            return Ok(self.symbols.definition(&symbol, module));
        }
        match resolve(name) {
            Some(found) => Ok(found),
            None if symbol.binding() == STB_WEAK => Ok(Definition::Address(0)),
            None => Err(LoadError::Undefined(name.to_vec())),
        }
    }

    fn symbol_value(&self, index: usize, resolve: Resolver) -> Result<usize, LoadError> {
        match self.definition(index, threads::PROGRAM_MODULE, resolve)? {
            Definition::Address(address) => Ok(address),
            Definition::ThreadLocal(_) => Err(LoadError::Format(Problem::BadDynamic)),
        }
    }

    fn thread_variable(&self, index: usize, module: usize, resolve: Resolver) -> Result<Variable, LoadError> {
        if index == 0 {
            return Ok(Variable { module, offset: 0 });
        }
        match self.definition(index, module, resolve)? {
            Definition::ThreadLocal(variable) => Ok(variable),
            Definition::Address(_) => Err(LoadError::Format(Problem::BadDynamic)),
        }
    }

    fn apply_rela(&self, entry: usize, module: usize, resolve: Resolver) -> Result<(), LoadError> {
        let bad = LoadError::Format(Problem::BadDynamic);
        let offset = self.region.word(entry).ok_or(bad.clone())? as usize;
        let info = self.region.word(entry + 8).ok_or(bad.clone())?;
        let addend = self.region.word(entry + 16).ok_or(bad)? as usize;
        let kind = info as u32;
        let index = (info >> 32) as usize;
        let at = self.bias.wrapping_add(offset);
        let value = match kind {
            kinds::NONE => return Ok(()),
            kinds::RELATIVE => self.bias.wrapping_add(addend),
            kinds::ABSOLUTE => self.symbol_value(index, resolve)?.wrapping_add(addend),
            kinds::GLOBAL_DATA | kinds::JUMP_SLOT => {
                let symbol = self.symbol_value(index, resolve)?;
                match kinds::SLOT_ADDEND {
                    true => symbol.wrapping_add(addend),
                    false => symbol,
                }
            }
            kinds::THREAD_MODULE => self.thread_variable(index, module, resolve)?.module,
            kinds::THREAD_OFFSET => self
                .thread_variable(index, module, resolve)?
                .offset
                .wrapping_add(addend)
                .wrapping_sub(threads::OFFSET_BIAS),
            #[cfg(target_arch = "aarch64")]
            kinds::THREAD_DESCRIPTOR => {
                let mut variable = self.thread_variable(index, module, resolve)?;
                variable.offset = variable.offset.wrapping_add(addend);
                self.write(at.wrapping_add(WORD), variable.pack())?;
                threads::describe as *const () as usize
            }
            other => return Err(LoadError::UnsupportedRelocation(other)),
        };
        self.write(at, value)
    }

    pub fn seal(&self) -> Result<(), LoadError> {
        let size = self.region.end - self.region.start;
        hxrt::cache::sync_instructions(self.region.start, size);
        let loads: Vec<(usize, usize, u32)> = self
            .segments
            .iter()
            .filter(|s| s.kind == PT_LOAD)
            .filter_map(|s| pages_of(s, self.bias).map(|(at, bytes)| (at, bytes, s.flags & (PF_R | PF_W | PF_X))))
            .collect();
        let clash = loads.iter().enumerate().any(|(i, a)| {
            loads[i + 1..]
                .iter()
                .any(|b| a.0 < b.0 + b.1 && b.0 < a.0 + a.1 && a.2 != b.2)
        });
        if clash {
            return Err(LoadError::Format(Problem::SharedPage));
        }
        let fail = |_| LoadError::Memory;
        pages::protect(self.region.start, size, Protection::NONE).map_err(fail)?;
        for &(at, bytes, flags) in &loads {
            pages::protect(at, bytes, protection(flags)).map_err(fail)?;
        }
        for relro in self.segments.iter().filter(|s| s.kind == PT_GNU_RELRO) {
            let start = page_down(relro.vaddr);
            let end = relro.end().map_or(start, page_down);
            if end > start {
                let at = self.bias.wrapping_add(start as usize);
                pages::protect(at, (end - start) as usize, protection(PF_R)).map_err(fail)?;
            }
        }
        Ok(())
    }

    pub fn contains(&self, address: usize) -> bool {
        self.region.contains(address, 1)
    }
}
