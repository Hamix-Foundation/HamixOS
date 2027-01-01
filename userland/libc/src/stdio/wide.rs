use alloc::vec::Vec;
use core::ffi::{VaList, c_int};

use crate::errno::{self, EILSEQ, EINVAL, EOVERFLOW, Errno};
use crate::wide::{Decoded, MbState, WChar, WEOF, WInt, decode, encode, length, to_utf8};

use super::{__stdinp, __stdoutp, EOF, File, Stream, flush_stdout_for, formatted_wide, with};

const WIDE: c_int = 1;
const NEWLINE: WChar = 0x0a;

fn orient(s: &mut Stream) {
    if s.orientation == 0 {
        s.orientation = WIDE;
    }
}

fn read_wide(s: &mut Stream) -> WInt {
    orient(s);
    let mut state = MbState::default();
    loop {
        let Some(b) = s.next_byte() else {
            return WEOF;
        };
        match decode(|i| (i == 0).then_some(b), &mut state) {
            Decoded::Char(c, _) => return c,
            Decoded::Incomplete => {}
            Decoded::Invalid => {
                s.error = true;
                errno::set(Errno(EILSEQ));
                return WEOF;
            }
        }
    }
}

fn write_wide(s: &mut Stream, c: WChar) -> WInt {
    orient(s);
    let mut bytes = [0u8; 4];
    let Some(n) = encode(c, &mut bytes) else {
        s.error = true;
        errno::set(Errno(EILSEQ));
        return WEOF;
    };
    match s.put(&bytes[..n]) {
        Ok(()) => c,
        Err(e) => {
            errno::set(e);
            WEOF
        }
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn fgetwc(f: *mut File) -> WInt {
    flush_stdout_for(f);
    with(f, read_wide).unwrap_or(WEOF)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn getwc(f: *mut File) -> WInt {
    unsafe { fgetwc(f) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn getwchar() -> WInt {
    unsafe { fgetwc(__stdinp) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn fputwc(c: WChar, f: *mut File) -> WInt {
    with(f, |s| write_wide(s, c)).unwrap_or(WEOF)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn putwc(c: WChar, f: *mut File) -> WInt {
    unsafe { fputwc(c, f) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn putwchar(c: WChar) -> WInt {
    unsafe { fputwc(c, __stdoutp) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ungetwc(c: WInt, f: *mut File) -> WInt {
    if c == WEOF {
        return WEOF;
    }
    let mut bytes = [0u8; 4];
    let Some(n) = encode(c, &mut bytes) else {
        return WEOF;
    };
    with(f, |s| {
        orient(s);
        for &b in bytes[..n].iter().rev() {
            match s.taken {
                0 => s.input.insert(0, b),
                _ => {
                    s.taken -= 1;
                    s.input[s.taken] = b;
                }
            }
        }
        s.eof = false;
        c
    })
    .unwrap_or(WEOF)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn fgetws(buf: *mut WChar, size: c_int, f: *mut File) -> *mut WChar {
    let Ok(size) = usize::try_from(size) else {
        return core::ptr::null_mut();
    };
    if size == 0 || buf.is_null() {
        return core::ptr::null_mut();
    }
    flush_stdout_for(f);
    let got = with(f, |s| {
        let mut n = 0;
        while n + 1 < size {
            let c = read_wide(s);
            if c == WEOF {
                break;
            }
            unsafe { *buf.add(n) = c };
            n += 1;
            if c == WChar::from(b'\n') {
                break;
            }
        }
        n
    });
    match got {
        Ok(n) if n > 0 => {
            unsafe { *buf.add(n) = 0 };
            buf
        }
        _ => core::ptr::null_mut(),
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn fputws(text: *const WChar, f: *mut File) -> c_int {
    let text = unsafe { crate::wide::slice(text) };
    let written = with(f, |s| text.iter().all(|&c| write_wide(s, c) != WEOF));
    match written {
        Ok(true) => 0,
        _ => EOF,
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn fwide(f: *mut File, mode: c_int) -> c_int {
    with(f, |s| {
        if s.orientation == 0 && mode != 0 {
            s.orientation = mode.signum();
        }
        s.orientation
    })
    .unwrap_or(0)
}

fn widened(text: &[u8], out: &mut [WChar]) -> Result<usize, Errno> {
    let text = core::str::from_utf8(text).map_err(|_| Errno(EILSEQ))?;
    let count = text.chars().count();
    if count >= out.len() {
        if let Some(room) = out.len().checked_sub(1) {
            out.iter_mut()
                .zip(text.chars().take(room))
                .for_each(|(slot, ch)| *slot = ch as WChar);
            out[room] = 0;
        }
        return Err(Errno(EOVERFLOW));
    }
    for (slot, ch) in out.iter_mut().zip(text.chars()) {
        *slot = ch as WChar;
    }
    out[count] = 0;
    Ok(count)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn vswprintf(out: *mut WChar, size: usize, format: *const WChar, mut args: VaList) -> c_int {
    let format = unsafe { core::slice::from_raw_parts(format, length(format)) };
    let made = to_utf8(format)
        .ok_or(Errno(EILSEQ))
        .and_then(|narrow| unsafe { formatted_wide(narrow.as_ptr().cast(), &mut args) })
        .and_then(|text| match out.is_null() {
            true => Err(Errno(EOVERFLOW)),
            false => widened(&text, unsafe { core::slice::from_raw_parts_mut(out, size) }),
        })
        .and_then(|count| c_int::try_from(count).map_err(|_| Errno(EOVERFLOW)));
    made.unwrap_or_else(|e| {
        errno::set(e);
        -1
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn swprintf(out: *mut WChar, size: usize, format: *const WChar, args: ...) -> c_int {
    unsafe { vswprintf(out, size, format, args) }
}

fn narrowed(format: *const WChar) -> Result<alloc::vec::Vec<u8>, Errno> {
    to_utf8(unsafe { core::slice::from_raw_parts(format, length(format)) }).ok_or(Errno(EILSEQ))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn vfwprintf(f: *mut File, format: *const WChar, mut args: VaList) -> c_int {
    let printed = narrowed(format)
        .and_then(|narrow| unsafe { formatted_wide(narrow.as_ptr().cast(), &mut args) })
        .and_then(|text| {
            let count = core::str::from_utf8(&text).map_err(|_| Errno(EILSEQ))?.chars().count();
            with(f, |s| {
                orient(s);
                s.put(&text)
            })??;
            c_int::try_from(count).map_err(|_| Errno(EOVERFLOW))
        });
    errno::status(printed)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn fwprintf(f: *mut File, format: *const WChar, args: ...) -> c_int {
    unsafe { vfwprintf(f, format, args) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn vwprintf(format: *const WChar, args: VaList) -> c_int {
    unsafe { vfwprintf(__stdoutp, format, args) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn wprintf(format: *const WChar, args: ...) -> c_int {
    unsafe { vfwprintf(__stdoutp, format, args) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn vfwscanf(f: *mut File, format: *const WChar, args: VaList) -> c_int {
    match narrowed(format) {
        Ok(narrow) => unsafe { super::scanning::scan_characters(f, narrow.as_ptr().cast(), args) },
        Err(e) => {
            errno::set(e);
            EOF
        }
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn fwscanf(f: *mut File, format: *const WChar, args: ...) -> c_int {
    unsafe { vfwscanf(f, format, args) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn vwscanf(format: *const WChar, args: VaList) -> c_int {
    unsafe { vfwscanf(__stdinp, format, args) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn wscanf(format: *const WChar, args: ...) -> c_int {
    unsafe { vfwscanf(__stdinp, format, args) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn vswscanf(text: *const WChar, format: *const WChar, mut args: VaList) -> c_int {
    let scanned = narrowed(text).and_then(|text| Ok((text, narrowed(format)?)));
    match scanned {
        Ok((text, format)) => unsafe {
            super::scan::scan_wide(
                &mut super::scan::Text::new(text.as_ptr().cast()),
                format.as_ptr().cast(),
                &mut args,
            )
        },
        Err(e) => {
            errno::set(e);
            EOF
        }
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn swscanf(text: *const WChar, format: *const WChar, args: ...) -> c_int {
    unsafe { vswscanf(text, format, args) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn open_wmemstream(buffer: *mut *mut WChar, size: *mut usize) -> *mut File {
    if buffer.is_null() || size.is_null() {
        return super::null_with(Errno(EINVAL));
    }
    let sink = match super::memory::MemorySink::wide(buffer, size) {
        Ok(sink) => sink,
        Err(e) => return super::null_with(e),
    };
    super::create_stream(
        super::NO_DESCRIPTOR,
        super::Buffering::Full,
        super::Backing::Memory(sink),
    )
    .unwrap_or_else(|e| {
        unsafe { crate::malloc::free((*buffer).cast()) };
        super::null_with(e)
    })
}

static WIDE_LINE: crate::spin::Spin<Vec<WChar>> = crate::spin::Spin::new(Vec::new());

#[unsafe(no_mangle)]
pub unsafe extern "C" fn fgetwln(f: *mut File, length: *mut usize) -> *mut WChar {
    let read = with(f, |s| {
        let mut line = Vec::new();
        loop {
            match read_wide(s) {
                WEOF => return line,
                c => line.push(c as WChar),
            }
            if line.last() == Some(&NEWLINE) {
                return line;
            }
        }
    });
    let line = read.unwrap_or_default();
    unsafe { length.write(line.len()) };
    if line.is_empty() {
        return core::ptr::null_mut();
    }
    WIDE_LINE.with(|kept| {
        *kept = line;
        kept.as_mut_ptr()
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn getwchar_unlocked() -> WInt {
    unsafe { getwchar() }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn getwc_unlocked(f: *mut File) -> WInt {
    unsafe { fgetwc(f) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn putwc_unlocked(c: WChar, f: *mut File) -> WInt {
    unsafe { fputwc(c, f) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn putwchar_unlocked(c: WChar) -> WInt {
    unsafe { fputwc(c, __stdoutp) }
}
