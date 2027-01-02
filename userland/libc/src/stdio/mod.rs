mod custom;
mod format;
mod lines;
mod lock;
mod memory;
mod process;
mod scan;
mod scanning;
mod wide;

pub use custom::{fmemopen, fopencookie, funopen};
pub(crate) use format::{Number, float_alone};
pub use lock::{flockfile, ftrylockfile, funlockfile};
pub use process::{pclose, popen};
pub use wide::{fgetwc, fgetws, fputwc, fputws, fwide, getwc, getwchar, putwc, putwchar, ungetwc};

use alloc::boxed::Box;
use alloc::vec::Vec;
use core::ffi::{CStr, VaList, c_char, c_int, c_void};
use core::ptr;

use hxrt::sync::Mutex;

use crate::errno::{self, EBADF, EINVAL, ENOMEM, Errno};
use crate::fcntl::{AT_FDCWD, O_APPEND, O_CLOEXEC, O_CREAT, O_EXCL, O_RDONLY, O_RDWR, O_TRUNC, O_WRONLY, open_at};
use crate::state;
use crate::unistd::{close, lseek, read, write};

pub const EOF: c_int = -1;
const NO_DESCRIPTOR: c_int = -1;
pub const BUFSIZ: usize = 4096;
pub const IOFBF: c_int = 0;
pub const IOLBF: c_int = 1;
pub const IONBF: c_int = 2;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Buffering {
    Full,
    Line,
    Unbuffered,
}

struct Stream {
    fd: c_int,
    buffering: Buffering,
    output: Vec<u8>,
    input: Vec<u8>,
    taken: usize,
    eof: bool,
    error: bool,
    child: c_int,
    orientation: c_int,
    backing: Backing,
    line: Vec<u8>,
}

enum Backing {
    Descriptor,
    Memory(memory::MemorySink),
    Custom(custom::Handlers),
}

const MOST_PUSHED_BACK: usize = BUFSIZ + 8;

pub struct File {
    stream: Mutex<Stream>,
    holder: lock::Holder,
}

#[unsafe(no_mangle)]
pub static mut __stdinp: *mut File = ptr::null_mut();
#[unsafe(no_mangle)]
pub static mut __stdoutp: *mut File = ptr::null_mut();
#[unsafe(no_mangle)]
pub static mut __stderrp: *mut File = ptr::null_mut();

impl Stream {
    fn write_out(&mut self, bytes: &[u8]) -> Result<(), Errno> {
        let mut rest = bytes;
        while !rest.is_empty() {
            let n = match &mut self.backing {
                Backing::Memory(sink) => return sink.append(rest).inspect_err(|_| self.error = true),
                Backing::Custom(handlers) => handlers.write(rest),
                Backing::Descriptor => unsafe { write(self.fd, rest.as_ptr().cast(), rest.len()) },
            };
            if n <= 0 {
                self.error = true;
                return Err(Errno(errno::get()));
            }
            rest = &rest[n as usize..];
        }
        Ok(())
    }

    fn flush(&mut self) -> Result<(), Errno> {
        let mut pending = core::mem::take(&mut self.output);
        let written = self.write_out(&pending);
        if written.is_ok() {
            pending.clear();
        }
        self.output = pending;
        written
    }

    fn seek(&mut self, offset: i64, whence: c_int) -> i64 {
        match &mut self.backing {
            Backing::Memory(sink) => errno::size(sink.seek(offset, whence).map(|at| at as isize)) as i64,
            Backing::Custom(handlers) => handlers.seek(offset, whence),
            Backing::Descriptor => lseek(self.fd, offset, whence),
        }
    }

    fn appends(&self) -> bool {
        matches!(self.backing, Backing::Descriptor)
            && unsafe { crate::fcntl::fcntl(self.fd, crate::fcntl::F_GETFL) } & O_APPEND != 0
    }

    fn drop_input(&mut self) {
        let unread = self.input.len() - self.taken;
        if unread > 0 {
            self.seek(-(unread as i64), crate::unistd::SEEK_CURRENT);
        }
        self.input.clear();
        self.taken = 0;
    }

    fn put(&mut self, bytes: &[u8]) -> Result<(), Errno> {
        self.drop_input();
        if self.buffering == Buffering::Unbuffered || bytes.len() >= BUFSIZ {
            self.flush()?;
            return self.write_out(bytes);
        }
        self.output.try_reserve(bytes.len()).map_err(|_| Errno(ENOMEM))?;
        self.output.extend_from_slice(bytes);
        let line_done = self.buffering == Buffering::Line && bytes.contains(&b'\n');
        match line_done || self.output.len() >= BUFSIZ {
            true => self.flush(),
            false => Ok(()),
        }
    }

    fn refill(&mut self) -> Result<bool, Errno> {
        self.flush()?;
        self.input.resize(BUFSIZ, 0);
        let n = match &mut self.backing {
            Backing::Memory(_) => errno::size(Err(Errno(EBADF))),
            Backing::Custom(handlers) => handlers.read(&mut self.input),
            Backing::Descriptor => unsafe { read(self.fd, self.input.as_mut_ptr().cast(), BUFSIZ) },
        };
        self.taken = 0;
        match n {
            n if n > 0 => {
                self.input.truncate(n as usize);
                Ok(true)
            }
            0 => {
                self.input.clear();
                self.eof = true;
                Ok(false)
            }
            _ => {
                self.input.clear();
                self.error = true;
                Err(Errno(errno::get()))
            }
        }
    }

    fn buffered_byte(&mut self) -> Option<u8> {
        let byte = *self.input.get(self.taken)?;
        self.taken += 1;
        Some(byte)
    }

    fn take_through(&mut self, delimiter: Option<u8>, limit: usize) -> Option<(&[u8], bool)> {
        if self.taken == self.input.len() && !self.refill().ok()? {
            return None;
        }
        let from = self.taken;
        let room = &self.input[from..][..(self.input.len() - from).min(limit)];
        let found = delimiter.and_then(|wanted| crate::string::find_in(room, wanted));
        let taken = found.map_or(room.len(), |at| at + 1);
        self.taken = from + taken;
        Some((&self.input[from..from + taken], found.is_some()))
    }

    fn next_byte(&mut self) -> Option<u8> {
        if self.taken == self.input.len() && !self.refill().ok()? {
            return None;
        }
        let b = self.input[self.taken];
        self.taken += 1;
        Some(b)
    }
}

fn create(fd: c_int, buffering: Buffering) -> Result<*mut File, Errno> {
    create_stream(fd, buffering, Backing::Descriptor)
}

fn create_stream(fd: c_int, buffering: Buffering, backing: Backing) -> Result<*mut File, Errno> {
    let stream = Stream {
        fd,
        buffering,
        output: Vec::new(),
        input: Vec::new(),
        taken: 0,
        eof: false,
        error: false,
        child: 0,
        orientation: 0,
        backing,
        line: Vec::new(),
    };
    let file = Box::into_raw(Box::new(File {
        stream: Mutex::waking_on_demand(stream),
        holder: lock::Holder::new(),
    }));
    match state::lock() {
        Ok(mut s) => {
            s.streams.push(file as usize);
            Ok(file)
        }
        Err(e) => {
            drop(unsafe { Box::from_raw(file) });
            Err(e)
        }
    }
}

pub fn init() {
    let made = [(0, Buffering::Line), (1, Buffering::Line), (2, Buffering::Unbuffered)]
        .map(|(fd, b)| create(fd, b).unwrap_or_default());
    unsafe {
        __stdinp = made[0];
        __stdoutp = made[1];
        __stderrp = made[2];
    }
}

pub fn flush_all() {
    let streams = state::lock().map(|s| s.streams.clone()).unwrap_or_default();
    for f in streams {
        let file = unsafe { &*(f as *const File) };
        let _ = file.stream.lock().flush();
    }
}

fn with<R>(f: *mut File, op: impl FnOnce(&mut Stream) -> R) -> Result<R, Errno> {
    let file = unsafe { f.as_ref() }.ok_or(Errno(EBADF))?;
    file.holder.wait_turn();
    Ok(op(&mut file.stream.lock()))
}

fn stdout() -> *mut File {
    unsafe { __stdoutp }
}

fn mode_flags(mode: &[u8]) -> Result<c_int, Errno> {
    let (&first, rest) = mode.split_first().ok_or(Errno(EINVAL))?;
    let update = rest.contains(&b'+');
    let mut flags = match (first, update) {
        (b'r', false) => O_RDONLY,
        (b'r', true) => O_RDWR,
        (b'w', false) => O_WRONLY | O_CREAT | O_TRUNC,
        (b'w', true) => O_RDWR | O_CREAT | O_TRUNC,
        (b'a', false) => O_WRONLY | O_CREAT | O_APPEND,
        (b'a', true) => O_RDWR | O_CREAT | O_APPEND,
        _ => return Err(Errno(EINVAL)),
    };
    for &m in rest {
        match m {
            b'+' | b'b' => {}
            b'x' if first == b'w' => flags |= O_EXCL,
            b'e' => flags |= O_CLOEXEC,
            _ => return Err(Errno(EINVAL)),
        }
    }
    Ok(flags)
}

fn null_with(e: Errno) -> *mut File {
    errno::set(e);
    ptr::null_mut()
}

const NEW_FILE_MODE: u32 = 0o666;

#[unsafe(no_mangle)]
pub unsafe extern "C" fn fopen(path: *const c_char, mode: *const c_char) -> *mut File {
    let opened = crate::path::c_bytes(mode).and_then(mode_flags).and_then(|flags| {
        let fd = open_at(AT_FDCWD, path, flags, NEW_FILE_MODE)?;
        create(fd, Buffering::Full).inspect_err(|_| {
            close(fd);
        })
    });
    opened.unwrap_or_else(null_with)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn fdopen(fd: c_int, mode: *const c_char) -> *mut File {
    let checked = crate::path::c_bytes(mode).and_then(mode_flags).and_then(|flags| {
        let status = unsafe { crate::fcntl::fcntl(fd, crate::fcntl::F_GETFL) };
        if status < 0 {
            return Err(Errno(errno::get()));
        }
        let added = flags & O_APPEND & !status;
        if added != 0 && unsafe { crate::fcntl::fcntl(fd, crate::fcntl::F_SETFL, status | added) } < 0 {
            return Err(Errno(errno::get()));
        }
        create(fd, Buffering::Full)
    });
    checked.unwrap_or_else(null_with)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn open_memstream(buffer: *mut *mut c_char, size: *mut usize) -> *mut File {
    if buffer.is_null() || size.is_null() {
        return null_with(Errno(EINVAL));
    }
    let sink = match memory::MemorySink::new(buffer, size) {
        Ok(sink) => sink,
        Err(e) => return null_with(e),
    };
    create_stream(NO_DESCRIPTOR, Buffering::Full, Backing::Memory(sink)).unwrap_or_else(|e| {
        unsafe { crate::malloc::free((*buffer).cast()) };
        null_with(e)
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn fclose(f: *mut File) -> c_int {
    if f.is_null() {
        return errno::status(Err(Errno(EBADF)));
    }
    let flushed = with(f, Stream::flush).and_then(|r| r);
    if let Ok(mut s) = state::lock() {
        s.streams.retain(|&p| p != f as usize);
    }
    let file = unsafe { Box::from_raw(f) };
    let closed = {
        let mut s = file.stream.lock();
        let fd = s.fd;
        match &mut s.backing {
            Backing::Memory(_) => 0,
            Backing::Custom(handlers) => handlers.close(),
            Backing::Descriptor => close(fd),
        }
    };
    match (flushed, closed) {
        (Ok(()), 0) => 0,
        (Err(e), _) => {
            errno::set(e);
            EOF
        }
        _ => EOF,
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn fflush(f: *mut File) -> c_int {
    if f.is_null() {
        flush_all();
        return 0;
    }
    match with(f, Stream::flush).and_then(|r| r) {
        Ok(()) => 0,
        Err(e) => {
            errno::set(e);
            EOF
        }
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn fwrite(data: *const c_void, size: usize, count: usize, f: *mut File) -> usize {
    let Some(total) = size.checked_mul(count).filter(|&t| t > 0) else {
        return 0;
    };
    let bytes = unsafe { core::slice::from_raw_parts(data.cast::<u8>(), total) };
    match with(f, |s| s.put(bytes)) {
        Ok(Ok(())) => count,
        Ok(Err(e)) | Err(e) => {
            errno::set(e);
            0
        }
    }
}

fn flush_stdout_for(f: *mut File) {
    if with(f, |s| s.taken < s.input.len()).unwrap_or(false) {
        return;
    }
    let out = stdout();
    if !out.is_null() && out != f {
        let _ = with(out, |s| {
            if s.buffering == Buffering::Line {
                let _ = s.flush();
            }
        });
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn fread(data: *mut c_void, size: usize, count: usize, f: *mut File) -> usize {
    let Some(total) = size.checked_mul(count).filter(|&t| t > 0) else {
        return 0;
    };
    flush_stdout_for(f);
    let out = unsafe { core::slice::from_raw_parts_mut(data.cast::<u8>(), total) };
    let got = with(f, |s| {
        let mut n = 0;
        while n < total {
            if s.taken == s.input.len() && !s.refill().unwrap_or(false) {
                break;
            }
            let take = (s.input.len() - s.taken).min(total - n);
            out[n..n + take].copy_from_slice(&s.input[s.taken..s.taken + take]);
            s.taken += take;
            n += take;
        }
        n
    });
    got.unwrap_or(0) / size
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn fgetc(f: *mut File) -> c_int {
    if let Ok(Some(byte)) = with(f, Stream::buffered_byte) {
        return c_int::from(byte);
    }
    flush_stdout_for(f);
    with(f, |s| s.next_byte().map_or(EOF, c_int::from)).unwrap_or(EOF)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn getc(f: *mut File) -> c_int {
    unsafe { fgetc(f) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn getchar() -> c_int {
    unsafe { fgetc(__stdinp) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ungetc(c: c_int, f: *mut File) -> c_int {
    if c == EOF {
        return EOF;
    }
    with(f, |s| {
        if s.taken > 0 {
            s.taken -= 1;
            s.input[s.taken] = c as u8;
        } else if s.input.len() < MOST_PUSHED_BACK && s.input.try_reserve(1).is_ok() {
            s.input.insert(0, c as u8);
        } else {
            return EOF;
        }
        s.eof = false;
        c & 0xff
    })
    .unwrap_or(EOF)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn fgets(buf: *mut c_char, size: c_int, f: *mut File) -> *mut c_char {
    let Some(limit) = usize::try_from(size).ok().filter(|&n| n > 0) else {
        errno::set(Errno(EINVAL));
        return ptr::null_mut();
    };
    flush_stdout_for(f);
    let got = with(f, |s| {
        let mut n = 0;
        while n + 1 < limit {
            let Some((chunk, ended)) = s.take_through(Some(b'\n'), limit - 1 - n) else {
                break;
            };
            unsafe { ptr::copy_nonoverlapping(chunk.as_ptr(), buf.cast::<u8>().add(n), chunk.len()) };
            n += chunk.len();
            if ended {
                break;
            }
        }
        n
    });
    match got {
        Ok(n) if n > 0 || limit == 1 => {
            unsafe { *buf.add(n) = 0 };
            buf
        }
        _ => ptr::null_mut(),
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn getdelim(
    line: *mut *mut c_char,
    capacity: *mut usize,
    delimiter: c_int,
    f: *mut File,
) -> isize {
    if line.is_null() || capacity.is_null() {
        errno::set(Errno(EINVAL));
        return -1;
    }
    flush_stdout_for(f);
    let collected = with(f, |s| {
        let wanted = u8::try_from(delimiter).ok();
        let mut bytes = Vec::new();
        while let Some((chunk, ended)) = s.take_through(wanted, usize::MAX) {
            bytes.try_reserve(chunk.len()).map_err(|_| Errno(ENOMEM))?;
            bytes.extend_from_slice(chunk);
            if ended {
                break;
            }
        }
        Ok::<_, Errno>(bytes)
    });
    let bytes = match collected.and_then(|read| read) {
        Ok(bytes) => bytes,
        Err(e) => {
            errno::set(e);
            return -1;
        }
    };
    if bytes.is_empty() {
        return -1;
    }
    let needed = bytes.len() + 1;
    if unsafe { (*line).is_null() || *capacity < needed } {
        let grown = unsafe { crate::malloc::realloc((*line).cast(), needed) };
        if grown.is_null() {
            return -1;
        }
        unsafe {
            *line = grown.cast();
            *capacity = needed;
        }
    }
    unsafe {
        ptr::copy_nonoverlapping(bytes.as_ptr(), (*line).cast::<u8>(), bytes.len());
        *(*line).add(bytes.len()) = 0;
    }
    bytes.len() as isize
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn getline(line: *mut *mut c_char, capacity: *mut usize, f: *mut File) -> isize {
    unsafe { getdelim(line, capacity, c_int::from(b'\n'), f) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn fputc(c: c_int, f: *mut File) -> c_int {
    let byte = c as u8;
    match with(f, |s| s.put(&[byte])) {
        Ok(Ok(())) => c_int::from(byte),
        _ => EOF,
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn putc(c: c_int, f: *mut File) -> c_int {
    unsafe { fputc(c, f) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn putchar(c: c_int) -> c_int {
    unsafe { fputc(c, stdout()) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn fputs(text: *const c_char, f: *mut File) -> c_int {
    let bytes = unsafe { CStr::from_ptr(text) }.to_bytes();
    match with(f, |s| s.put(bytes)) {
        Ok(Ok(())) => 0,
        _ => EOF,
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn puts(text: *const c_char) -> c_int {
    let bytes = unsafe { CStr::from_ptr(text) }.to_bytes();
    match with(stdout(), |s| s.put(bytes).and_then(|()| s.put(b"\n"))) {
        Ok(Ok(())) => 0,
        _ => EOF,
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn feof(f: *mut File) -> c_int {
    with(f, |s| c_int::from(s.eof)).unwrap_or(0)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ferror(f: *mut File) -> c_int {
    with(f, |s| c_int::from(s.error)).unwrap_or(0)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn clearerr(f: *mut File) {
    let _ = with(f, |s| {
        s.eof = false;
        s.error = false;
    });
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn fileno(f: *mut File) -> c_int {
    let fd = with(f, |s| s.fd).and_then(|fd| match fd {
        NO_DESCRIPTOR => Err(Errno(EBADF)),
        fd => Ok(fd),
    });
    errno::status(fd)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn setvbuf(f: *mut File, _buf: *mut c_char, mode: c_int, _size: usize) -> c_int {
    let buffering = match mode {
        IOFBF => Buffering::Full,
        IOLBF => Buffering::Line,
        IONBF => Buffering::Unbuffered,
        _ => return EOF,
    };
    with(f, |s| {
        let _ = s.flush();
        s.buffering = buffering;
        0
    })
    .unwrap_or(EOF)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn fseeko(f: *mut File, offset: i64, whence: c_int) -> c_int {
    let sought = with(f, |s| {
        s.flush()?;
        s.drop_input();
        match s.seek(offset, whence) {
            -1 => Err(Errno(errno::get())),
            _ => {
                s.eof = false;
                Ok(0)
            }
        }
    });
    errno::status(sought.and_then(|r| r))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn fseek(f: *mut File, offset: core::ffi::c_long, whence: c_int) -> c_int {
    unsafe { fseeko(f, offset, whence) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ftello(f: *mut File) -> i64 {
    let told = with(f, |s| {
        let whence = match !s.output.is_empty() && s.appends() {
            true => crate::unistd::SEEK_FINISH,
            false => crate::unistd::SEEK_CURRENT,
        };
        let base = s.seek(0, whence);
        match base {
            -1 => -1,
            b => b + s.output.len() as i64 - (s.input.len() - s.taken) as i64,
        }
    });
    told.unwrap_or(-1)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ftell(f: *mut File) -> core::ffi::c_long {
    unsafe { ftello(f) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rewind(f: *mut File) {
    unsafe {
        fseeko(f, 0, 0);
        clearerr(f);
    }
}

const USUAL_FORMATTED_BYTES: usize = 128;

pub(crate) unsafe fn formatted(fmt: *const c_char, args: &mut VaList) -> Result<Vec<u8>, Errno> {
    let mut out = Vec::with_capacity(USUAL_FORMATTED_BYTES);
    unsafe { format::format(&mut out, fmt, args) }?;
    Ok(out)
}

pub(crate) unsafe fn formatted_wide(fmt: *const c_char, args: &mut VaList) -> Result<Vec<u8>, Errno> {
    let mut out = Vec::with_capacity(USUAL_FORMATTED_BYTES);
    unsafe { format::format_counting(&mut out, fmt, args, true) }?;
    Ok(out)
}

fn count(len: usize) -> c_int {
    c_int::try_from(len).unwrap_or_else(|_| {
        errno::set(Errno(crate::errno::EOVERFLOW));
        -1
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn vfprintf(f: *mut File, fmt: *const c_char, mut args: VaList) -> c_int {
    let written = unsafe { formatted(fmt, &mut args) }.and_then(|text| {
        with(f, |s| s.put(&text)).and_then(|r| r)?;
        Ok(text.len())
    });
    match written {
        Ok(n) => count(n),
        Err(e) => errno::status(Err(e)),
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn fprintf(f: *mut File, fmt: *const c_char, args: ...) -> c_int {
    unsafe { vfprintf(f, fmt, args) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn vprintf(fmt: *const c_char, args: VaList) -> c_int {
    unsafe { vfprintf(stdout(), fmt, args) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn printf(fmt: *const c_char, args: ...) -> c_int {
    unsafe { vfprintf(stdout(), fmt, args) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn vdprintf(fd: c_int, fmt: *const c_char, mut args: VaList) -> c_int {
    let written = unsafe { formatted(fmt, &mut args) }.and_then(|text| {
        let n = unsafe { write(fd, text.as_ptr().cast(), text.len()) };
        match n {
            -1 => Err(Errno(errno::get())),
            n => Ok(n as usize),
        }
    });
    match written {
        Ok(n) => count(n),
        Err(e) => errno::status(Err(e)),
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn dprintf(fd: c_int, fmt: *const c_char, args: ...) -> c_int {
    unsafe { vdprintf(fd, fmt, args) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn vsnprintf(buf: *mut c_char, size: usize, fmt: *const c_char, mut args: VaList) -> c_int {
    match unsafe { formatted(fmt, &mut args) } {
        Ok(text) => {
            if size > 0 && !buf.is_null() {
                let n = text.len().min(size - 1);
                unsafe {
                    ptr::copy_nonoverlapping(text.as_ptr(), buf.cast::<u8>(), n);
                    *buf.add(n) = 0;
                }
            }
            count(text.len())
        }
        Err(e) => errno::status(Err(e)),
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn vsprintf(buf: *mut c_char, fmt: *const c_char, args: VaList) -> c_int {
    unsafe { vsnprintf(buf, usize::MAX, fmt, args) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn sprintf(buf: *mut c_char, fmt: *const c_char, args: ...) -> c_int {
    unsafe { vsnprintf(buf, usize::MAX, fmt, args) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn snprintf(buf: *mut c_char, size: usize, fmt: *const c_char, args: ...) -> c_int {
    unsafe { vsnprintf(buf, size, fmt, args) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn vasprintf(out: *mut *mut c_char, fmt: *const c_char, mut args: VaList) -> c_int {
    let made = unsafe { formatted(fmt, &mut args) }.and_then(|text| {
        let p = crate::malloc::heap_bytes(text.len() + 1).cast::<u8>();
        if p.is_null() {
            return Err(Errno(ENOMEM));
        }
        unsafe {
            ptr::copy_nonoverlapping(text.as_ptr(), p, text.len());
            *p.add(text.len()) = 0;
            *out = p.cast();
        }
        Ok(text.len())
    });
    match made {
        Ok(n) => count(n),
        Err(e) => errno::status(Err(e)),
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn asprintf(out: *mut *mut c_char, fmt: *const c_char, args: ...) -> c_int {
    unsafe { vasprintf(out, fmt, args) }
}

pub(crate) fn write_stderr(bytes: &[u8]) {
    let _ = with(unsafe { __stderrp }, |s| s.put(bytes));
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn perror(prefix: *const c_char) {
    let message = crate::string::message(errno::get());
    let mut line = Vec::new();
    if !prefix.is_null() {
        let p = unsafe { CStr::from_ptr(prefix) }.to_bytes();
        if !p.is_empty() {
            line.extend_from_slice(p);
            line.extend_from_slice(b": ");
        }
    }
    line.extend_from_slice(message.to_bytes());
    line.push(b'\n');
    write_stderr(&line);
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn remove(path: *const c_char) -> c_int {
    let saved = errno::get();
    match unsafe { crate::unistd::unlink(path) } {
        0 => 0,
        _ if errno::get() == crate::errno::EISDIR => {
            errno::set(Errno(saved));
            unsafe { crate::unistd::rmdir(path) }
        }
        failed => failed,
    }
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct FilePosition {
    offset: i64,
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn fgetpos(f: *mut File, out: *mut FilePosition) -> c_int {
    match unsafe { ftello(f) } {
        -1 => -1,
        _ if out.is_null() => errno::status(Err(Errno(EINVAL))),
        offset => {
            unsafe { out.write(FilePosition { offset }) };
            0
        }
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn fsetpos(f: *mut File, at: *const FilePosition) -> c_int {
    match unsafe { at.as_ref() } {
        Some(position) => unsafe { fseeko(f, position.offset, 0) },
        None => errno::status(Err(Errno(EINVAL))),
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn setbuf(f: *mut File, buf: *mut c_char) {
    let mode = if buf.is_null() { IONBF } else { IOFBF };
    unsafe { setvbuf(f, buf, mode, BUFSIZ) };
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn setbuffer(f: *mut File, buf: *mut c_char, size: usize) {
    let mode = if buf.is_null() { IONBF } else { IOFBF };
    unsafe { setvbuf(f, buf, mode, size) };
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn setlinebuf(f: *mut File) -> c_int {
    unsafe { setvbuf(f, ptr::null_mut(), IOLBF, 0) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn getc_unlocked(f: *mut File) -> c_int {
    unsafe { fgetc(f) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn getchar_unlocked() -> c_int {
    unsafe { fgetc(__stdinp) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn putc_unlocked(c: c_int, f: *mut File) -> c_int {
    unsafe { fputc(c, f) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn putchar_unlocked(c: c_int) -> c_int {
    unsafe { fputc(c, stdout()) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn tmpfile() -> *mut File {
    let mut name = *b"/tmp/tmpfile.XXXXXXXX\0";
    let fd = unsafe { crate::temp::mkostemp(name.as_mut_ptr().cast(), O_CLOEXEC) };
    if fd < 0 {
        return ptr::null_mut();
    }
    unsafe { crate::unistd::unlink(name.as_ptr().cast()) };
    create(fd, Buffering::Full).unwrap_or_else(|e| {
        close(fd);
        null_with(e)
    })
}

fn reopen(path: *const c_char, mode: *const c_char, f: *mut File) -> Result<*mut File, Errno> {
    let flags = mode_flags(crate::path::c_bytes(mode)?)?;
    let old = with(f, |s| {
        let _ = s.flush();
        s.drop_input();
        s.eof = false;
        s.error = false;
        s.orientation = 0;
        s.fd
    })?;
    if path.is_null() {
        return Err(Errno(EBADF));
    }
    let fd = open_at(AT_FDCWD, path, flags & !O_CLOEXEC, NEW_FILE_MODE)?;
    if fd != old {
        let moved = crate::unistd::dup2(fd, old);
        close(fd);
        if moved < 0 {
            return Err(Errno(errno::get()));
        }
    }
    if flags & O_CLOEXEC != 0 {
        unsafe { crate::fcntl::fcntl(old, crate::fcntl::F_SETFD, crate::fcntl::FD_CLOEXEC) };
    }
    Ok(f)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn freopen(path: *const c_char, mode: *const c_char, f: *mut File) -> *mut File {
    reopen(path, mode, f).unwrap_or_else(null_with)
}

pub(crate) fn pass_on_streams(streams: &[usize], from: usize, to: usize) {
    for &stream in streams {
        let file = unsafe { &*(stream as *const File) };
        file.stream.abandon_holders();
        file.holder.pass_on(from, to);
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn fgetln(f: *mut File, length: *mut usize) -> *mut c_char {
    flush_stdout_for(f);
    let line = with(f, |s| {
        let mut line = core::mem::take(&mut s.line);
        line.clear();
        while line.last() != Some(&b'\n')
            && let Some(b) = s.next_byte()
        {
            line.push(b);
        }
        s.line = line;
        (s.line.as_mut_ptr().cast::<c_char>(), s.line.len())
    });
    match line {
        Ok((text, count)) if count > 0 => {
            unsafe { length.write(count) };
            text
        }
        _ => ptr::null_mut(),
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn fpurge(f: *mut File) -> c_int {
    let purged = with(f, |s| {
        s.output.clear();
        s.input.clear();
        s.taken = 0;
        0
    });
    errno::status(purged)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn __fpurge(f: *mut File) {
    unsafe { fpurge(f) };
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn __fpending(f: *mut File) -> usize {
    with(f, |s| s.output.len()).unwrap_or(0)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn getw(f: *mut File) -> c_int {
    let mut word: c_int = 0;
    match unsafe { fread((&raw mut word).cast(), size_of::<c_int>(), 1, f) } {
        1 => word,
        _ => EOF,
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn putw(word: c_int, f: *mut File) -> c_int {
    match unsafe { fwrite((&raw const word).cast(), size_of::<c_int>(), 1, f) } {
        1 => 0,
        _ => EOF,
    }
}

macro_rules! unlocked {
    ($($name:ident = $locked:ident($($arg:ident: $ty:ty),*) $(-> $out:ty)?;)*) => {$(
        #[unsafe(no_mangle)]
        pub unsafe extern "C" fn $name($($arg: $ty),*) $(-> $out)? {
            unsafe { $locked($($arg),*) }
        }
    )*};
}

unlocked! {
    feof_unlocked = feof(f: *mut File) -> c_int;
    ferror_unlocked = ferror(f: *mut File) -> c_int;
    clearerr_unlocked = clearerr(f: *mut File);
    fileno_unlocked = fileno(f: *mut File) -> c_int;
    fflush_unlocked = fflush(f: *mut File) -> c_int;
    fgetc_unlocked = fgetc(f: *mut File) -> c_int;
    fputc_unlocked = fputc(c: c_int, f: *mut File) -> c_int;
    fgets_unlocked = fgets(buf: *mut c_char, size: c_int, f: *mut File) -> *mut c_char;
    fputs_unlocked = fputs(text: *const c_char, f: *mut File) -> c_int;
    fread_unlocked = fread(data: *mut c_void, size: usize, count: usize, f: *mut File) -> usize;
    fwrite_unlocked = fwrite(data: *const c_void, size: usize, count: usize, f: *mut File) -> usize;
}

fn holds(f: *mut File, question: impl FnOnce(&Stream) -> bool) -> c_int {
    with(f, |s| c_int::from(question(s))).unwrap_or(0)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn __flbf(f: *mut File) -> c_int {
    holds(f, |s| matches!(s.buffering, Buffering::Line))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn __freading(f: *mut File) -> c_int {
    holds(f, |s| s.output.is_empty() && s.taken < s.input.len())
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn __fwriting(f: *mut File) -> c_int {
    holds(f, |s| !s.output.is_empty())
}
