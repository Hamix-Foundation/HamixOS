use core::fmt::{self, Write};
use core::mem::{offset_of, size_of};

use microhx_abi::object::fault;
use microhx_abi::{CPtr, SlotRegion};

pub const MAGIC: usize = u64::from_le_bytes(*b"HXSTART\0") as usize;
pub const VERSION_MAJOR: usize = 2;
pub const VERSION_MINOR: usize = 5;
const ENVIRONMENT_VERSION: usize = VERSION_MAJOR << 16 | 1;
const INHERITANCE_VERSION: usize = VERSION_MAJOR << 16 | 2;
const CPU_FEATURES_VERSION: usize = VERSION_MAJOR << 16 | 3;
const LIMITS_VERSION: usize = VERSION_MAJOR << 16 | 5;
const INHERITANCE_ALIGN: usize = 8;
const INHERITANCE_WORDS: usize = 3;
const LIMITS_AT: usize = INHERITANCE_WORDS + 1;
const LIMITS_WORDS: usize = 4;
pub const UNLIMITED: u64 = u64::MAX;
const WORD_BYTES: usize = size_of::<u64>();
pub const VERSION: usize = VERSION_MAJOR << 16 | VERSION_MINOR;
pub const PAGE_BYTES: usize = 4096;
pub const MAX_UNTYPED: usize = 32;
pub const MAX_NAMES: usize = 16;
pub const NAME_BYTES: usize = 24;
pub const SEED_BYTES: usize = 32;
pub const ARGS_BYTES: usize = 3352;
pub const SPILLED: usize = usize::MAX;
pub const SPILL_PAGES: usize = 64;
pub const LAUNCH_BYTES: usize = SPILL_PAGES * PAGE_BYTES;
pub const DEFAULT_UMASK: u64 = 0o022;
pub const EXIT: usize = 0x100;
pub const MAX_CNODE_BITS: usize = 16;
pub const SPILL_ABOVE_STACK: usize = PAGE_BYTES;
pub const MAIN_STACK_PAGES: usize = 64;
pub const MAIN_STACK_ABOVE_IPC_BUFFER: usize = 2 * PAGE_BYTES;

const _: () = assert!(size_of::<StartInfo>() == PAGE_BYTES);
const _: () = assert!(
    EXIT != fault::VM_FAULT
        && EXIT != fault::UNKNOWN_SYSCALL
        && EXIT != fault::USER_EXCEPTION
        && EXIT != fault::CAP_FAULT
        && EXIT != fault::TIMEOUT
);

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Name {
    pub cap: CPtr,
    pub bytes: [u8; NAME_BYTES],
}

impl Name {
    pub fn name(&self) -> &[u8] {
        let len = self.bytes.iter().position(|&b| b == 0).unwrap_or(NAME_BYTES);
        &self.bytes[..len]
    }
}

pub fn is_valid_name(name: &[u8]) -> bool {
    let allowed = |b: &u8| b.is_ascii_lowercase() || b.is_ascii_digit() || b"._-".contains(b);
    name.len() <= NAME_BYTES
        && name.first() == Some(&b'/')
        && name[1..]
            .split(|&b| b == b'/')
            .all(|part| !part.is_empty() && part.iter().all(allowed))
}

#[repr(C)]
pub struct StartInfo {
    pub magic: usize,
    pub version: usize,
    pub ipc_buffer: usize,
    pub user_top: usize,
    pub counter_frequency: usize,
    pub tcb: CPtr,
    pub cnode: CPtr,
    pub cnode_bits: usize,
    pub vspace: CPtr,
    pub sched_context: CPtr,
    pub exit: CPtr,
    pub parent: CPtr,
    pub priority: usize,
    pub empty: SlotRegion,
    pub untyped: SlotRegion,
    pub sched_control: SlotRegion,
    pub untyped_bits: [u8; MAX_UNTYPED],
    pub names_len: usize,
    pub names: [Name; MAX_NAMES],
    pub seed: [u8; SEED_BYTES],
    pub args_len: usize,
    pub args: [u8; ARGS_BYTES],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limit {
    pub current: u64,
    pub ceiling: u64,
}

impl Limit {
    pub const NONE: Self = Self {
        current: UNLIMITED,
        ceiling: UNLIMITED,
    };

    pub const fn is_valid(self) -> bool {
        self.current <= self.ceiling
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    pub descriptors: Limit,
    pub cores: Limit,
}

impl Limits {
    pub const NONE: Self = Self {
        descriptors: Limit::NONE,
        cores: Limit::NONE,
    };
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Inheritance {
    pub ignored_signals: u64,
    pub blocked_signals: u64,
    pub umask: u64,
    pub limits: Limits,
}

impl Inheritance {
    pub const DEFAULT: Self = Self {
        ignored_signals: 0,
        blocked_signals: 0,
        umask: DEFAULT_UMASK,
        limits: Limits::NONE,
    };
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FillError {
    ArgsTooLong,
    TooManyNames,
    BadName,
    DuplicateName,
}

impl StartInfo {
    pub const fn compatible(version: usize) -> bool {
        version >> 16 == VERSION_MAJOR && version >= VERSION
    }

    pub fn is_valid(&self) -> bool {
        let region_ok = |r: SlotRegion| r.start <= r.end;
        self.magic == MAGIC
            && Self::compatible(self.version)
            && region_ok(self.empty)
            && region_ok(self.untyped)
            && region_ok(self.sched_control)
            && !self.sched_control.is_empty()
            && self.untyped.len() <= MAX_UNTYPED
            && (1..=MAX_CNODE_BITS).contains(&self.cnode_bits)
            && self.empty.end <= 1 << self.cnode_bits
            && self.launch().is_some()
            && self.names_len <= MAX_NAMES
            && self.names().all(|(name, _)| is_valid_name(name))
            && (self.version < ENVIRONMENT_VERSION || self.launch().is_some_and(|l| l.environment_bytes().is_some()))
    }

    fn launch(&self) -> Option<Launch<'_>> {
        if self.args_len != SPILLED {
            return (self.args_len <= ARGS_BYTES).then_some(Launch {
                bytes: &self.args,
                args_len: self.args_len,
            });
        }
        let word = |i: usize| {
            self.args
                .as_chunks::<WORD_BYTES>()
                .0
                .get(i)
                .copied()
                .map(usize::from_le_bytes)
        };
        let (address, len, args_len) = (word(0)?, word(1)?, word(2)?);
        let whole = address != 0
            && address.is_multiple_of(PAGE_BYTES)
            && len <= LAUNCH_BYTES
            && args_len <= len
            && address.checked_add(len).is_some_and(|end| end <= self.user_top);
        whole.then(|| Launch {
            bytes: unsafe { core::slice::from_raw_parts(address as *const u8, len) },
            args_len,
        })
    }

    pub fn spill(&self) -> Option<core::ops::Range<usize>> {
        let launch = self.launch().filter(|_| self.args_len == SPILLED)?;
        let address = launch.bytes.as_ptr() as usize;
        Some(address..address + launch.bytes.len())
    }

    pub fn set_launch(&mut self, launch: &[u8], args_len: usize) -> Result<(), FillError> {
        self.args
            .get_mut(..launch.len())
            .ok_or(FillError::ArgsTooLong)?
            .copy_from_slice(launch);
        self.args_len = args_len;
        Ok(())
    }

    pub fn set_spill(&mut self, address: usize, len: usize, args_len: usize) {
        let words = [address, len, args_len];
        for (chunk, word) in self.args.as_chunks_mut::<WORD_BYTES>().0.iter_mut().zip(words) {
            *chunk = word.to_le_bytes();
        }
        self.args_len = SPILLED;
    }

    pub fn environment(&self) -> impl Iterator<Item = &[u8]> {
        let launch = self.launch().filter(|_| self.version >= ENVIRONMENT_VERSION);
        terminated(launch.and_then(|l| l.environment_bytes()).unwrap_or_default())
    }

    pub fn inheritance(&self) -> Inheritance {
        self.launch()
            .filter(|_| self.version >= INHERITANCE_VERSION)
            .and_then(|l| l.inheritance())
            .map_or(Inheritance::DEFAULT, |inherited| Inheritance {
                limits: self.limits(),
                ..inherited
            })
    }

    fn limits(&self) -> Limits {
        self.launch()
            .filter(|_| self.version >= LIMITS_VERSION)
            .and_then(|l| l.limits())
            .unwrap_or(Limits::NONE)
    }

    pub fn cpu_features(&self) -> u64 {
        self.launch()
            .filter(|_| self.version >= CPU_FEATURES_VERSION)
            .and_then(|l| l.word(INHERITANCE_WORDS))
            .unwrap_or(0)
    }

    pub fn names(&self) -> impl Iterator<Item = (&[u8], CPtr)> {
        self.names[..self.names_len.min(MAX_NAMES)]
            .iter()
            .map(|n| (n.name(), n.cap))
    }

    pub fn lookup(&self, name: &[u8]) -> Option<CPtr> {
        self.names().find(|&(n, _)| n == name).map(|(_, cap)| cap)
    }

    pub fn set_names<'a>(&mut self, names: impl IntoIterator<Item = (&'a [u8], CPtr)>) -> Result<(), FillError> {
        let mut len = 0;
        for (name, cap) in names {
            if !is_valid_name(name) {
                return Err(FillError::BadName);
            }
            if self.names[..len].iter().any(|n| n.name() == name) {
                return Err(FillError::DuplicateName);
            }
            let entry = self.names.get_mut(len).ok_or(FillError::TooManyNames)?;
            entry.cap = cap;
            entry.bytes = [0; NAME_BYTES];
            entry.bytes[..name.len()].copy_from_slice(name);
            len += 1;
        }
        self.names_len = len;
        Ok(())
    }

    pub fn args(&self) -> impl Iterator<Item = &[u8]> {
        terminated(self.launch().map_or(&[], |l| &l.bytes[..l.args_len]))
    }
}

fn terminated(bytes: &[u8]) -> impl Iterator<Item = &[u8]> {
    bytes.split(|&b| b == 0).take(bytes.iter().filter(|&&b| b == 0).count())
}

#[derive(Clone, Copy)]
struct Launch<'a> {
    bytes: &'a [u8],
    args_len: usize,
}

impl<'a> Launch<'a> {
    fn environment_bytes(self) -> Option<&'a [u8]> {
        let rest = self.bytes.get(self.args_len..)?;
        let end = (0..rest.len()).find(|&i| rest[i] == 0 && (i == 0 || rest[i - 1] == 0))?;
        Some(&rest[..end])
    }

    fn word(self, index: usize) -> Option<u64> {
        let end = self.args_len + self.environment_bytes()?.len() + 1;
        let at = end.next_multiple_of(INHERITANCE_ALIGN) + index * WORD_BYTES;
        let bytes = self.bytes.get(at..at + WORD_BYTES)?;
        bytes.try_into().ok().map(u64::from_le_bytes)
    }

    fn inheritance(self) -> Option<Inheritance> {
        Some(Inheritance {
            ignored_signals: self.word(0)?,
            blocked_signals: self.word(1)?,
            umask: self.word(2)?,
            limits: Limits::NONE,
        })
    }

    fn limits(self) -> Option<Limits> {
        let limit = |at| {
            let limit = Limit {
                current: self.word(at)?,
                ceiling: self.word(at + 1)?,
            };
            limit.is_valid().then_some(limit)
        };
        Some(Limits {
            descriptors: limit(LIMITS_AT)?,
            cores: limit(LIMITS_AT + 2)?,
        })
    }
}

pub struct LaunchWriter<'a> {
    out: &'a mut [u8],
    len: usize,
}

impl<'a> LaunchWriter<'a> {
    pub fn new(out: &'a mut [u8]) -> Self {
        Self { out, len: 0 }
    }

    fn put(&mut self, bytes: &[u8]) -> Result<(), FillError> {
        let end = self.len + bytes.len();
        self.out
            .get_mut(self.len..end)
            .ok_or(FillError::ArgsTooLong)?
            .copy_from_slice(bytes);
        self.len = end;
        Ok(())
    }

    pub fn entries<'b>(&mut self, entries: impl IntoIterator<Item = &'b [u8]>) -> Result<usize, FillError> {
        for entry in entries {
            if entry.contains(&0) {
                return Err(FillError::ArgsTooLong);
            }
            self.put(entry)?;
            self.put(&[0])?;
        }
        Ok(self.len)
    }

    pub fn finish(mut self, inheritance: Inheritance, cpu_features: u64) -> Result<usize, FillError> {
        self.put(&[0])?;
        while !self.len.is_multiple_of(INHERITANCE_ALIGN) {
            self.put(&[0])?;
        }
        for word in [
            inheritance.ignored_signals,
            inheritance.blocked_signals,
            inheritance.umask,
            cpu_features,
            inheritance.limits.descriptors.current,
            inheritance.limits.descriptors.ceiling,
            inheritance.limits.cores.current,
            inheritance.limits.cores.ceiling,
        ] {
            self.put(&word.to_le_bytes())?;
        }
        Ok(self.len)
    }
}

pub const fn launch_overhead() -> usize {
    1 + INHERITANCE_ALIGN + (LIMITS_AT + LIMITS_WORDS) * WORD_BYTES
}

pub fn describe(out: &mut dyn Write) -> fmt::Result {
    writeln!(out, "magic {MAGIC:#x}")?;
    writeln!(out, "page {PAGE_BYTES} bytes, argument {ARGS_BYTES}")?;
    writeln!(out, "max untyped {MAX_UNTYPED}")?;
    writeln!(out, "label exit {EXIT:#x} (code: isize)")?;
    writeln!(out, "args NUL-terminated, first is the program path")?;
    writeln!(
        out,
        "environment (2.1) after args_len: NUL-terminated entries, then one more NUL"
    )?;
    writeln!(out, "max names {MAX_NAMES}, name {NAME_BYTES} bytes NUL-padded")?;
    writeln!(out, "name '/' then [a-z0-9._-] components joined by '/', unique")?;
    writeln!(
        out,
        "name entry {} bytes: cap {} {}, bytes {} {}",
        size_of::<Name>(),
        offset_of!(Name, cap),
        size_of::<CPtr>(),
        offset_of!(Name, bytes),
        NAME_BYTES
    )?;
    writeln!(out, "cnode_bits 1..={MAX_CNODE_BITS}, empty slots below 2^cnode_bits")?;
    writeln!(out, "seed {SEED_BYTES} random bytes, fresh for every process")?;
    writeln!(
        out,
        "inheritance (2.2) after the environment terminator, aligned to {INHERITANCE_ALIGN}: ignored_signals, blocked_signals (bit n = signal n), umask as little-endian u64; absent means none ignored, none blocked, umask {DEFAULT_UMASK:#o}"
    )?;
    writeln!(
        out,
        "cpu features (2.3) one little-endian u64 right after the inheritance: the boot record CPU_FEATURES; absent means 0"
    )?;
    writeln!(
        out,
        "limits (2.5) four little-endian u64 right after the cpu features: descriptors current and ceiling, cores current and ceiling; {UNLIMITED:#x} or absent means unlimited"
    )?;
    writeln!(
        out,
        "spilled launch (2.4) when args_len is {SPILLED:#x}: args holds three little-endian words: address, bytes (at most {LAUNCH_BYTES}), args_len; the area has the layout of args"
    )?;
    let fields: [(&str, usize, usize); 22] = [
        ("magic", offset_of!(StartInfo, magic), size_of::<usize>()),
        ("version", offset_of!(StartInfo, version), size_of::<usize>()),
        ("ipc_buffer", offset_of!(StartInfo, ipc_buffer), size_of::<usize>()),
        ("user_top", offset_of!(StartInfo, user_top), size_of::<usize>()),
        (
            "counter_frequency",
            offset_of!(StartInfo, counter_frequency),
            size_of::<usize>(),
        ),
        ("tcb", offset_of!(StartInfo, tcb), size_of::<CPtr>()),
        ("cnode", offset_of!(StartInfo, cnode), size_of::<CPtr>()),
        ("cnode_bits", offset_of!(StartInfo, cnode_bits), size_of::<usize>()),
        ("vspace", offset_of!(StartInfo, vspace), size_of::<CPtr>()),
        ("sched_context", offset_of!(StartInfo, sched_context), size_of::<CPtr>()),
        ("exit", offset_of!(StartInfo, exit), size_of::<CPtr>()),
        ("parent", offset_of!(StartInfo, parent), size_of::<CPtr>()),
        ("priority", offset_of!(StartInfo, priority), size_of::<usize>()),
        ("empty", offset_of!(StartInfo, empty), size_of::<SlotRegion>()),
        ("untyped", offset_of!(StartInfo, untyped), size_of::<SlotRegion>()),
        (
            "sched_control",
            offset_of!(StartInfo, sched_control),
            size_of::<SlotRegion>(),
        ),
        ("untyped_bits", offset_of!(StartInfo, untyped_bits), MAX_UNTYPED),
        ("names_len", offset_of!(StartInfo, names_len), size_of::<usize>()),
        ("names", offset_of!(StartInfo, names), size_of::<[Name; MAX_NAMES]>()),
        ("seed", offset_of!(StartInfo, seed), SEED_BYTES),
        ("args_len", offset_of!(StartInfo, args_len), size_of::<usize>()),
        ("args", offset_of!(StartInfo, args), ARGS_BYTES),
    ];
    for (name, offset, size) in fields {
        writeln!(out, "field {name} {offset} {size}")?;
    }
    Ok(())
}
