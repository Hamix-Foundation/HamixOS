use alloc::boxed::Box;
use alloc::vec::Vec;
use core::ffi::{CStr, c_char, c_int, c_long, c_longlong, c_uint, c_void};
use core::ptr::null_mut;

use crate::dirent::{DT_DIR, DT_LNK, closedir, opendir, readdir};
use crate::errno::{self, EINVAL, ENOENT, Errno};
use crate::sort::qsort;
use crate::stat::{S_IFDIR, S_IFLNK, S_IFMT, S_IFREG, Stat, lstat, stat};

const FTS_COMFOLLOW: c_int = 0x01;
const FTS_LOGICAL: c_int = 0x02;
const FTS_NOSTAT: c_int = 0x08;
const FTS_PHYSICAL: c_int = 0x10;
const FTS_SEEDOT: c_int = 0x20;
const FTS_XDEV: c_int = 0x40;
const KNOWN_OPTIONS: c_int = 0xff;

const FTS_D: c_int = 1;
const FTS_DC: c_int = 2;
const FTS_DEFAULT: c_int = 3;
const FTS_DNR: c_int = 4;
const FTS_DOT: c_int = 5;
const FTS_DP: c_int = 6;
const FTS_F: c_int = 8;
const FTS_NS: c_int = 10;
const FTS_NSOK: c_int = 11;
const FTS_SL: c_int = 12;
const FTS_SLNONE: c_int = 13;

const FTS_AGAIN: c_int = 1;
const FTS_FOLLOW: c_int = 2;
const FTS_NOINSTR: c_int = 3;
const FTS_SKIP: c_int = 4;
const FTS_NAMEONLY: c_int = 0x100;

const ROOT_LEVEL: c_long = 0;
const PARENT_LEVEL: c_long = -1;

type Compare = unsafe extern "C" fn(*const *const Entry, *const *const Entry) -> c_int;

#[repr(C)]
pub struct Entry {
    cycle: *mut Entry,
    parent: *mut Entry,
    link: *mut Entry,
    number: c_longlong,
    pointer: *mut c_void,
    access_path: *mut c_char,
    path: *mut c_char,
    errno: c_int,
    descriptor: c_int,
    path_len: usize,
    name_len: usize,
    inode: u64,
    device: u64,
    links: u64,
    level: c_long,
    info: c_int,
    flags: c_uint,
    instruction: c_int,
    status: *mut Stat,
    name: *mut c_char,
    tree: *mut Tree,
    text: Vec<u8>,
    stat: Stat,
}

struct Level {
    directory: *mut Entry,
    waiting: Vec<*mut Entry>,
}

pub struct Tree {
    options: c_int,
    compare: Option<Compare>,
    device: u64,
    levels: Vec<Level>,
    current: *mut Entry,
    expanded: bool,
    top: *mut Entry,
}

fn joined(directory: &[u8], name: &[u8]) -> Vec<u8> {
    let mut text = Vec::with_capacity(directory.len() + name.len() + 2);
    text.extend_from_slice(directory);
    if !directory.ends_with(b"/") {
        text.push(b'/');
    }
    text.extend_from_slice(name);
    text
}

impl Entry {
    fn create(tree: *mut Tree, parent: *mut Entry, mut text: Vec<u8>, name_at: usize) -> *mut Self {
        let path_len = text.len();
        text.push(0);
        let mut entry = Box::new(Self {
            cycle: null_mut(),
            parent,
            link: null_mut(),
            number: 0,
            pointer: null_mut(),
            access_path: null_mut(),
            path: null_mut(),
            errno: 0,
            descriptor: -1,
            path_len,
            name_len: path_len - name_at,
            inode: 0,
            device: 0,
            links: 0,
            level: unsafe { parent.as_ref() }.map_or(PARENT_LEVEL, |p| p.level + 1),
            info: FTS_NSOK,
            flags: 0,
            instruction: FTS_NOINSTR,
            status: null_mut(),
            name: null_mut(),
            tree,
            text,
            stat: Stat::default(),
        });
        entry.path = entry.text.as_mut_ptr().cast();
        entry.access_path = entry.path;
        entry.name = entry.path.wrapping_add(name_at);
        entry.status = &raw mut entry.stat;
        Box::into_raw(entry)
    }

    fn path_bytes(&self) -> &[u8] {
        &self.text[..self.path_len]
    }

    fn examine(&mut self, follow: bool) {
        let path = self.path.cast_const();
        let read = |follow: bool, out: *mut Stat| match follow {
            true => unsafe { stat(path, out) },
            false => unsafe { lstat(path, out) },
        };
        let mut dangling = false;
        if read(follow, self.status) != 0 {
            self.errno = errno::get();
            dangling = follow && read(false, self.status) == 0;
            if !dangling {
                self.info = FTS_NS;
                return;
            }
        }
        self.errno = 0;
        self.inode = self.stat.st_ino;
        self.device = self.stat.st_dev;
        self.links = self.stat.st_nlink;
        self.info = match self.stat.st_mode & S_IFMT {
            S_IFDIR => self.directory_info(),
            S_IFLNK if dangling => FTS_SLNONE,
            S_IFLNK => FTS_SL,
            S_IFREG => FTS_F,
            _ => FTS_DEFAULT,
        };
    }

    fn directory_info(&mut self) -> c_int {
        let name = unsafe { CStr::from_ptr(self.name) }.to_bytes();
        if self.level > ROOT_LEVEL && matches!(name, b"." | b"..") {
            return FTS_DOT;
        }
        let mut above = self.parent;
        while let Some(ancestor) = unsafe { above.as_ref() }.filter(|a| a.level >= ROOT_LEVEL) {
            if ancestor.inode == self.inode && ancestor.device == self.device {
                self.cycle = above;
                return FTS_DC;
            }
            above = ancestor.parent;
        }
        FTS_D
    }
}

unsafe fn discard(entry: *mut Entry) {
    if !entry.is_null() {
        drop(unsafe { Box::from_raw(entry) });
    }
}

impl Tree {
    fn arrange(&self, entries: &mut [*mut Entry]) {
        if let Some(compare) = self.compare {
            let compare = unsafe { core::mem::transmute::<Compare, crate::sort::Compare>(compare) };
            unsafe {
                qsort(
                    entries.as_mut_ptr().cast(),
                    entries.len(),
                    size_of::<*mut Entry>(),
                    Some(compare),
                )
            };
        }
        for i in 0..entries.len() {
            let next = entries.get(i + 1).copied().unwrap_or(null_mut());
            unsafe { (*entries[i]).link = next };
        }
        entries.reverse();
    }

    fn read_children(&mut self, directory: *mut Entry) -> Result<Vec<*mut Entry>, Errno> {
        let above = unsafe { &*directory };
        let opened = unsafe { opendir(above.path) };
        if opened.is_null() {
            return Err(Errno(errno::get()));
        }
        let mut found = Vec::new();
        errno::set(Errno(0));
        while let Some(read) = unsafe { readdir(opened).as_ref() } {
            let name = unsafe { CStr::from_ptr(read.d_name.as_ptr()) }.to_bytes();
            if matches!(name, b"." | b"..") && self.options & FTS_SEEDOT == 0 {
                continue;
            }
            let text = joined(above.path_bytes(), name);
            let name_at = text.len() - name.len();
            let entry = Entry::create(self, directory, text, name_at);
            let logical = self.options & FTS_LOGICAL != 0;
            let plain = read.d_type != DT_DIR && !(logical && read.d_type == DT_LNK);
            if !(plain && self.options & FTS_NOSTAT != 0) {
                unsafe { (*entry).examine(logical) };
            }
            found.push(entry);
            errno::set(Errno(0));
        }
        let failure = errno::get();
        unsafe { closedir(opened) };
        if failure != 0 && found.is_empty() {
            return Err(Errno(failure));
        }
        self.arrange(&mut found);
        Ok(found)
    }

    fn expand(&mut self) -> Result<(), Errno> {
        if !self.expanded {
            let directory = self.current;
            let waiting = self.read_children(directory)?;
            self.levels.push(Level { directory, waiting });
            self.expanded = true;
        }
        Ok(())
    }

    fn leave_current(&mut self) {
        let is_open_directory = self.levels.iter().any(|l| l.directory == self.current);
        if !is_open_directory {
            unsafe { discard(self.current) };
        }
        self.current = null_mut();
        self.expanded = false;
    }

    fn descends(&self, entry: &Entry) -> bool {
        entry.info == FTS_D && (self.options & FTS_XDEV == 0 || entry.device == self.device)
    }

    fn advance(&mut self) -> *mut Entry {
        self.leave_current();
        while let Some(level) = self.levels.last_mut() {
            let Some(entry) = level.waiting.pop() else {
                let finished = level.directory;
                self.levels.pop();
                if finished == self.top {
                    break;
                }
                let directory = unsafe { &mut *finished };
                directory.info = FTS_DP;
                directory.instruction = FTS_NOINSTR;
                self.current = finished;
                return finished;
            };
            let next = unsafe { &mut *entry };
            match core::mem::replace(&mut next.instruction, FTS_NOINSTR) {
                FTS_SKIP => {
                    unsafe { discard(entry) };
                    continue;
                }
                FTS_FOLLOW => next.examine(true),
                _ => {}
            }
            if next.level == ROOT_LEVEL {
                self.device = next.device;
            }
            self.current = entry;
            return entry;
        }
        errno::set(Errno(0));
        null_mut()
    }

    fn read(&mut self) -> *mut Entry {
        let Some(entry) = (unsafe { self.current.as_mut() }) else {
            return self.advance();
        };
        let instruction = core::mem::replace(&mut entry.instruction, FTS_NOINSTR);
        match instruction {
            FTS_AGAIN => {
                entry.examine(self.options & FTS_LOGICAL != 0);
                return self.current;
            }
            FTS_FOLLOW if matches!(entry.info, FTS_SL | FTS_SLNONE) => {
                entry.examine(true);
                return self.current;
            }
            _ => {}
        }
        if entry.info != FTS_D {
            return self.advance();
        }
        if instruction == FTS_SKIP || !self.descends(entry) {
            if self.expanded
                && let Some(level) = self.levels.pop()
            {
                level.waiting.into_iter().for_each(|e| unsafe { discard(e) });
            }
            self.expanded = false;
            entry.info = FTS_DP;
            return self.current;
        }
        match self.expand() {
            Ok(()) => self.advance(),
            Err(Errno(e)) => {
                entry.info = FTS_DNR;
                entry.errno = e;
                self.current
            }
        }
    }
}

fn open(paths: *const *mut c_char, options: c_int, compare: Option<Compare>) -> Result<*mut Tree, Errno> {
    let styles = options & (FTS_LOGICAL | FTS_PHYSICAL);
    if paths.is_null() || options & !KNOWN_OPTIONS != 0 || !matches!(styles, FTS_LOGICAL | FTS_PHYSICAL) {
        return Err(Errno(EINVAL));
    }
    let tree = Box::into_raw(Box::new(Tree {
        options,
        compare,
        device: 0,
        levels: Vec::new(),
        current: null_mut(),
        expanded: false,
        top: null_mut(),
    }));
    let top = Entry::create(tree, null_mut(), Vec::new(), 0);
    let follow = options & (FTS_LOGICAL | FTS_COMFOLLOW) != 0;
    let mut waiting = Vec::new();
    for path in crate::env::entries(paths) {
        let text = unsafe { CStr::from_ptr(path) }.to_bytes().to_vec();
        let trimmed = text.iter().rposition(|&b| b != b'/').map_or(0, |last| last + 1);
        let name_at = text[..trimmed]
            .iter()
            .rposition(|&b| b == b'/')
            .map_or(0, |slash| slash + 1);
        let empty = text.is_empty();
        let entry = Entry::create(tree, top, text, name_at);
        let entry_ref = unsafe { &mut *entry };
        match empty {
            true => (entry_ref.info, entry_ref.errno) = (FTS_NS, ENOENT),
            false => entry_ref.examine(follow),
        }
        waiting.push(entry);
    }
    let opened = unsafe { &mut *tree };
    opened.arrange(&mut waiting);
    opened.top = top;
    opened.levels.push(Level {
        directory: top,
        waiting,
    });
    Ok(tree)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn fts_open(paths: *const *mut c_char, options: c_int, compare: Option<Compare>) -> *mut Tree {
    open(paths, options, compare).unwrap_or_else(|e| {
        errno::set(e);
        null_mut()
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn fts_read(tree: *mut Tree) -> *mut Entry {
    unsafe { (*tree).read() }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn fts_children(tree: *mut Tree, instruction: c_int) -> *mut Entry {
    if !matches!(instruction, 0 | FTS_NAMEONLY) {
        errno::set(Errno(EINVAL));
        return null_mut();
    }
    let tree = unsafe { &mut *tree };
    let expanded = match unsafe { tree.current.as_ref() } {
        None => Ok(()),
        Some(entry) if entry.info == FTS_D => tree.expand(),
        Some(_) => {
            errno::set(Errno(0));
            return null_mut();
        }
    };
    errno::set(expanded.err().unwrap_or(Errno(0)));
    match expanded {
        Ok(()) => tree
            .levels
            .last()
            .and_then(|l| l.waiting.last().copied())
            .unwrap_or(null_mut()),
        Err(_) => null_mut(),
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn fts_set(_tree: *mut Tree, entry: *mut Entry, instruction: c_int) -> c_int {
    if !matches!(instruction, 0 | FTS_AGAIN | FTS_FOLLOW | FTS_NOINSTR | FTS_SKIP) {
        return errno::status(Err(Errno(EINVAL)));
    }
    unsafe { (*entry).instruction = instruction };
    0
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn fts_close(tree: *mut Tree) -> c_int {
    let mut tree = unsafe { Box::from_raw(tree) };
    tree.leave_current();
    for level in core::mem::take(&mut tree.levels) {
        for entry in level.waiting {
            unsafe { discard(entry) };
        }
        if level.directory != tree.top {
            unsafe { discard(level.directory) };
        }
    }
    unsafe { discard(tree.top) };
    0
}

const FTW_F: c_int = 0;
const FTW_D: c_int = 1;
const FTW_DNR: c_int = 2;
const FTW_DP: c_int = 3;
const FTW_NS: c_int = 4;
const FTW_SL: c_int = 5;
const FTW_SLN: c_int = 6;
const FTW_PHYS: c_int = 0x01;
const FTW_MOUNT: c_int = 0x02;
const FTW_DEPTH: c_int = 0x04;
const FTW_CHDIR: c_int = 0x08;
const FTW_FLAGS: c_int = FTW_PHYS | FTW_MOUNT | FTW_DEPTH | FTW_CHDIR;

#[repr(C)]
pub struct Ftw {
    base: c_int,
    level: c_int,
}

type Visit = extern "C" fn(*const c_char, *const Stat, c_int) -> c_int;
type VisitDeep = extern "C" fn(*const c_char, *const Stat, c_int, *mut Ftw) -> c_int;

struct Home(c_int);

impl Home {
    fn open() -> Result<Self, Errno> {
        use crate::fcntl::{AT_FDCWD, O_CLOEXEC, O_DIRECTORY, O_RDONLY, open_at};
        open_at(AT_FDCWD, c".".as_ptr(), O_RDONLY | O_DIRECTORY | O_CLOEXEC, 0).map(Self)
    }

    fn enter_parent_of(&self, entry: &Entry) -> Result<(), Errno> {
        let mut directory = entry.path_bytes()[..entry.path_len - entry.name_len].to_vec();
        directory.push(0);
        let moved = crate::descriptors::fchdir(self.0) == 0
            && (directory.len() == 1 || unsafe { crate::unistd::chdir(directory.as_ptr().cast()) } == 0);
        match moved {
            true => Ok(()),
            false => Err(Errno(errno::get())),
        }
    }
}

impl Drop for Home {
    fn drop(&mut self) {
        crate::descriptors::fchdir(self.0);
        crate::unistd::close(self.0);
    }
}

fn visited(info: c_int, deep: bool) -> Option<c_int> {
    match info {
        FTS_D if deep => None,
        FTS_D => Some(FTW_D),
        FTS_DP if deep => Some(FTW_DP),
        FTS_DP | FTS_DOT | FTS_DC => None,
        FTS_DNR => Some(FTW_DNR),
        FTS_NS => Some(FTW_NS),
        FTS_SL => Some(FTW_SL),
        FTS_SLNONE => Some(FTW_SLN),
        _ => Some(FTW_F),
    }
}

fn walk(path: *const c_char, flags: c_int, visit: impl Fn(&Entry, c_int) -> c_int) -> Result<c_int, Errno> {
    if path.is_null() || flags & !FTW_FLAGS != 0 {
        return Err(Errno(EINVAL));
    }
    let style = if flags & FTW_PHYS != 0 {
        FTS_PHYSICAL
    } else {
        FTS_LOGICAL
    };
    let mount = if flags & FTW_MOUNT != 0 { FTS_XDEV } else { 0 };
    let home = match flags & FTW_CHDIR {
        0 => None,
        _ => Some(Home::open()?),
    };
    let tree = open([path.cast_mut(), null_mut()].as_ptr(), style | mount, None)?;
    let outcome = loop {
        if let Some(home) = &home {
            crate::descriptors::fchdir(home.0);
        }
        let Some(entry) = (unsafe { fts_read(tree).as_ref() }) else {
            break match errno::get() {
                0 => Ok(0),
                e => Err(Errno(e)),
            };
        };
        if entry.info == FTS_NS && entry.level == ROOT_LEVEL {
            break Err(Errno(entry.errno));
        }
        let Some(kind) = visited(entry.info, flags & FTW_DEPTH != 0) else {
            continue;
        };
        if let Some(Err(e)) = home.as_ref().map(|h| h.enter_parent_of(entry)) {
            break Err(e);
        }
        match visit(entry, kind) {
            0 => {}
            stop => break Ok(stop),
        }
    };
    unsafe { fts_close(tree) };
    outcome
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn nftw(path: *const c_char, visit: VisitDeep, _descriptors: c_int, flags: c_int) -> c_int {
    errno::status(walk(path, flags, |entry, kind| {
        let mut place = Ftw {
            base: (entry.path_len - entry.name_len) as c_int,
            level: entry.level as c_int,
        };
        visit(entry.path, entry.status, kind, &raw mut place)
    }))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ftw(path: *const c_char, visit: Visit, _descriptors: c_int) -> c_int {
    errno::status(walk(path, 0, |entry, kind| {
        let kind = if kind == FTW_SLN { FTW_NS } else { kind };
        visit(entry.path, entry.status, kind)
    }))
}
