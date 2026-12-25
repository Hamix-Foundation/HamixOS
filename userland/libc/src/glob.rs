use alloc::vec::Vec;
use core::ffi::{CStr, c_char, c_int};
use core::ptr;

use crate::dirent::{closedir, opendir, readdir};
use crate::fnmatch::{FNM_NOESCAPE, FNM_PERIOD, fnmatch};
use crate::malloc::{free, malloc, realloc};
use crate::stat::{S_IFDIR, S_IFMT, Stat, lstat, stat};

pub const GLOB_APPEND: c_int = 0x0001;
pub const GLOB_DOOFFS: c_int = 0x0002;
pub const GLOB_ERR: c_int = 0x0004;
pub const GLOB_MARK: c_int = 0x0008;
pub const GLOB_NOCHECK: c_int = 0x0010;
pub const GLOB_NOSORT: c_int = 0x0020;
pub const GLOB_BRACE: c_int = 0x0080;
pub const GLOB_MAGCHAR: c_int = 0x0100;
pub const GLOB_NOMAGIC: c_int = 0x0200;
pub const GLOB_TILDE: c_int = 0x0800;
pub const GLOB_NOESCAPE: c_int = 0x2000;

pub const GLOB_NOSPACE: c_int = -1;
pub const GLOB_ABORTED: c_int = -2;
pub const GLOB_NOMATCH: c_int = -3;

type ErrorFunction = Option<unsafe extern "C" fn(*const c_char, c_int) -> c_int>;

#[repr(C)]
pub struct Glob {
    gl_pathc: usize,
    gl_matchc: usize,
    gl_offs: usize,
    gl_flags: c_int,
    gl_pathv: *mut *mut c_char,
    gl_errfunc: ErrorFunction,
}

impl Glob {
    pub const fn empty() -> Self {
        Self {
            gl_pathc: 0,
            gl_matchc: 0,
            gl_offs: 0,
            gl_flags: 0,
            gl_pathv: ptr::null_mut(),
            gl_errfunc: None,
        }
    }

    pub fn paths(&self) -> impl Iterator<Item = &CStr> {
        (0..self.gl_pathc).map(|i| unsafe { CStr::from_ptr(*self.gl_pathv.add(i)) })
    }
}

enum Failure {
    NoSpace,
    Aborted,
}

struct Walk {
    flags: c_int,
    errfunc: ErrorFunction,
    found: Vec<Vec<u8>>,
}

fn has_magic(component: &[u8]) -> bool {
    component.iter().any(|b| matches!(b, b'*' | b'?' | b'['))
}

fn unescape(component: &[u8], flags: c_int) -> Vec<u8> {
    if flags & GLOB_NOESCAPE != 0 {
        return component.to_vec();
    }
    let mut out = Vec::with_capacity(component.len());
    let mut escaped = false;
    for &b in component {
        match (escaped, b) {
            (false, b'\\') => escaped = true,
            _ => {
                out.push(b);
                escaped = false;
            }
        }
    }
    out
}

fn terminated(bytes: &[u8]) -> Vec<u8> {
    let mut v = Vec::with_capacity(bytes.len() + 1);
    v.extend_from_slice(bytes);
    v.push(0);
    v
}

fn status(path: &[u8], follow: bool) -> Option<Stat> {
    let name = terminated(path);
    let mut out = unsafe { core::mem::zeroed::<Stat>() };
    let result = match follow {
        true => unsafe { stat(name.as_ptr().cast(), &mut out) },
        false => unsafe { lstat(name.as_ptr().cast(), &mut out) },
    };
    (result == 0).then_some(out)
}

fn join(prefix: &[u8], name: &[u8]) -> Vec<u8> {
    let mut path = prefix.to_vec();
    if !path.is_empty() && path.last() != Some(&b'/') {
        path.push(b'/');
    }
    path.extend_from_slice(name);
    path
}

impl Walk {
    fn walk(&mut self, prefix: Vec<u8>, rest: &[&[u8]]) -> Result<(), Failure> {
        let Some((&component, tail)) = rest.split_first() else {
            if status(&prefix, false).is_some() {
                self.found.try_reserve(1).map_err(|_| Failure::NoSpace)?;
                self.found.push(prefix);
            }
            return Ok(());
        };
        if !has_magic(component) {
            return self.walk(join(&prefix, &unescape(component, self.flags)), tail);
        }
        let directory = match prefix.is_empty() {
            true => terminated(b"."),
            false => terminated(&prefix),
        };
        let dir = unsafe { opendir(directory.as_ptr().cast()) };
        if dir.is_null() {
            let errno = crate::errno::get();
            let stop = self
                .errfunc
                .is_some_and(|f| unsafe { f(directory.as_ptr().cast(), errno) } != 0);
            return match stop || self.flags & GLOB_ERR != 0 {
                true => Err(Failure::Aborted),
                false => Ok(()),
            };
        }
        let pattern = terminated(component);
        let match_flags = FNM_PERIOD
            | if self.flags & GLOB_NOESCAPE != 0 {
                FNM_NOESCAPE
            } else {
                0
            };
        let mut names = Vec::new();
        loop {
            let entry = unsafe { readdir(dir) };
            let Some(entry) = (unsafe { entry.as_ref() }) else {
                break;
            };
            let name = unsafe { CStr::from_ptr(entry.d_name.as_ptr()) };
            if unsafe { fnmatch(pattern.as_ptr().cast(), name.as_ptr(), match_flags) } == 0 {
                if names.try_reserve(1).is_err() {
                    unsafe { closedir(dir) };
                    return Err(Failure::NoSpace);
                }
                names.push(name.to_bytes().to_vec());
            }
        }
        unsafe { closedir(dir) };
        for name in names {
            self.walk(join(&prefix, &name), tail)?;
        }
        Ok(())
    }
}

pub fn home_of(user: &[u8]) -> Option<Vec<u8>> {
    if user.is_empty() {
        return crate::env::value(b"HOME").map(<[u8]>::to_vec);
    }
    let name = terminated(user);
    let entry = unsafe { crate::accounts::getpwnam(name.as_ptr().cast()) };
    unsafe { entry.as_ref() }
        .filter(|e| !e.pw_dir.is_null())
        .map(|e| unsafe { CStr::from_ptr(e.pw_dir) }.to_bytes().to_vec())
}

fn tilde(pattern: &[u8]) -> Vec<u8> {
    let Some(rest) = pattern.strip_prefix(b"~") else {
        return pattern.to_vec();
    };
    let end = rest.iter().position(|&b| b == b'/').unwrap_or(rest.len());
    let (user, tail) = rest.split_at(end);
    match home_of(user) {
        Some(mut home) => {
            home.extend_from_slice(tail);
            home
        }
        None => pattern.to_vec(),
    }
}

fn braces(pattern: &[u8], out: &mut Vec<Vec<u8>>) {
    let Some(open) = pattern.iter().position(|&b| b == b'{') else {
        out.push(pattern.to_vec());
        return;
    };
    let mut depth = 0;
    let mut close = None;
    let mut commas = Vec::new();
    for (i, &b) in pattern.iter().enumerate().skip(open) {
        match b {
            b'{' => depth += 1,
            b'}' => {
                depth -= 1;
                if depth == 0 {
                    close = Some(i);
                    break;
                }
            }
            b',' if depth == 1 => commas.push(i),
            _ => {}
        }
    }
    let Some(close) = close.filter(|_| !commas.is_empty()) else {
        out.push(pattern.to_vec());
        return;
    };
    let mut starts = Vec::from([open + 1]);
    starts.extend(commas.iter().map(|c| c + 1));
    let mut ends = commas.clone();
    ends.push(close);
    for (s, e) in starts.into_iter().zip(ends) {
        let mut expanded = pattern[..open].to_vec();
        expanded.extend_from_slice(&pattern[s..e]);
        expanded.extend_from_slice(&pattern[close + 1..]);
        braces(&expanded, out);
    }
}

unsafe fn store(glob: &mut Glob, paths: &[Vec<u8>], flags: c_int) -> Result<(), Failure> {
    let offsets = if flags & GLOB_DOOFFS != 0 { glob.gl_offs } else { 0 };
    let total = offsets + glob.gl_pathc + paths.len() + 1;
    let bytes = total.checked_mul(size_of::<*mut c_char>()).ok_or(Failure::NoSpace)?;
    let fresh = glob.gl_pathv.is_null();
    let vector = unsafe { realloc(glob.gl_pathv.cast(), bytes) }.cast::<*mut c_char>();
    if vector.is_null() {
        return Err(Failure::NoSpace);
    }
    glob.gl_pathv = vector;
    if fresh {
        (0..offsets).for_each(|i| unsafe { vector.add(i).write(ptr::null_mut()) });
    }
    for path in paths {
        let copy = malloc(path.len() + 1).cast::<u8>();
        if copy.is_null() {
            return Err(Failure::NoSpace);
        }
        unsafe {
            ptr::copy_nonoverlapping(path.as_ptr(), copy, path.len());
            copy.add(path.len()).write(0);
            vector.add(offsets + glob.gl_pathc).write(copy.cast());
            glob.gl_pathc += 1;
            vector.add(offsets + glob.gl_pathc).write(ptr::null_mut());
        }
    }
    Ok(())
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn glob(pattern: *const c_char, flags: c_int, errfunc: ErrorFunction, out: *mut Glob) -> c_int {
    let (Some(glob), false) = (unsafe { out.as_mut() }, pattern.is_null()) else {
        return GLOB_NOSPACE;
    };
    if flags & GLOB_APPEND == 0 {
        glob.gl_pathc = 0;
        glob.gl_pathv = ptr::null_mut();
        if flags & GLOB_DOOFFS == 0 {
            glob.gl_offs = 0;
        }
    }
    glob.gl_flags = flags;
    glob.gl_errfunc = errfunc;
    let text = unsafe { CStr::from_ptr(pattern) }.to_bytes();
    let mut patterns = Vec::new();
    match flags & GLOB_BRACE != 0 {
        true => braces(text, &mut patterns),
        false => patterns.push(text.to_vec()),
    }
    let mut walk = Walk {
        flags,
        errfunc,
        found: Vec::new(),
    };
    let mut magic = false;
    for p in &patterns {
        let p = match flags & GLOB_TILDE != 0 {
            true => tilde(p),
            false => p.clone(),
        };
        magic |= has_magic(&p);
        let absolute = p.first() == Some(&b'/');
        let components: Vec<&[u8]> = p.split(|&b| b == b'/').filter(|c| !c.is_empty()).collect();
        let start = if absolute { Vec::from(*b"/") } else { Vec::new() };
        let before = walk.found.len();
        let walked = match components.is_empty() {
            true => walk.walk(start, &[]),
            false => walk.walk(start, &components),
        };
        match walked {
            Ok(()) => {}
            Err(Failure::NoSpace) => return GLOB_NOSPACE,
            Err(Failure::Aborted) => return GLOB_ABORTED,
        }
        if flags & GLOB_NOSORT == 0 {
            walk.found[before..].sort_unstable();
        }
    }
    if flags & GLOB_MARK != 0 {
        for path in &mut walk.found {
            let directory = status(path, true).is_some_and(|s| s.st_mode & S_IFMT == S_IFDIR);
            if directory && path.last() != Some(&b'/') {
                path.push(b'/');
            }
        }
    }
    if magic {
        glob.gl_flags |= GLOB_MAGCHAR;
    }
    glob.gl_matchc = walk.found.len();
    let mut results = walk.found;
    if results.is_empty() {
        let keep = flags & GLOB_NOCHECK != 0 || (flags & GLOB_NOMAGIC != 0 && !magic);
        if !keep {
            return GLOB_NOMATCH;
        }
        results.push(text.to_vec());
    }
    match unsafe { store(glob, &results, flags) } {
        Ok(()) => 0,
        Err(_) => GLOB_NOSPACE,
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn globfree(out: *mut Glob) {
    let Some(glob) = (unsafe { out.as_mut() }) else {
        return;
    };
    if glob.gl_pathv.is_null() {
        return;
    }
    let offsets = if glob.gl_flags & GLOB_DOOFFS != 0 {
        glob.gl_offs
    } else {
        0
    };
    for i in 0..glob.gl_pathc {
        unsafe { free((*glob.gl_pathv.add(offsets + i)).cast()) };
    }
    unsafe { free(glob.gl_pathv.cast()) };
    glob.gl_pathv = ptr::null_mut();
    glob.gl_pathc = 0;
}
