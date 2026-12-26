use crate::error::Error;

pub const MAX_ENTRIES: usize = 32;
pub const MAX_TIMEOUT: u32 = 3600;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum Kind {
    #[default]
    Kernel,
    Efi,
    Chain,
}

impl Kind {
    pub fn keyword(self) -> &'static str {
        match self {
            Self::Kernel => "kernel",
            Self::Efi => "efi",
            Self::Chain => "chain",
        }
    }
}

#[derive(Clone, Copy, Default)]
pub struct Entry<'a> {
    pub name: &'a str,
    pub kind: Kind,
    pub path: &'a str,
    pub cmdline: &'a str,
    pub module: Option<&'a str>,
    pub module_bytes: Option<usize>,
    pub volume: Option<&'a str>,
}

#[derive(Clone, Copy)]
enum Default<'a> {
    Index(usize),
    Name(&'a str),
}

pub struct Config<'a> {
    pub title: &'a str,
    pub default: usize,
    pub timeout: u32,
    pub autodetect: bool,
    pub entries: [Entry<'a>; MAX_ENTRIES],
    pub count: usize,
    wanted: Default<'a>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct VolumeSpec {
    pub disk: usize,
    pub partition: usize,
}

impl VolumeSpec {
    pub fn parse(s: &str) -> Option<Self> {
        let rest = s.strip_prefix("hd")?;
        let (disk, partition) = match rest.split_once(',') {
            Some((d, p)) => (
                d,
                p.strip_prefix("gpt").or_else(|| p.strip_prefix("msdos")).unwrap_or(p),
            ),
            None => (rest, "0"),
        };
        let disk = disk.parse().ok().filter(|&d: &usize| d < 64)?;
        let partition = partition.parse().ok().filter(|&p: &usize| p < 256)?;
        Some(Self { disk, partition })
    }
}

impl core::fmt::Display for VolumeSpec {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self.partition {
            0 => write!(f, "hd{}", self.disk),
            p => write!(f, "hd{},{p}", self.disk),
        }
    }
}

fn valid_volume(spec: &str) -> bool {
    VolumeSpec::parse(spec).is_some()
        || spec
            .strip_prefix("partuuid=")
            .is_some_and(|g| !g.is_empty() && g.len() <= 36 && g.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-'))
}

impl<'a> Config<'a> {
    pub fn parse(text: &'a str) -> Result<Self, Error> {
        let mut cfg = Config {
            title: "HamixOS",
            default: 0,
            timeout: 0,
            autodetect: true,
            entries: [Entry::default(); MAX_ENTRIES],
            count: 0,
            wanted: Default::Index(0),
        };
        for (index, raw) in text.lines().enumerate() {
            let line_no = index + 1;
            let line = raw.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let (key, rest) = match line.split_once(char::is_whitespace) {
                Some((k, r)) => (k, r.trim()),
                None => (line, ""),
            };
            match key {
                "title" => cfg.title = rest,
                "timeout" => {
                    cfg.timeout = rest
                        .parse()
                        .ok()
                        .filter(|&t| t <= MAX_TIMEOUT)
                        .ok_or(Error::Config(line_no, "bad timeout"))?
                }
                "default" => {
                    cfg.wanted = match rest.parse() {
                        Ok(n) => Default::Index(n),
                        Err(_) if !rest.is_empty() => Default::Name(rest),
                        Err(_) => return Err(Error::Config(line_no, "bad default")),
                    }
                }
                "autodetect" => {
                    cfg.autodetect = match rest {
                        "on" | "yes" | "1" => true,
                        "off" | "no" | "0" => false,
                        _ => return Err(Error::Config(line_no, "autodetect is on or off")),
                    }
                }
                "entry" => {
                    if cfg.count == MAX_ENTRIES {
                        return Err(Error::Config(line_no, "too many entries"));
                    }
                    if rest.is_empty() {
                        return Err(Error::Config(line_no, "an entry needs a name"));
                    }
                    cfg.entries[cfg.count] = Entry {
                        name: rest,
                        ..Entry::default()
                    };
                    cfg.count += 1;
                }
                "kernel" | "efi" | "module" | "volume" | "chain" => {
                    let Some(entry) = cfg.count.checked_sub(1).map(|i| &mut cfg.entries[i]) else {
                        return Err(Error::Config(
                            line_no,
                            "kernel, efi, chain, module or volume outside an entry",
                        ));
                    };
                    let (path, args) = match rest.split_once(char::is_whitespace) {
                        Some((p, a)) => (p, a.trim()),
                        None => (rest, ""),
                    };
                    match key {
                        "volume" => {
                            if !args.is_empty() || !valid_volume(path) {
                                return Err(Error::Config(line_no, "volume is hdN, hdN,M or partuuid=GUID"));
                            }
                            if entry.volume.replace(path).is_some() {
                                return Err(Error::Config(line_no, "an entry has one volume line"));
                            }
                        }
                        "module" => {
                            if path.is_empty() {
                                return Err(Error::Config(line_no, "missing path"));
                            }
                            if !args.is_empty() {
                                let bytes = args.parse().ok().filter(|&n: &usize| n > 0);
                                entry.module_bytes =
                                    Some(bytes.ok_or(Error::Config(line_no, "a module takes a path and its bytes"))?);
                            }
                            if entry.module.replace(path).is_some() {
                                return Err(Error::Config(line_no, "only one module per entry is supported"));
                            }
                        }
                        _ => {
                            if !entry.path.is_empty() || entry.kind == Kind::Chain {
                                return Err(Error::Config(line_no, "an entry has one kernel, efi or chain line"));
                            }
                            if key == "chain" {
                                if !rest.is_empty() {
                                    return Err(Error::Config(line_no, "chain takes no arguments"));
                                }
                                entry.kind = Kind::Chain;
                                continue;
                            }
                            if path.is_empty() {
                                return Err(Error::Config(line_no, "missing path"));
                            }
                            entry.kind = if key == "efi" { Kind::Efi } else { Kind::Kernel };
                            entry.path = path;
                            entry.cmdline = args;
                        }
                    }
                }
                _ => return Err(Error::Config(line_no, "unknown keyword")),
            }
        }
        if cfg.count == 0 && !cfg.autodetect {
            return Err(Error::Config(0, "no entries"));
        }
        if cfg.entries().iter().any(|e| e.path.is_empty() && e.kind != Kind::Chain) {
            return Err(Error::Config(0, "an entry has neither kernel, efi nor chain"));
        }
        if cfg
            .entries()
            .iter()
            .any(|e| e.kind != Kind::Kernel && e.module.is_some())
        {
            return Err(Error::Config(0, "only a kernel entry can have a module"));
        }
        if cfg
            .entries()
            .iter()
            .any(|e| e.kind == Kind::Chain && e.volume.is_none())
        {
            return Err(Error::Config(0, "a chain entry needs a volume"));
        }
        if let Default::Index(n) = cfg.wanted
            && !cfg.autodetect
            && n >= cfg.count
        {
            return Err(Error::Config(0, "default entry does not exist"));
        }
        Ok(cfg)
    }

    pub fn entries(&self) -> &[Entry<'a>] {
        &self.entries[..self.count]
    }

    pub fn add(&mut self, entry: Entry<'a>) -> bool {
        if self.count == MAX_ENTRIES {
            return false;
        }
        self.entries[self.count] = entry;
        self.count += 1;
        true
    }

    pub fn has(&self, volume: &str, kind: Kind, path: &str) -> bool {
        self.entries()
            .iter()
            .any(|e| e.kind == kind && e.path.eq_ignore_ascii_case(path) && e.volume == Some(volume))
    }

    pub fn finish(&mut self) -> Result<(), Error> {
        if self.count == 0 {
            return Err(Error::Config(0, "no entries and nothing was detected"));
        }
        self.default = match self.wanted {
            Default::Index(n) if n < self.count => n,
            Default::Index(_) => return Err(Error::Config(0, "default entry does not exist")),
            Default::Name(name) => self
                .entries()
                .iter()
                .position(|e| e.name == name)
                .or_else(|| self.entries().iter().position(|e| e.name.starts_with(name)))
                .ok_or(Error::Config(0, "no entry has the default name"))?,
        };
        Ok(())
    }
}

const ARENA_BYTES: usize = 8192;

struct Arena {
    buf: core::cell::UnsafeCell<[u8; ARENA_BYTES]>,
    used: core::cell::Cell<usize>,
}

unsafe impl Sync for Arena {}

static ARENA: Arena = Arena {
    buf: core::cell::UnsafeCell::new([0; ARENA_BYTES]),
    used: core::cell::Cell::new(0),
};

struct Cursor<'b> {
    buf: &'b mut [u8],
    len: usize,
}

impl core::fmt::Write for Cursor<'_> {
    fn write_str(&mut self, s: &str) -> core::fmt::Result {
        let end = self.len.checked_add(s.len()).filter(|&e| e <= self.buf.len());
        let end = end.ok_or(core::fmt::Error)?;
        self.buf[self.len..end].copy_from_slice(s.as_bytes());
        self.len = end;
        Ok(())
    }
}

pub fn format_into<'b>(buf: &'b mut [u8], args: core::fmt::Arguments) -> Option<&'b str> {
    let mut c = Cursor { buf, len: 0 };
    core::fmt::write(&mut c, args).ok()?;
    let len = c.len;
    core::str::from_utf8(&c.buf[..len]).ok()
}

pub fn intern(args: core::fmt::Arguments) -> Option<&'static str> {
    let start = ARENA.used.get();
    let free = unsafe { &mut (&mut *ARENA.buf.get())[start..] };
    let len = format_into(free, args)?.len();
    ARENA.used.set(start + len);
    let bytes = unsafe { core::slice::from_raw_parts((ARENA.buf.get() as *const u8).add(start), len) };
    core::str::from_utf8(bytes).ok()
}
