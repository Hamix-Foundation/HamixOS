use std::fs::{self, FileTimes, Metadata};
use std::io::{self, Write};
use std::os::unix::fs::{DirBuilderExt, FileTypeExt, MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use hxposix::mode;

use crate::util::{Flags, MONTHS, Status, Tool, civil, describe, finish, group_name, output, user_name};

const DEFAULT_COLUMNS: usize = 80;
const HALF_YEAR_SECONDS: i64 = 365 * 86_400 / 2;

fn kind_letter(meta: &Metadata) -> char {
    let t = meta.file_type();
    if t.is_dir() {
        'd'
    } else if t.is_symlink() {
        'l'
    } else if t.is_char_device() {
        'c'
    } else if t.is_block_device() {
        'b'
    } else if t.is_fifo() {
        'p'
    } else if t.is_socket() {
        's'
    } else {
        '-'
    }
}

fn classify(meta: &Metadata) -> &'static str {
    let t = meta.file_type();
    if t.is_dir() {
        "/"
    } else if t.is_fifo() {
        "|"
    } else if t.is_symlink() {
        "@"
    } else if meta.mode() & 0o111 != 0 {
        "*"
    } else {
        ""
    }
}

struct Entry {
    name: String,
    meta: Metadata,
    target: Option<PathBuf>,
}

impl Entry {
    fn new(name: String, meta: Metadata, path: &Path) -> Self {
        let target = match meta.file_type().is_symlink() {
            true => fs::read_link(path).ok(),
            false => None,
        };
        Self { name, meta, target }
    }
}

struct Listing<'a> {
    flags: &'a Flags,
    out: io::BufWriter<io::Stdout>,
    columns: Option<usize>,
}

impl Listing<'_> {
    fn sort(&self, entries: &mut [Entry]) {
        if self.flags.has('t') {
            entries.sort_by(|a, b| b.meta.mtime().cmp(&a.meta.mtime()).then(a.name.cmp(&b.name)));
        } else if self.flags.has('S') {
            entries.sort_by(|a, b| b.meta.len().cmp(&a.meta.len()).then(a.name.cmp(&b.name)));
        } else {
            entries.sort_by(|a, b| a.name.cmp(&b.name));
        }
        if self.flags.has('r') {
            entries.reverse();
        }
    }

    fn label(&self, e: &Entry) -> String {
        let mut label = e.name.clone();
        if self.flags.has('F') {
            label.push_str(classify(&e.meta));
        }
        if self.flags.has('i') {
            label = format!("{} {label}", e.meta.ino());
        }
        label
    }

    fn long(&mut self, entries: &[Entry]) -> io::Result<()> {
        let numeric = self.flags.has('n');
        let now = now_seconds();
        let rows: Vec<[String; 6]> = entries
            .iter()
            .map(|e| {
                let m = &e.meta;
                let (owner, group) = match numeric {
                    true => (m.uid().to_string(), m.gid().to_string()),
                    false => (user_name(m.uid()), group_name(m.gid())),
                };
                let (year, month, day, hour, minute, _) = civil(m.mtime());
                let recent = (now - m.mtime()).abs() < HALF_YEAR_SECONDS;
                let clock = match recent {
                    true => format!("{hour:02}:{minute:02}"),
                    false => format!(" {year}"),
                };
                [
                    mode::listing(m.mode(), kind_letter(m)),
                    m.nlink().to_string(),
                    owner,
                    group,
                    m.len().to_string(),
                    format!("{} {day:>2} {clock}", MONTHS[(month - 1) as usize]),
                ]
            })
            .collect();
        let width = |k: usize| rows.iter().map(|r| r[k].len()).max().unwrap_or(0);
        let widths = [width(1), width(2), width(3), width(4)];
        if entries.len() > 1 || self.flags.operands.is_empty() {
            let blocks: u64 = entries.iter().map(|e| e.meta.blocks()).sum();
            writeln!(self.out, "total {}", blocks.div_ceil(2))?;
        }
        for (row, e) in rows.iter().zip(entries) {
            writeln!(
                self.out,
                "{} {:>w1$} {:<w2$} {:<w3$} {:>w4$} {} {}{}",
                row[0],
                row[1],
                row[2],
                row[3],
                row[4],
                row[5],
                self.label(e),
                e.target
                    .as_ref()
                    .map(|t| format!(" -> {}", t.display()))
                    .unwrap_or_default(),
                w1 = widths[0],
                w2 = widths[1],
                w3 = widths[2],
                w4 = widths[3]
            )?;
        }
        Ok(())
    }

    fn short(&mut self, entries: &[Entry]) -> io::Result<()> {
        let labels: Vec<String> = entries.iter().map(|e| self.label(e)).collect();
        let Some(columns) = self.columns.filter(|_| !self.flags.has('1')) else {
            for l in labels {
                writeln!(self.out, "{l}")?;
            }
            return Ok(());
        };
        let widest = labels.iter().map(|l| l.chars().count()).max().unwrap_or(0) + 2;
        let per_row = (columns / widest).max(1);
        let rows = labels.len().div_ceil(per_row);
        for r in 0..rows {
            let mut line = String::new();
            for c in 0..per_row {
                if let Some(label) = labels.get(c * rows + r) {
                    let pad = widest - label.chars().count();
                    line.push_str(label);
                    if (c + 1) * rows + r < labels.len() {
                        line.push_str(&" ".repeat(pad));
                    }
                }
            }
            writeln!(self.out, "{line}")?;
        }
        Ok(())
    }

    fn print(&mut self, entries: &[Entry]) -> io::Result<()> {
        match self.flags.has('l') || self.flags.has('n') {
            true => self.long(entries),
            false => self.short(entries),
        }
    }

    fn directory(&mut self, tool: &mut Tool, path: &str) -> io::Result<()> {
        let read = match fs::read_dir(path) {
            Ok(r) => r,
            Err(e) => {
                tool.fail(path, &e);
                return Ok(());
            }
        };
        let all = self.flags.has('a');
        let almost = self.flags.has('A');
        let mut entries = Vec::new();
        if all {
            for dot in [".", ".."] {
                if let Ok(meta) = fs::metadata(Path::new(path).join(dot)) {
                    entries.push(Entry {
                        name: dot.into(),
                        meta,
                        target: None,
                    });
                }
            }
        }
        for item in read.flatten() {
            let name = item.file_name().to_string_lossy().into_owned();
            if name.starts_with('.') && !all && !almost {
                continue;
            }
            match fs::symlink_metadata(item.path()) {
                Ok(meta) => entries.push(Entry::new(name, meta, &item.path())),
                Err(e) => tool.fail(&item.path().to_string_lossy(), &e),
            }
        }
        self.sort(&mut entries);
        self.print(&entries)?;
        if self.flags.has('R') {
            for e in entries
                .iter()
                .filter(|e| e.meta.is_dir() && e.name != "." && e.name != "..")
            {
                let sub = format!("{}/{}", path.trim_end_matches('/'), e.name);
                writeln!(self.out, "\n{sub}:")?;
                self.directory(tool, &sub)?;
            }
        }
        Ok(())
    }
}

pub fn ls(tool: &mut Tool, args: &[String]) -> Status {
    let flags = match Flags::parse(args, "aAlndRFi1rtSC") {
        Ok(f) => f,
        Err(e) => {
            tool.warn(e);
            return tool.usage("[-aAdFilnRrSt1] [file ...]");
        }
    };
    let terminal = hxposix::terminal::is_terminal(1);
    let columns = match (terminal || flags.has('C'), hxposix::terminal::size(1)) {
        (false, _) => None,
        (true, Some((_, cols))) => Some(usize::from(cols)),
        (true, None) => Some(DEFAULT_COLUMNS),
    };
    let mut listing = Listing {
        flags: &flags,
        out: output(),
        columns,
    };
    let targets = match flags.operands.is_empty() {
        true => vec![".".to_string()],
        false => flags.operands.clone(),
    };
    let mut files = Vec::new();
    let mut dirs = Vec::new();
    for t in &targets {
        let meta = match flags.has('l') {
            true => fs::symlink_metadata(t),
            false => fs::metadata(t),
        };
        match meta {
            Ok(meta) if meta.is_dir() && !flags.has('d') => dirs.push(t.clone()),
            Ok(meta) => files.push(Entry::new(t.clone(), meta, Path::new(t))),
            Err(e) => tool.fail(t, &e),
        }
    }
    listing.sort(&mut files);
    let mut result = listing.print(&files);
    let many = targets.len() > 1;
    for (i, d) in dirs.iter().enumerate() {
        if result.is_err() {
            break;
        }
        if many {
            let gap = if i > 0 || !files.is_empty() { "\n" } else { "" };
            result = writeln!(listing.out, "{gap}{d}:");
        }
        if result.is_ok() {
            result = listing.directory(tool, d);
        }
    }
    let mut out = listing.out;
    if let Err(e) = result
        && e.kind() != io::ErrorKind::BrokenPipe
    {
        tool.warn(describe(&e));
    }
    finish(&mut out, tool)
}

pub fn mkdir(tool: &mut Tool, args: &[String]) -> Status {
    let flags = match Flags::parse(args, "pm:") {
        Ok(f) if !f.operands.is_empty() => f,
        _ => return tool.usage("[-p] [-m mode] directory ..."),
    };
    let umask = u32::from(hxposix::fd::umask());
    let wanted = match flags.value('m') {
        Some(spec) => match mode::apply(spec, 0o777 & !umask, true, umask) {
            Ok(m) => Some(m),
            Err(_) => {
                tool.warn(format!("{spec}: invalid file mode"));
                return 1;
            }
        },
        None => None,
    };
    for dir in &flags.operands {
        let mut builder = fs::DirBuilder::new();
        builder.recursive(flags.has('p'));
        let made = builder.mode(0o777).create(dir);
        match made {
            Ok(()) => {
                if let Some(m) = wanted
                    && let Err(e) = fs::set_permissions(dir, fs::Permissions::from_mode(m))
                {
                    tool.fail(dir, &e);
                }
            }
            Err(e) => tool.fail(dir, &e),
        }
    }
    tool.status
}

pub fn rmdir(tool: &mut Tool, args: &[String]) -> Status {
    let flags = match Flags::parse(args, "p") {
        Ok(f) if !f.operands.is_empty() => f,
        _ => return tool.usage("[-p] directory ..."),
    };
    for dir in &flags.operands {
        let mut path = Path::new(dir.trim_end_matches('/')).to_path_buf();
        loop {
            if let Err(e) = fs::remove_dir(&path) {
                tool.fail(&path.to_string_lossy(), &e);
                break;
            }
            if !flags.has('p') || !path.pop() || path.as_os_str().is_empty() {
                break;
            }
        }
    }
    tool.status
}

fn remove_tree(tool: &mut Tool, path: &Path, force: bool) {
    let display = path.to_string_lossy().into_owned();
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.is_dir() => {
            match fs::read_dir(path) {
                Ok(entries) => {
                    for e in entries.flatten() {
                        remove_tree(tool, &e.path(), force);
                    }
                }
                Err(e) => tool.fail(&display, &e),
            }
            if let Err(e) = fs::remove_dir(path) {
                tool.fail(&display, &e);
            }
        }
        Ok(_) => {
            if let Err(e) = fs::remove_file(path) {
                tool.fail(&display, &e);
            }
        }
        Err(e) if !(force && e.kind() == io::ErrorKind::NotFound) => tool.fail(&display, &e),
        Err(_) => {}
    }
}

pub fn rm(tool: &mut Tool, args: &[String]) -> Status {
    let flags = match Flags::parse(args, "rRfid") {
        Ok(f) => f,
        Err(e) => {
            tool.warn(e);
            return tool.usage("[-dfiRr] file ...");
        }
    };
    let force = flags.has('f');
    if flags.operands.is_empty() && !force {
        return tool.usage("[-dfiRr] file ...");
    }
    for target in &flags.operands {
        let last = target.trim_end_matches('/').rsplit('/').next().unwrap_or("");
        if last == "." || last == ".." || target.trim_end_matches('/').is_empty() {
            tool.warn(format!("\"{target}\" may not be removed"));
            continue;
        }
        let path = Path::new(target);
        match fs::symlink_metadata(path) {
            Ok(meta) if meta.is_dir() && (flags.has('r') || flags.has('R')) => remove_tree(tool, path, force),
            Ok(meta) if meta.is_dir() && flags.has('d') => {
                if let Err(e) = fs::remove_dir(path) {
                    tool.fail(target, &e);
                }
            }
            Ok(meta) if meta.is_dir() => tool.warn(format!("{target}: is a directory")),
            Ok(_) => {
                if let Err(e) = fs::remove_file(path) {
                    tool.fail(target, &e);
                }
            }
            Err(e) if !(force && e.kind() == io::ErrorKind::NotFound) => tool.fail(target, &e),
            Err(_) => {}
        }
    }
    tool.status
}

fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let y = if month <= 2 { year - 1 } else { year };
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let mp = (month + 9) % 12;
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

fn stamp_time(text: &str) -> Option<SystemTime> {
    let (digits, seconds) = match text.split_once('.') {
        Some((d, s)) if s.len() == 2 => (d, s.parse::<i64>().ok().filter(|&s| s < 61)?),
        Some(_) => return None,
        None => (text, 0),
    };
    if !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let number = |at: usize| digits[at..at + 2].parse::<i64>().ok();
    let (year, rest) = match digits.len() {
        12 => (digits[..4].parse::<i64>().ok()?, 4),
        10 => {
            let yy = number(0)?;
            (if yy < 69 { 2000 + yy } else { 1900 + yy }, 2)
        }
        8 => (civil(now_seconds()).0, 0),
        _ => return None,
    };
    let (month, day, hour, minute) = (number(rest)?, number(rest + 2)?, number(rest + 4)?, number(rest + 6)?);
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) || hour > 23 || minute > 59 {
        return None;
    }
    let total = days_from_civil(year, month, day) * 86_400 + hour * 3600 + minute * 60 + seconds;
    let total = u64::try_from(total).ok()?;
    Some(SystemTime::UNIX_EPOCH + Duration::from_secs(total))
}

fn now_seconds() -> i64 {
    SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

pub fn touch(tool: &mut Tool, args: &[String]) -> Status {
    let flags = match Flags::parse(args, "acmr:t:") {
        Ok(f) if !f.operands.is_empty() => f,
        _ => return tool.usage("[-acm] [-r file | -t [[CC]YY]MMDDhhmm[.SS]] file ..."),
    };
    let (accessed, modified) = match (flags.value('r'), flags.value('t')) {
        (Some(reference), _) => match fs::metadata(reference) {
            Ok(m) => (m.accessed().ok(), m.modified().ok()),
            Err(e) => {
                tool.fail(reference, &e);
                return tool.status;
            }
        },
        (None, Some(stamp)) => match stamp_time(stamp) {
            Some(t) => (Some(t), Some(t)),
            None => {
                tool.warn(format!("out of range or illegal time specification: {stamp}"));
                return tool.status;
            }
        },
        (None, None) => {
            let now = SystemTime::now();
            (Some(now), Some(now))
        }
    };
    let only = (flags.has('a'), flags.has('m'));
    let mut times = FileTimes::new();
    if let (true, _) | (false, false) = only
        && let Some(t) = accessed
    {
        times = times.set_accessed(t);
    }
    if let (_, true) | (false, false) = only
        && let Some(t) = modified
    {
        times = times.set_modified(t);
    }
    for path in &flags.operands {
        let exists = fs::metadata(path).is_ok();
        if !exists && flags.has('c') {
            continue;
        }
        let opened = match exists {
            true => fs::File::open(path),
            false => fs::OpenOptions::new().create(true).append(true).open(path),
        };
        if let Err(e) = opened.and_then(|f| f.set_times(times)) {
            tool.fail(path, &e);
        }
    }
    tool.status
}

pub fn ln(tool: &mut Tool, args: &[String]) -> Status {
    let flags = match Flags::parse(args, "fs") {
        Ok(f) if !f.operands.is_empty() => f,
        _ => return tool.usage("[-fs] source [target] | source ... directory"),
    };
    let operands = &flags.operands;
    let (sources, target) = match operands.len() {
        1 => (&operands[..], PathBuf::from(".")),
        n => (&operands[..n - 1], PathBuf::from(&operands[n - 1])),
    };
    let into_directory = target.is_dir();
    if sources.len() > 1 && !into_directory {
        tool.warn(format!("{}: Not a directory", target.display()));
        return tool.status;
    }
    for source in sources {
        let name = Path::new(source).file_name().map(PathBuf::from).unwrap_or_default();
        let destination = match into_directory {
            true => target.join(name),
            false => target.clone(),
        };
        if flags.has('f') && fs::symlink_metadata(&destination).is_ok_and(|m| !m.is_dir()) {
            let _ = fs::remove_file(&destination);
        }
        let made = match flags.has('s') {
            true => std::os::unix::fs::symlink(source, &destination),
            false => fs::hard_link(source, &destination),
        };
        if let Err(e) = made {
            tool.fail(&destination.to_string_lossy(), &e);
        }
    }
    tool.status
}

fn copy_file(tool: &mut Tool, from: &Path, to: &Path, preserve: bool) {
    let shown = from.to_string_lossy().into_owned();
    match fs::copy(from, to) {
        Ok(_) => {
            if preserve && let Ok(meta) = fs::metadata(from) {
                let _ = std::os::unix::fs::chown(to, Some(meta.uid()), Some(meta.gid()));
                let _ = fs::set_permissions(to, fs::Permissions::from_mode(meta.mode() & 0o7777));
            }
        }
        Err(e) => tool.fail(&shown, &e),
    }
}

fn copy_tree(tool: &mut Tool, from: &Path, to: &Path, preserve: bool) {
    let shown = from.to_string_lossy().into_owned();
    let meta = match fs::metadata(from) {
        Ok(m) => m,
        Err(e) => return tool.fail(&shown, &e),
    };
    if !meta.is_dir() {
        return copy_file(tool, from, to, preserve);
    }
    if !to.is_dir()
        && let Err(e) = fs::DirBuilder::new().mode(meta.mode() & 0o7777 | 0o700).create(to)
    {
        return tool.fail(&to.to_string_lossy(), &e);
    }
    match fs::read_dir(from) {
        Ok(entries) => {
            for e in entries.flatten() {
                copy_tree(tool, &e.path(), &to.join(e.file_name()), preserve);
            }
        }
        Err(e) => tool.fail(&shown, &e),
    }
    if preserve {
        let _ = fs::set_permissions(to, fs::Permissions::from_mode(meta.mode() & 0o7777));
    }
}

fn targets(tool: &mut Tool, operands: &[String]) -> Option<(Vec<String>, String, bool)> {
    let (last, sources) = operands.split_last()?;
    if sources.is_empty() {
        return None;
    }
    let into_dir = fs::metadata(last).is_ok_and(|m| m.is_dir());
    if sources.len() > 1 && !into_dir {
        tool.warn(format!("{last}: not a directory"));
        return None;
    }
    Some((sources.to_vec(), last.clone(), into_dir))
}

fn destination(source: &str, target: &str, into_dir: bool) -> String {
    match into_dir {
        true => {
            let name = source.trim_end_matches('/').rsplit('/').next().unwrap_or(source);
            format!("{}/{name}", target.trim_end_matches('/'))
        }
        false => target.to_string(),
    }
}

pub fn cp(tool: &mut Tool, args: &[String]) -> Status {
    let flags = match Flags::parse(args, "RrpfiP") {
        Ok(f) => f,
        Err(e) => {
            tool.warn(e);
            return tool.usage("[-fpR] source ... target");
        }
    };
    let Some((sources, target, into_dir)) = targets(tool, &flags.operands) else {
        return tool.usage("[-fpR] source ... target");
    };
    let recursive = flags.has('R') || flags.has('r');
    let preserve = flags.has('p');
    for source in &sources {
        let to = destination(source, &target, into_dir);
        let is_dir = fs::metadata(source).is_ok_and(|m| m.is_dir());
        if is_dir && !recursive {
            tool.warn(format!("{source} is a directory (not copied)"));
            continue;
        }
        if flags.has('f')
            && fs::metadata(&to).is_ok_and(|m| m.is_file())
            && fs::OpenOptions::new().write(true).open(&to).is_err()
        {
            let _ = fs::remove_file(&to);
        }
        copy_tree(tool, Path::new(source), Path::new(&to), preserve);
    }
    tool.status
}

pub fn mv(tool: &mut Tool, args: &[String]) -> Status {
    let flags = match Flags::parse(args, "fiv") {
        Ok(f) => f,
        Err(e) => {
            tool.warn(e);
            return tool.usage("[-f] source ... target");
        }
    };
    let Some((sources, target, into_dir)) = targets(tool, &flags.operands) else {
        return tool.usage("[-f] source ... target");
    };
    for source in &sources {
        let to = destination(source, &target, into_dir);
        match fs::rename(source, &to) {
            Ok(()) => {}
            Err(e) if e.raw_os_error() == Some(18) => {
                copy_tree(tool, Path::new(source), Path::new(&to), true);
                if tool.status == 0 {
                    remove_tree(tool, Path::new(source), false);
                }
            }
            Err(e) => tool.fail(source, &e),
        }
    }
    tool.status
}

fn walk(tool: &mut Tool, path: &Path, recursive: bool, action: &mut dyn FnMut(&mut Tool, &Path)) {
    action(tool, path);
    if recursive
        && fs::symlink_metadata(path).is_ok_and(|m| m.is_dir())
        && let Ok(entries) = fs::read_dir(path)
    {
        for e in entries.flatten() {
            walk(tool, &e.path(), true, action);
        }
    }
}

pub fn chmod(tool: &mut Tool, args: &[String]) -> Status {
    let (recursive, args) = match args.first().map(String::as_str) {
        Some("-R") => (true, &args[1..]),
        _ => (false, args),
    };
    let [spec, files @ ..] = args else {
        return tool.usage("[-R] mode file ...");
    };
    if files.is_empty() {
        return tool.usage("[-R] mode file ...");
    }
    let umask = u32::from(hxposix::fd::umask());
    for file in files {
        walk(tool, Path::new(file), recursive, &mut |tool, path| {
            let shown = path.to_string_lossy().into_owned();
            let meta = match fs::metadata(path) {
                Ok(m) => m,
                Err(e) => return tool.fail(&shown, &e),
            };
            match mode::apply(spec, meta.mode(), meta.is_dir(), umask) {
                Ok(m) => {
                    if let Err(e) = fs::set_permissions(path, fs::Permissions::from_mode(m)) {
                        tool.fail(&shown, &e);
                    }
                }
                Err(_) => tool.warn(format!("{spec}: invalid file mode")),
            }
        });
    }
    tool.status
}

fn owner_of(spec: &str) -> Result<(Option<u32>, Option<u32>), String> {
    let (user, group) = match spec.split_once([':', '.']) {
        Some((u, g)) => (u, Some(g)),
        None => (spec, None),
    };
    let uid = match user {
        "" => None,
        u => Some(
            hxposix::user::parse_id(u, |n| hxposix::user::by_name(n).map(|x| x.uid))
                .ok_or(format!("{u}: illegal user name"))?,
        ),
    };
    let gid = match group {
        None | Some("") => None,
        Some(g) => Some(
            hxposix::user::parse_id(g, |n| hxposix::user::group_by_name(n).map(|x| x.gid))
                .ok_or(format!("{g}: illegal group name"))?,
        ),
    };
    Ok((uid, gid))
}

pub fn chown(tool: &mut Tool, args: &[String], group_only: bool) -> Status {
    let (recursive, args) = match args.first().map(String::as_str) {
        Some("-R") => (true, &args[1..]),
        _ => (false, args),
    };
    let [spec, files @ ..] = args else {
        return tool.usage("[-R] owner[:group] file ...");
    };
    if files.is_empty() {
        return tool.usage("[-R] owner[:group] file ...");
    }
    let spec = match group_only {
        true => format!(":{spec}"),
        false => spec.clone(),
    };
    let (uid, gid) = match owner_of(&spec) {
        Ok(ids) => ids,
        Err(e) => {
            tool.warn(e);
            return 1;
        }
    };
    for file in files {
        walk(tool, Path::new(file), recursive, &mut |tool, path| {
            if let Err(e) = std::os::unix::fs::chown(path, uid, gid) {
                tool.fail(&path.to_string_lossy(), &e);
            }
        });
    }
    tool.status
}

pub fn find(tool: &mut Tool, args: &[String]) -> Status {
    let split = args
        .iter()
        .position(|a| a.starts_with('-') || a == "!" || a == "(")
        .unwrap_or(args.len());
    let (roots, expression) = args.split_at(split);
    let roots: Vec<String> = match roots.is_empty() {
        true => vec![".".into()],
        false => roots.to_vec(),
    };
    let tests = match crate::find::Expression::parse(expression) {
        Ok(t) => t,
        Err(e) => {
            tool.warn(e);
            return 1;
        }
    };
    let mut out = output();
    for root in &roots {
        crate::find::visit(tool, &mut out, Path::new(root), &tests, 0);
    }
    finish(&mut out, tool)
}

pub fn stat_line(path: &str) -> io::Result<String> {
    let m = fs::symlink_metadata(path)?;
    Ok(format!(
        "{} {} {} {} {} {} {}",
        m.dev(),
        m.ino(),
        mode::listing(m.mode(), kind_letter(&m)),
        m.nlink(),
        user_name(m.uid()),
        group_name(m.gid()),
        m.len()
    ))
}

pub fn stat(tool: &mut Tool, args: &[String]) -> Status {
    if args.is_empty() {
        return tool.usage("file ...");
    }
    let mut out = output();
    for path in args {
        match stat_line(path) {
            Ok(line) => {
                let _ = writeln!(out, "{line} {path}");
            }
            Err(e) => tool.fail(path, &e),
        }
    }
    finish(&mut out, tool)
}

pub fn readlink(tool: &mut Tool, args: &[String]) -> Status {
    let flags = match Flags::parse(args, "fn") {
        Ok(f) if f.operands.len() == 1 => f,
        _ => return tool.usage("[-fn] file"),
    };
    let path = &flags.operands[0];
    let resolved = match flags.has('f') {
        true => fs::canonicalize(path),
        false => fs::read_link(path),
    };
    match resolved {
        Ok(target) => {
            let end = if flags.has('n') { "" } else { "\n" };
            print!("{}{end}", target.display());
            tool.status
        }
        Err(_) => 1,
    }
}
