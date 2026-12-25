use std::fs::{self, File, OpenOptions, Permissions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::os::unix::fs::{PermissionsExt, chown};
use std::path::{Path, PathBuf};
use std::time::Instant;

use hxposix::{mode, user};

use crate::util::{Flags, Status, Tool, describe};

const DEFAULT_BLOCK: usize = 512;
const LARGEST_BLOCK: usize = 64 << 20;
const PROGRAM_MODE: u32 = 0o755;
const DIRECTORY_MODE: u32 = 0o755;

fn number(text: &str) -> Option<u64> {
    text.split('x').try_fold(1u64, |product, factor| {
        let (digits, unit) = match factor.as_bytes().last()? {
            b'b' => (&factor[..factor.len() - 1], 512),
            b'k' | b'K' => (&factor[..factor.len() - 1], 1 << 10),
            b'm' | b'M' => (&factor[..factor.len() - 1], 1 << 20),
            b'g' | b'G' => (&factor[..factor.len() - 1], 1 << 30),
            _ => (factor, 1),
        };
        product.checked_mul(digits.parse::<u64>().ok()?)?.checked_mul(unit)
    })
}

fn block(text: &str) -> Option<usize> {
    let size = usize::try_from(number(text)?).ok()?;
    (1..=LARGEST_BLOCK).contains(&size).then_some(size)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Letters {
    Kept,
    Lower,
    Upper,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Report {
    Full,
    WithoutSpeed,
    Nothing,
}

struct Plan {
    input: Option<String>,
    output: Option<String>,
    input_block: usize,
    output_block: usize,
    joined: bool,
    count: Option<u64>,
    skip: u64,
    seek: u64,
    letters: Letters,
    swab: bool,
    keep_going: bool,
    keep_length: bool,
    pad: bool,
    flush: bool,
    report: Report,
}

impl Plan {
    fn parse(args: &[String]) -> Result<Self, String> {
        let mut plan = Self {
            input: None,
            output: None,
            input_block: DEFAULT_BLOCK,
            output_block: DEFAULT_BLOCK,
            joined: false,
            count: None,
            skip: 0,
            seek: 0,
            letters: Letters::Kept,
            swab: false,
            keep_going: false,
            keep_length: false,
            pad: false,
            flush: false,
            report: Report::Full,
        };
        for arg in args {
            let bad = || format!("bad operand: {arg}");
            let (name, value) = arg.split_once('=').ok_or_else(bad)?;
            match name {
                "if" => plan.input = Some(value.to_string()),
                "of" => plan.output = Some(value.to_string()),
                "ibs" => plan.input_block = block(value).ok_or_else(bad)?,
                "obs" => plan.output_block = block(value).ok_or_else(bad)?,
                "bs" => {
                    plan.input_block = block(value).ok_or_else(bad)?;
                    plan.output_block = plan.input_block;
                    plan.joined = true;
                }
                "count" => plan.count = Some(number(value).ok_or_else(bad)?),
                "skip" | "iseek" => plan.skip = number(value).ok_or_else(bad)?,
                "seek" | "oseek" => plan.seek = number(value).ok_or_else(bad)?,
                "status" => {
                    plan.report = match value {
                        "none" => Report::Nothing,
                        "noxfer" => Report::WithoutSpeed,
                        _ => return Err(bad()),
                    }
                }
                "conv" => value
                    .split(',')
                    .try_for_each(|name| plan.convert(name).ok_or_else(bad))?,
                _ => return Err(bad()),
            }
        }
        Ok(plan)
    }

    fn convert(&mut self, name: &str) -> Option<()> {
        match name {
            "lcase" => self.letters = Letters::Lower,
            "ucase" => self.letters = Letters::Upper,
            "swab" => self.swab = true,
            "noerror" => self.keep_going = true,
            "notrunc" => self.keep_length = true,
            "sync" => self.pad = true,
            "fsync" => self.flush = true,
            _ => return None,
        }
        Some(())
    }

    fn changes_bytes(&self) -> bool {
        self.swab || self.letters != Letters::Kept
    }

    fn change(&self, data: &mut [u8]) {
        if self.swab {
            data.as_chunks_mut::<2>().0.iter_mut().for_each(|pair| pair.reverse());
        }
        match self.letters {
            Letters::Kept => {}
            Letters::Lower => data.make_ascii_lowercase(),
            Letters::Upper => data.make_ascii_uppercase(),
        }
    }
}

#[derive(Default)]
struct Tally {
    whole_in: u64,
    part_in: u64,
    whole_out: u64,
    part_out: u64,
    bytes: u64,
}

impl Tally {
    fn wrote(&mut self, length: usize, block: usize) {
        match length == block {
            true => self.whole_out += 1,
            false => self.part_out += 1,
        }
        self.bytes += length as u64;
    }

    fn print(&self, since: Instant, report: Report) {
        if report == Report::Nothing {
            return;
        }
        eprintln!("{}+{} records in", self.whole_in, self.part_in);
        eprintln!("{}+{} records out", self.whole_out, self.part_out);
        if report == Report::Full {
            let seconds = since.elapsed().as_secs_f64();
            let speed = self.bytes as f64 / seconds.max(f64::MIN_POSITIVE);
            eprintln!(
                "{} bytes transferred in {seconds:.6} secs ({speed:.0} bytes/sec)",
                self.bytes
            );
        }
    }
}

fn read_once(input: &mut dyn Read, buffer: &mut [u8]) -> io::Result<usize> {
    loop {
        match input.read(buffer) {
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            outcome => return outcome,
        }
    }
}

fn skip_input(input: &mut File, plan: &Plan) -> io::Result<()> {
    let distance = plan.skip.saturating_mul(plan.input_block as u64);
    let Ok(signed) = i64::try_from(distance) else {
        return Err(io::ErrorKind::InvalidInput.into());
    };
    if distance == 0 || input.seek(SeekFrom::Current(signed)).is_ok() {
        return Ok(());
    }
    let mut buffer = vec![0; plan.input_block];
    for _ in 0..plan.skip {
        if read_once(input, &mut buffer)? == 0 {
            break;
        }
    }
    Ok(())
}

fn standard(fd: hxposix::fd::Fd) -> io::Result<File> {
    use std::os::fd::FromRawFd;
    let copy = hxposix::fd::duplicate(fd, 3).map_err(|e| io::Error::from_raw_os_error(e.0))?;
    Ok(unsafe { File::from_raw_fd(copy) })
}

fn open_output(plan: &Plan) -> io::Result<File> {
    let start = plan.seek.saturating_mul(plan.output_block as u64);
    let mut file = match &plan.output {
        None => standard(1)?,
        Some(path) => {
            let file = OpenOptions::new().write(true).create(true).truncate(false).open(path)?;
            if !plan.keep_length && file.metadata()?.is_file() {
                file.set_len(start)?;
            }
            file
        }
    };
    if start > 0 {
        file.seek(SeekFrom::Start(start))?;
    }
    Ok(file)
}

struct Copy<'a> {
    plan: &'a Plan,
    tally: Tally,
    pending: Vec<u8>,
}

impl Copy<'_> {
    fn emit(&mut self, output: &mut File, data: &[u8]) -> io::Result<()> {
        output.write_all(data)?;
        self.tally.wrote(data.len(), self.plan.output_block);
        Ok(())
    }

    fn accept(&mut self, output: &mut File, data: &[u8]) -> io::Result<()> {
        if self.plan.joined {
            return self.emit(output, data);
        }
        self.pending.extend_from_slice(data);
        let size = self.plan.output_block;
        let whole = self.pending.len() / size * size;
        let ready: Vec<u8> = self.pending.drain(..whole).collect();
        ready.chunks(size).try_for_each(|chunk| self.emit(output, chunk))
    }

    fn run(&mut self, tool: &mut Tool, input: &mut File, output: &mut File) -> io::Result<()> {
        let plan = self.plan;
        let mut buffer = vec![0; plan.input_block];
        while plan
            .count
            .is_none_or(|limit| self.tally.whole_in + self.tally.part_in < limit)
        {
            let got = match read_once(input, &mut buffer) {
                Ok(0) => break,
                Ok(got) => got,
                Err(e) if plan.keep_going => {
                    tool.fail(plan.input.as_deref().unwrap_or("stdin"), &e);
                    input.seek(SeekFrom::Current(plan.input_block as i64))?;
                    self.tally.part_in += 1;
                    if plan.pad {
                        buffer.fill(0);
                        self.accept(output, &buffer)?;
                    }
                    continue;
                }
                Err(e) => return Err(e),
            };
            match got == plan.input_block {
                true => self.tally.whole_in += 1,
                false => self.tally.part_in += 1,
            }
            let length = match plan.pad {
                true => {
                    buffer[got..].fill(0);
                    buffer.len()
                }
                false => got,
            };
            if plan.changes_bytes() {
                plan.change(&mut buffer[..length]);
            }
            self.accept(output, &buffer[..length])?;
        }
        let rest = core::mem::take(&mut self.pending);
        if !rest.is_empty() {
            self.emit(output, &rest)?;
        }
        match plan.flush {
            true => output.sync_all(),
            false => Ok(()),
        }
    }
}

pub fn dd(tool: &mut Tool, args: &[String]) -> Status {
    let plan = match Plan::parse(args) {
        Ok(plan) => plan,
        Err(e) => {
            tool.warn(e);
            return tool.status;
        }
    };
    let since = Instant::now();
    let opened = plan.input.as_ref().map_or_else(|| standard(0), File::open);
    let mut input = match opened {
        Ok(input) => input,
        Err(e) => {
            tool.fail(plan.input.as_deref().unwrap_or("stdin"), &e);
            return tool.status;
        }
    };
    let mut output = match open_output(&plan) {
        Ok(output) => output,
        Err(e) => {
            tool.fail(plan.output.as_deref().unwrap_or("stdout"), &e);
            return tool.status;
        }
    };
    let mut copy = Copy {
        plan: &plan,
        tally: Tally::default(),
        pending: Vec::new(),
    };
    let done = skip_input(&mut input, &plan).and_then(|()| copy.run(tool, &mut input, &mut output));
    if let Err(e) = done {
        tool.warn(describe(&e));
    }
    copy.tally.print(since, plan.report);
    tool.status
}

pub fn link(tool: &mut Tool, args: &[String]) -> Status {
    let [from, to] = args else {
        return tool.usage("file1 file2");
    };
    if let Err(e) = fs::hard_link(from, to) {
        tool.fail(to, &e);
    }
    tool.status
}

pub fn unlink(tool: &mut Tool, args: &[String]) -> Status {
    let [path] = args else {
        return tool.usage("file");
    };
    if let Err(e) = fs::remove_file(path) {
        tool.fail(path, &e);
    }
    tool.status
}

struct Installed {
    mode: u32,
    owner: Option<u32>,
    group: Option<u32>,
    keep_times: bool,
}

impl Installed {
    fn settle(&self, path: &Path) -> io::Result<()> {
        if self.owner.is_some() || self.group.is_some() {
            chown(path, self.owner, self.group)?;
        }
        fs::set_permissions(path, Permissions::from_mode(self.mode))
    }

    fn place(&self, from: &str, to: &Path) -> io::Result<()> {
        let mut input = File::open(from)?;
        let meta = input.metadata()?;
        if meta.is_dir() {
            return Err(io::ErrorKind::IsADirectory.into());
        }
        let mut name = to.file_name().ok_or(io::ErrorKind::InvalidInput)?.to_os_string();
        name.push(format!(".{}", std::process::id()));
        let staged = to.with_file_name(name);
        let placed = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&staged)
            .and_then(|mut output| {
                io::copy(&mut input, &mut output)?;
                match self.keep_times {
                    true => output.set_modified(meta.modified()?),
                    false => Ok(()),
                }
            })
            .and_then(|()| self.settle(&staged))
            .and_then(|()| fs::rename(&staged, to));
        placed.inspect_err(|_| {
            let _ = fs::remove_file(&staged);
        })
    }

    fn directory(&self, path: &Path) -> io::Result<()> {
        match path.is_dir() {
            true => {}
            false => {
                fs::create_dir_all(path)?;
            }
        }
        self.settle(path)
    }
}

const INSTALL_USAGE: &str = "[-Dcp] [-m mode] [-o owner] [-g group] file ... target | -d directory ...";

fn installed(tool: &mut Tool, flags: &Flags) -> Option<Installed> {
    let default = if flags.has('d') { DIRECTORY_MODE } else { PROGRAM_MODE };
    let mode = match flags.value('m').map(|spec| mode::apply(spec, 0, flags.has('d'), 0)) {
        None => default,
        Some(Ok(mode)) => mode,
        Some(Err(_)) => {
            tool.warn("invalid file mode");
            return None;
        }
    };
    let find = |text: Option<&str>, by_name: &dyn Fn(&str) -> Option<u32>| match text {
        None => Some(None),
        Some(text) => user::parse_id(text, by_name).map(Some),
    };
    let owner = find(flags.value('o'), &|n| user::by_name(n).map(|u| u.uid));
    let group = find(flags.value('g'), &|n| user::group_by_name(n).map(|g| g.gid));
    let (Some(owner), Some(group)) = (owner, group) else {
        tool.warn("unknown user or group");
        return None;
    };
    Some(Installed {
        mode,
        owner,
        group,
        keep_times: flags.has('p'),
    })
}

pub fn install(tool: &mut Tool, args: &[String]) -> Status {
    let flags = match Flags::parse(args, "cdDpm:o:g:") {
        Ok(flags) if !flags.operands.is_empty() => flags,
        _ => return tool.usage(INSTALL_USAGE),
    };
    let Some(how) = installed(tool, &flags) else {
        return tool.status;
    };
    if flags.has('d') {
        for path in &flags.operands {
            if let Err(e) = how.directory(Path::new(path)) {
                tool.fail(path, &e);
            }
        }
        return tool.status;
    }
    let Some((target, sources)) = flags.operands.split_last().filter(|(_, sources)| !sources.is_empty()) else {
        return tool.usage(INSTALL_USAGE);
    };
    let target = PathBuf::from(target);
    let into = target.is_dir();
    if !into && sources.len() > 1 {
        tool.warn(format!("{}: not a directory", target.display()));
        return tool.status;
    }
    for source in sources {
        let to = match (into, Path::new(source).file_name()) {
            (true, Some(name)) => target.join(name),
            _ => target.clone(),
        };
        let ready = match to.parent().filter(|_| flags.has('D')) {
            Some(parent) => fs::create_dir_all(parent),
            None => Ok(()),
        };
        if let Err(e) = ready.and_then(|()| how.place(source, &to)) {
            tool.fail(source, &e);
        }
    }
    tool.status
}
