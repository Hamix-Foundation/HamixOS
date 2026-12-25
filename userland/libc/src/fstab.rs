use alloc::ffi::CString;
use alloc::vec::Vec;
use core::ffi::{CStr, c_char, c_int};
use core::ptr;

use crate::spin::Spin;

const FSTAB: &CStr = c"/etc/fstab";
const REQUIRED_FIELDS: usize = 4;
const KINDS: [&CStr; 5] = [c"rw", c"rq", c"ro", c"sw", c"xx"];

#[repr(C)]
pub struct Fstab {
    fs_spec: *mut c_char,
    fs_file: *mut c_char,
    fs_vfstype: *mut c_char,
    fs_mntops: *mut c_char,
    fs_type: *const c_char,
    fs_freq: c_int,
    fs_passno: c_int,
}

struct Line {
    texts: [CString; REQUIRED_FIELDS],
    frequency: c_int,
    pass: c_int,
}

impl Line {
    fn parse(line: &[u8]) -> Option<Self> {
        let line = line.split(|&b| b == b'#').next()?;
        let mut fields = line.split(u8::is_ascii_whitespace).filter(|f| !f.is_empty());
        let mut text = || CString::new(fields.next()?).ok();
        let texts = [text()?, text()?, text()?, text()?];
        let mut number = || {
            fields
                .next()
                .and_then(|f| core::str::from_utf8(f).ok()?.parse().ok())
                .unwrap_or(0)
        };
        Some(Self {
            texts,
            frequency: number(),
            pass: number(),
        })
    }

    fn kind(&self) -> *const c_char {
        let options = self.texts[REQUIRED_FIELDS - 1].to_bytes().split(|&b| b == b',');
        let named = options
            .filter_map(|o| KINDS.into_iter().find(|kind| kind.to_bytes() == o))
            .next();
        named.unwrap_or(KINDS[0]).as_ptr()
    }

    fn entry(&self) -> Fstab {
        let [spec, file, kind, options] = &self.texts;
        Fstab {
            fs_spec: spec.as_ptr().cast_mut(),
            fs_file: file.as_ptr().cast_mut(),
            fs_vfstype: kind.as_ptr().cast_mut(),
            fs_mntops: options.as_ptr().cast_mut(),
            fs_type: self.kind(),
            fs_freq: self.frequency,
            fs_passno: self.pass,
        }
    }
}

struct Table {
    lines: Option<Vec<Line>>,
    next: usize,
    shown: Fstab,
}

unsafe impl Send for Table {}

static TABLE: Spin<Table> = Spin::new(Table {
    lines: None,
    next: 0,
    shown: Fstab {
        fs_spec: ptr::null_mut(),
        fs_file: ptr::null_mut(),
        fs_vfstype: ptr::null_mut(),
        fs_mntops: ptr::null_mut(),
        fs_type: ptr::null(),
        fs_freq: 0,
        fs_passno: 0,
    },
});

fn read() -> Option<Vec<Line>> {
    let text = crate::accounts::read_file(FSTAB).ok()?;
    Some(text.split(|&b| b == b'\n').filter_map(Line::parse).collect())
}

fn next_where(wanted: impl Fn(&Line) -> bool) -> *mut Fstab {
    if TABLE.with(|t| t.lines.is_none()) {
        let lines = read();
        TABLE.with(|t| t.lines = lines);
    }
    TABLE.with(|t| {
        let lines = t.lines.as_deref().unwrap_or(&[]);
        let found = lines.iter().enumerate().skip(t.next).find(|(_, line)| wanted(line));
        let Some((index, line)) = found else {
            t.next = lines.len();
            return ptr::null_mut();
        };
        t.next = index + 1;
        t.shown = line.entry();
        &raw mut t.shown
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn setfsent() -> c_int {
    let lines = read();
    let present = lines.is_some();
    TABLE.with(|t| (t.lines, t.next) = (lines, 0));
    c_int::from(present)
}

#[unsafe(no_mangle)]
pub extern "C" fn endfsent() {
    TABLE.with(|t| (t.lines, t.next) = (None, 0));
}

#[unsafe(no_mangle)]
pub extern "C" fn getfsent() -> *mut Fstab {
    next_where(|_| true)
}

fn find(name: *const c_char, field: usize) -> *mut Fstab {
    if name.is_null() {
        return ptr::null_mut();
    }
    let name = unsafe { CStr::from_ptr(name) };
    TABLE.with(|t| t.next = 0);
    next_where(|line| line.texts[field].as_c_str() == name)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn getfsspec(name: *const c_char) -> *mut Fstab {
    find(name, 0)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn getfsfile(name: *const c_char) -> *mut Fstab {
    find(name, 1)
}
