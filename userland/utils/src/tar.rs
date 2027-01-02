use std::collections::HashMap;
use std::fs::{self, File, FileTimes, Metadata, OpenOptions};
use std::io::{self, BufReader, BufWriter, Read, Write};
use std::os::unix::fs::{DirBuilderExt, FileTypeExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Component, Path, PathBuf};
use std::time::{Duration, SystemTime};

use hxposix::mode;

use crate::archive::{Entry, Kind, Reader, Writer};
use crate::util::{Flags, MONTHS, Status, Tool, civil, finish, group_name, output, user_name};

const USAGE: &str = "{-c | -t | -x} [-kOpv] [-f archive] [-C directory] [file ...]";
const OPTIONS: &str = "ctxkOpvf:C:";
const SPECIAL_BITS: u32 = 0o7000;

struct Order {
    archive: Option<String>,
    operands: Vec<String>,
    verbose: bool,
    keep: bool,
    to_output: bool,
    as_root: bool,
    exact: bool,
}

#[derive(Clone, Copy)]
enum Action {
    Create,
    List,
    Extract,
}

fn dashed(args: &[String]) -> Vec<String> {
    let Some((first, rest)) = args.split_first() else {
        return Vec::new();
    };
    if first.starts_with('-') {
        return args.to_vec();
    }
    let mut values = rest.iter().cloned();
    let mut out = Vec::new();
    for letter in first.chars() {
        out.push(format!("-{letter}"));
        if matches!(letter, 'f' | 'C') {
            out.extend(values.next());
        }
    }
    out.extend(values);
    out
}

fn file_type(meta: &Metadata) -> Option<Kind> {
    let kind = meta.file_type();
    if kind.is_dir() {
        Some(Kind::Directory)
    } else if kind.is_symlink() {
        Some(Kind::SymbolicLink)
    } else if kind.is_fifo() {
        Some(Kind::Fifo)
    } else if kind.is_file() {
        Some(Kind::File)
    } else {
        None
    }
}

struct Creation<W: Write> {
    writer: Writer<W>,
    linked: HashMap<(u64, u64), PathBuf>,
    archive: Option<(u64, u64)>,
    verbose: bool,
}

impl<W: Write> Creation<W> {
    fn add(&mut self, tool: &mut Tool, path: &Path) -> io::Result<()> {
        let shown = path.to_string_lossy().into_owned();
        let meta = match fs::symlink_metadata(path) {
            Ok(meta) => meta,
            Err(e) => {
                tool.fail(&shown, &e);
                return Ok(());
            }
        };
        let identity = (meta.dev(), meta.ino());
        if self.archive == Some(identity) {
            return Ok(());
        }
        let Some(kind) = file_type(&meta) else {
            tool.warn(format!("{shown}: this kind of file is not archived"));
            return Ok(());
        };
        let mut entry = Entry {
            path: stored_name(path),
            kind,
            mode: meta.mode() & 0o7777,
            uid: meta.uid(),
            gid: meta.gid(),
            owner: user_name(meta.uid()),
            group: group_name(meta.gid()),
            size: 0,
            modified: meta.mtime(),
            link: PathBuf::new(),
        };
        if entry.path.as_os_str().is_empty() {
            entry.path = PathBuf::from(".");
        }
        if self.verbose {
            eprintln!("a {}", entry.path.display());
        }
        let written = match kind {
            Kind::File if meta.nlink() > 1 && self.linked.contains_key(&identity) => {
                entry.kind = Kind::HardLink;
                entry.link = self.linked[&identity].clone();
                self.writer.entry(&entry, &mut io::empty())
            }
            Kind::File => match File::open(path) {
                Ok(mut file) => {
                    entry.size = meta.len();
                    self.linked.insert(identity, entry.path.clone());
                    self.writer.entry(&entry, &mut file)
                }
                Err(e) => {
                    tool.fail(&shown, &e);
                    return Ok(());
                }
            },
            Kind::SymbolicLink => {
                entry.link = fs::read_link(path)?;
                self.writer.entry(&entry, &mut io::empty())
            }
            _ => self.writer.entry(&entry, &mut io::empty()),
        };
        match written {
            Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => tool.fail(&shown, &e),
            other => other?,
        }
        match kind {
            Kind::Directory => self.add_directory(tool, path),
            _ => Ok(()),
        }
    }

    fn add_directory(&mut self, tool: &mut Tool, path: &Path) -> io::Result<()> {
        let mut names = Vec::new();
        match fs::read_dir(path) {
            Ok(entries) => names.extend(entries.flatten().map(|entry| entry.path())),
            Err(e) => tool.fail(&path.to_string_lossy(), &e),
        }
        names.sort_unstable();
        names.iter().try_for_each(|name| self.add(tool, name))
    }
}

fn stored_name(path: &Path) -> PathBuf {
    path.components()
        .filter(|part| !matches!(part, Component::RootDir | Component::CurDir))
        .collect()
}

fn safe_name(path: &Path) -> Option<PathBuf> {
    let climbs = path.components().any(|part| matches!(part, Component::ParentDir));
    (!climbs).then(|| stored_name(path))
}

fn passes_through_link(path: &Path) -> bool {
    path.ancestors()
        .skip(1)
        .any(|above| fs::symlink_metadata(above).is_ok_and(|meta| meta.file_type().is_symlink()))
}

fn chosen(entry: &Entry, operands: &[String]) -> bool {
    let name = stored_name(&entry.path);
    operands.is_empty()
        || operands
            .iter()
            .any(|wanted| name.starts_with(stored_name(Path::new(wanted))))
}

fn time(seconds: i64) -> SystemTime {
    SystemTime::UNIX_EPOCH + Duration::from_secs(u64::try_from(seconds).unwrap_or(0))
}

struct Extraction<'a> {
    order: &'a Order,
    directories: Vec<(PathBuf, Entry)>,
    umask: u32,
}

impl Extraction<'_> {
    fn mode_of(&self, entry: &Entry) -> u32 {
        match self.order.exact {
            true => entry.mode,
            false => entry.mode & !SPECIAL_BITS & !self.umask,
        }
    }

    fn settle(&self, path: &Path, entry: &Entry) -> io::Result<()> {
        if self.order.as_root {
            let uid = hxposix::user::by_name(&entry.owner).map_or(entry.uid, |user| user.uid);
            let gid = hxposix::user::group_by_name(&entry.group).map_or(entry.gid, |group| group.gid);
            std::os::unix::fs::lchown(path, Some(uid), Some(gid))?;
        }
        if entry.kind == Kind::SymbolicLink {
            return Ok(());
        }
        fs::set_permissions(path, fs::Permissions::from_mode(self.mode_of(entry)))?;
        match entry.kind {
            Kind::File | Kind::Directory => {
                File::open(path)?.set_times(FileTimes::new().set_modified(time(entry.modified)))
            }
            _ => Ok(()),
        }
    }

    fn make_room(&self, path: &Path, entry: &Entry) -> io::Result<bool> {
        if let Some(above) = path.parent().filter(|above| !above.as_os_str().is_empty()) {
            fs::create_dir_all(above)?;
        }
        let Ok(meta) = fs::symlink_metadata(path) else {
            return Ok(true);
        };
        if entry.kind == Kind::Directory && meta.is_dir() {
            return Ok(true);
        }
        if self.order.keep {
            return Ok(false);
        }
        match meta.is_dir() {
            true => fs::remove_dir(path).map(|()| true),
            false => fs::remove_file(path).map(|()| true),
        }
    }

    fn unpack<R: Read>(&mut self, reader: &mut Reader<R>, entry: &Entry) -> io::Result<()> {
        let refused = |text| Err(io::Error::new(io::ErrorKind::InvalidInput, text));
        let Some(path) = safe_name(&entry.path) else {
            return refused("a name with .. is not extracted");
        };
        if path.as_os_str().is_empty() {
            return Ok(());
        }
        if passes_through_link(&path) {
            return refused("the path leads through a symbolic link");
        }
        if !self.make_room(&path, entry)? {
            return Ok(());
        }
        match entry.kind {
            Kind::Directory => {
                if !path.is_dir() {
                    fs::DirBuilder::new().mode(0o700).create(&path)?;
                }
                self.directories.push((path, entry.clone()));
                return Ok(());
            }
            Kind::File => {
                let mut file = OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .mode(0o600)
                    .open(&path)?;
                reader.body(entry.size, &mut file)?;
            }
            Kind::HardLink => {
                let Some(original) = safe_name(&entry.link).filter(|link| !passes_through_link(link)) else {
                    return refused("a link leads outside the archive");
                };
                return fs::hard_link(original, &path);
            }
            Kind::SymbolicLink => std::os::unix::fs::symlink(&entry.link, &path)?,
            Kind::Fifo => {
                let name = path.to_string_lossy();
                hxposix::fd::make_fifo(&name, 0o600).map_err(|e| io::Error::from_raw_os_error(e.0))?;
            }
            Kind::Device => return refused("device files are not extracted"),
        }
        self.settle(&path, entry)
    }

    fn finish(self, tool: &mut Tool) {
        for (path, entry) in self.directories.iter().rev() {
            let replaced = !fs::symlink_metadata(path).is_ok_and(|meta| meta.is_dir()) || passes_through_link(path);
            if !replaced && let Err(e) = self.settle(path, entry) {
                tool.fail(&path.to_string_lossy(), &e);
            }
        }
    }
}

fn describe_entry(out: &mut impl Write, entry: &Entry, verbose: bool) -> io::Result<()> {
    if !verbose {
        return writeln!(out, "{}", entry.path.display());
    }
    let letter = match entry.kind {
        Kind::File | Kind::HardLink => '-',
        Kind::SymbolicLink => 'l',
        Kind::Directory => 'd',
        Kind::Fifo => 'p',
        Kind::Device => 'c',
    };
    let (year, month, day, hour, minute, _) = civil(entry.modified);
    let link = match entry.kind {
        Kind::SymbolicLink => format!(" -> {}", entry.link.display()),
        Kind::HardLink => format!(" link to {}", entry.link.display()),
        _ => String::new(),
    };
    writeln!(
        out,
        "{} {:<8} {:<8} {:>9} {} {day:>2} {hour:02}:{minute:02} {year} {}{link}",
        mode::listing(entry.mode, letter),
        entry.owner,
        entry.group,
        entry.size,
        MONTHS[month as usize - 1],
        entry.path.display(),
    )
}

fn create(tool: &mut Tool, order: &Order) -> io::Result<()> {
    let (target, archive): (Box<dyn Write>, _) = match &order.archive {
        Some(path) => {
            let file = File::create(path)?;
            let meta = file.metadata()?;
            (Box::new(file), Some((meta.dev(), meta.ino())))
        }
        None => (Box::new(io::stdout()), None),
    };
    let mut creation = Creation {
        writer: Writer::new(BufWriter::with_capacity(64 * 1024, target)),
        linked: HashMap::new(),
        archive,
        verbose: order.verbose,
    };
    order
        .operands
        .iter()
        .try_for_each(|operand| creation.add(tool, Path::new(operand)))?;
    creation.writer.finish()
}

fn input(order: &Order) -> io::Result<Reader<BufReader<Box<dyn Read>>>> {
    let source: Box<dyn Read> = match &order.archive {
        Some(path) => Box::new(File::open(path)?),
        None => Box::new(io::stdin()),
    };
    Ok(Reader::new(BufReader::with_capacity(64 * 1024, source)))
}

fn list(tool: &mut Tool, mut reader: Reader<impl Read>, order: &Order) -> io::Result<()> {
    let mut out = output();
    while let Some(entry) = reader.next()? {
        if chosen(&entry, &order.operands) {
            describe_entry(&mut out, &entry, order.verbose)?;
        }
    }
    finish(&mut out, tool);
    Ok(())
}

fn extract(tool: &mut Tool, mut reader: Reader<impl Read>, order: &Order) -> io::Result<()> {
    let mut extraction = Extraction {
        order,
        directories: Vec::new(),
        umask: u32::from(hxposix::fd::umask()),
    };
    let mut out = output();
    while let Some(entry) = reader.next()? {
        if !chosen(&entry, &order.operands) {
            continue;
        }
        if order.to_output {
            reader.body(entry.size, &mut out)?;
            continue;
        }
        if order.verbose {
            eprintln!("x {}", entry.path.display());
        }
        match extraction.unpack(&mut reader, &entry) {
            Err(e) if e.kind() == io::ErrorKind::InvalidData => return Err(e),
            Err(e) => tool.fail(&entry.path.to_string_lossy(), &e),
            Ok(()) => {}
        }
    }
    extraction.finish(tool);
    finish(&mut out, tool);
    Ok(())
}

pub fn tar(tool: &mut Tool, args: &[String]) -> Status {
    let flags = match Flags::parse(&dashed(args), OPTIONS) {
        Ok(flags) => flags,
        Err(e) => {
            tool.warn(e);
            return tool.usage(USAGE);
        }
    };
    let action = match (flags.has('c'), flags.has('t'), flags.has('x')) {
        (true, false, false) if !flags.operands.is_empty() => Action::Create,
        (false, true, false) => Action::List,
        (false, false, true) => Action::Extract,
        _ => return tool.usage(USAGE),
    };
    let here = std::env::current_dir().unwrap_or_default();
    let as_root = hxposix::user::euid() == 0;
    let order = Order {
        archive: flags
            .value('f')
            .filter(|name| *name != "-")
            .map(|name| here.join(name).to_string_lossy().into_owned()),
        operands: flags.operands.clone(),
        verbose: flags.has('v'),
        keep: flags.has('k'),
        to_output: flags.has('O'),
        as_root,
        exact: flags.has('p') || as_root,
    };
    if let Some(directory) = flags.value('C')
        && let Err(e) = std::env::set_current_dir(directory)
    {
        tool.fail(directory, &e);
        return tool.status;
    }
    let done = match action {
        Action::Create => create(tool, &order),
        Action::List => input(&order).and_then(|reader| list(tool, reader, &order)),
        Action::Extract => input(&order).and_then(|reader| extract(tool, reader, &order)),
    };
    if let Err(e) = done {
        tool.fail(order.archive.as_deref().unwrap_or("standard input"), &e);
    }
    tool.status
}
