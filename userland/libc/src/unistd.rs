use alloc::string::String;
use core::ffi::{c_char, c_int, c_uint, c_void};
use core::sync::atomic::{AtomicI32, Ordering};

use hxproto::vfs::{self, IO_BYTES, READY_READ, READY_WRITE, SEEK_CUR, SEEK_END, SEEK_SET};
use hxproto::{Bytes, Cap};

use crate::errno::{self, EINVAL, EPERM, EPIPE, ERANGE, Errno};
use crate::event::{self, Direction};
use crate::fcntl::{O_CLOEXEC, O_DURABLE, O_NONBLOCK, O_RDONLY, O_WRONLY, duplicate_from};
use crate::interrupt;
use crate::job::Use;
use crate::path::{self, Place};
use crate::state::{self, Fd};
use crate::window::{self, Position};

pub const STDIN_FILENO: c_int = 0;
pub const STDOUT_FILENO: c_int = 1;
pub const STDERR_FILENO: c_int = 2;
pub const SEEK_START: c_int = 0;
pub const SEEK_CURRENT: c_int = 1;
pub const SEEK_FINISH: c_int = 2;

fn handle_of(fd: c_int) -> Result<state::Fd, Errno> {
    state::lock()?.fd(fd)
}

fn nonblocking(fd: &Fd) -> bool {
    fd.status & O_NONBLOCK != 0
}

fn read_some(fd: c_int, buf: *mut c_void, count: usize) -> Result<isize, Errno> {
    let entry = handle_of(fd)?;
    if count == 0 {
        return Ok(0);
    }
    let out = unsafe { core::slice::from_raw_parts_mut(buf.cast::<u8>(), count) };
    if entry.needs_socket_transfer() {
        return crate::net::read_socket(fd, out);
    }
    crate::job::may_use_terminal(entry.file, Use::Read)?;
    if !nonblocking(&entry)
        && let Some(read) = window::read(entry.file, out, Position::Current)
    {
        return read.map(|n| n as isize);
    }
    let file = state::file(entry.file);
    let wanted = count.min(IO_BYTES) as u32;
    let read = || match file.read(wanted) {
        Err(vfs::Error::WouldBlock) => Ok(None),
        read => Ok(Some(read?)),
    };
    let got = match nonblocking(&entry) {
        true => Some(file.read_now(wanted)?),
        false => interrupt::until_done(entry.file, READY_READ, |block| match block {
            true => read(),
            false => match file.read_now(wanted) {
                Ok(nothing) if nothing.as_slice().is_empty() => read(),
                Err(vfs::Error::WouldBlock) if crate::termios::is_timed(&file) => Ok(None),
                got => Ok(Some(got?)),
            },
        })?,
    };
    let Some(got) = got else {
        return crate::termios::timed_read(fd, &file, out);
    };
    let got = got.as_slice();
    out[..got.len()].copy_from_slice(got);
    let filled = match got.len() == IO_BYTES && count > IO_BYTES && window::is_seekable(entry.file) {
        true => fill(out, IO_BYTES, |_, wanted| Ok(file.read_now(wanted)?))?,
        false => got.len(),
    };
    Ok(filled as isize)
}

fn fill(
    out: &mut [u8],
    already: usize,
    mut receive: impl FnMut(usize, u32) -> Result<Bytes<IO_BYTES>, Errno>,
) -> Result<usize, Errno> {
    let mut done = already;
    while done < out.len() {
        let wanted = (out.len() - done).min(IO_BYTES);
        let got = match receive(done, wanted as u32) {
            Ok(got) => got,
            Err(_) if done > 0 => break,
            Err(e) => return Err(e),
        };
        let got = got.as_slice();
        out[done..done + got.len()].copy_from_slice(got);
        done += got.len();
        if got.len() < wanted {
            break;
        }
    }
    Ok(done)
}

pub(crate) fn is_seekable(fd: c_int) -> bool {
    handle_of(fd).is_ok_and(|entry| window::is_seekable(entry.file))
}

pub(crate) fn read_into(fd: c_int, buf: *mut c_void, count: usize) -> Result<isize, Errno> {
    event::transferred(fd, Direction::Read, count, read_some(fd, buf, count))
}

fn offset_of(offset: i64) -> Result<u64, Errno> {
    u64::try_from(offset).map_err(|_| Errno(EINVAL))
}

fn read_at_into(fd: c_int, buf: *mut c_void, count: usize, offset: i64) -> Result<isize, Errno> {
    let entry = handle_of(fd)?;
    let offset = offset_of(offset)?;
    if count == 0 {
        return Ok(0);
    }
    let out = unsafe { core::slice::from_raw_parts_mut(buf.cast::<u8>(), count) };
    if let Some(read) = window::read(entry.file, out, Position::At(offset)) {
        return read.map(|n| n as isize);
    }
    let file = state::file(entry.file);
    fill(out, 0, |done, wanted| Ok(file.read_at(offset + done as u64, wanted)?)).map(|n| n as isize)
}

fn settle(entry: &Fd, written: isize) -> Result<isize, Errno> {
    if written > 0 && entry.status & O_DURABLE != 0 {
        state::file(entry.file).sync()?;
    }
    Ok(written)
}

fn write_at_from(fd: c_int, buf: *const c_void, count: usize, offset: i64) -> Result<isize, Errno> {
    let entry = handle_of(fd)?;
    let start = offset_of(offset)?;
    let file = state::file(entry.file);
    let data = bytes_of(buf, count);
    let bulk = window::write(entry.file, data, &Position::At(start))?;
    send_chunks(data, bulk, |done, wire| Ok(file.write_at(start + done as u64, wire)?))
        .and_then(|written| settle(&entry, written))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pread(fd: c_int, buf: *mut c_void, count: usize, offset: i64) -> isize {
    crate::pthread::testcancel();
    errno::size(read_at_into(fd, buf, count, offset))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pwrite(fd: c_int, buf: *const c_void, count: usize, offset: i64) -> isize {
    crate::pthread::testcancel();
    errno::size(write_at_from(fd, buf, count, offset))
}

fn bytes_of<'a>(buf: *const c_void, count: usize) -> &'a [u8] {
    match count {
        0 => &[],
        _ => unsafe { core::slice::from_raw_parts(buf.cast::<u8>(), count) },
    }
}

fn send_chunks(
    data: &[u8],
    sent: usize,
    mut send: impl FnMut(usize, Bytes<IO_BYTES>) -> Result<u32, Errno>,
) -> Result<isize, Errno> {
    let mut done = sent;
    while done < data.len() {
        let end = data.len().min(done + IO_BYTES);
        let wire = Bytes::from_slice(&data[done..end]).ok_or(Errno(EINVAL))?;
        match send(done, wire) {
            Ok(0) => break,
            Ok(n) => done += n as usize,
            Err(_) if done > 0 => break,
            Err(e) => return Err(e),
        }
    }
    Ok(done as isize)
}

fn write_from(fd: c_int, buf: *const c_void, count: usize) -> Result<isize, Errno> {
    let entry = handle_of(fd)?;
    if entry.needs_socket_transfer() {
        let sent = crate::net::write_socket(fd, bytes_of(buf, count));
        return event::transferred(fd, Direction::Write, count, sent);
    }
    crate::job::may_use_terminal(entry.file, Use::Write)?;
    let file = state::file(entry.file);
    let data = bytes_of(buf, count);
    let bulk = window::write(entry.file, data, &Position::Current)?;
    let sent = send_chunks(data, bulk, |_, wire| match nonblocking(&entry) {
        true => Ok(file.write_now(wire)?),
        false => interrupt::until_done(entry.file, READY_WRITE, |block| {
            Ok(if block { file.write(wire) } else { file.write_now(wire) }?)
        }),
    })
    .and_then(|written| settle(&entry, written));
    event::transferred(fd, Direction::Write, count, sent)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn read(fd: c_int, buf: *mut c_void, count: usize) -> isize {
    crate::pthread::testcancel();
    errno::size(read_into(fd, buf, count))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn write(fd: c_int, buf: *const c_void, count: usize) -> isize {
    crate::pthread::testcancel();
    let written = write_from(fd, buf, count);
    if written == Err(Errno(EPIPE)) {
        crate::signal::broken_pipe();
    }
    errno::size(written)
}

#[unsafe(no_mangle)]
pub extern "C" fn lseek(fd: c_int, offset: i64, whence: c_int) -> i64 {
    let sought = handle_of(fd).and_then(|f| {
        let whence = match whence {
            0 => SEEK_SET,
            1 => SEEK_CUR,
            2 => SEEK_END,
            _ => return Err(Errno(EINVAL)),
        };
        Ok(state::file(f.file).seek(offset, whence)? as i64)
    });
    sought.unwrap_or_else(|e| {
        errno::set(e);
        -1
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn posix_close(fd: c_int, flag: c_int) -> c_int {
    match flag {
        0 => close(fd),
        _ => errno::status(Err(Errno(EINVAL))),
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn close(fd: c_int) -> c_int {
    crate::pthread::testcancel();
    crate::filelock::forget_record_locks(fd);
    errno::status(state::lock().and_then(|mut s| s.take(fd)).map(|f| {
        event::forget_descriptor(fd);
        state::release(f.file);
        event::forget_unused(f.queue);
        0
    }))
}

#[unsafe(no_mangle)]
pub extern "C" fn dup(fd: c_int) -> c_int {
    errno::status(duplicate_from(fd, 0, false))
}

fn duplicate_to(old: c_int, new: c_int, cloexec: bool) -> Result<c_int, Errno> {
    let source = handle_of(old)?;
    let target = usize::try_from(new)
        .ok()
        .filter(|&n| n < state::OPEN_MAX)
        .ok_or(Errno(crate::errno::EBADF))?;
    if old == new {
        return Ok(new);
    }
    let copy = hxproto::vfs::handle(state::file(source.file).duplicate()?)
        .map_err(Errno::from)?
        .endpoint()
        .0;
    let fd = source.duplicate(copy, cloexec);
    crate::filelock::forget_record_locks(new);
    let replaced = match state::lock() {
        Ok(mut s) => s.put(target, fd),
        Err(e) => {
            state::release(copy);
            return Err(e);
        }
    };
    if let Some(r) = replaced {
        event::forget_descriptor(new);
        state::release(r.file);
        event::forget_unused(r.queue);
    }
    Ok(new)
}

#[unsafe(no_mangle)]
pub extern "C" fn dup2(old: c_int, new: c_int) -> c_int {
    errno::status(duplicate_to(old, new, false))
}

#[unsafe(no_mangle)]
pub extern "C" fn dup3(old: c_int, new: c_int, flags: c_int) -> c_int {
    errno::status(match (old == new, flags & !O_CLOEXEC) {
        (false, 0) => duplicate_to(old, new, flags & O_CLOEXEC != 0),
        _ => Err(Errno(EINVAL)),
    })
}

fn make_pipe(fds: *mut c_int, flags: c_int) -> Result<c_int, Errno> {
    if flags & !(O_CLOEXEC | O_NONBLOCK) != 0 {
        return Err(Errno(EINVAL));
    }
    let status = flags & O_NONBLOCK;
    let root = state::lock()?.files()?.root;
    let (r, w) = state::file(root).open_pipe()?;
    let cloexec = flags & O_CLOEXEC != 0;
    let (r, w) = (r.endpoint().0, w.endpoint().0);
    let placed = state::lock().and_then(|mut s| {
        let read_end = s.insert(0, Fd::new(r, O_RDONLY | status, cloexec))?;
        match s.insert(0, Fd::new(w, O_WRONLY | status, cloexec)) {
            Ok(write_end) => Ok((read_end, write_end)),
            Err(e) => {
                let _ = s.take(read_end);
                Err(e)
            }
        }
    });
    match placed {
        Ok((read_end, write_end)) => {
            unsafe {
                *fds = read_end;
                *fds.add(1) = write_end;
            }
            Ok(0)
        }
        Err(e) => {
            state::release(r);
            state::release(w);
            Err(e)
        }
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pipe(fds: *mut c_int) -> c_int {
    errno::status(make_pipe(fds, 0))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pipe2(fds: *mut c_int, flags: c_int) -> c_int {
    errno::status(make_pipe(fds, flags))
}

fn change_dir(name: *const c_char) -> Result<c_int, Errno> {
    let bytes = path::c_bytes(name)?;
    let base = match bytes.starts_with(b"/") {
        true => String::from("/"),
        false => crate::cwd::current_path()?,
    };
    let cwd = state::lock()?.files()?.cwd;
    let place = Place::named(cwd, name)?;
    let opened = place
        .directory()
        .open(place.path(), hxproto::vfs::SEARCH | hxproto::vfs::DIRECTORY, 0)?;
    let physical = crate::link::canonical(bytes, base.as_bytes())
        .ok()
        .and_then(|p| String::from_utf8(p).ok());
    let next = hxproto::vfs::handle(opened).map_err(Errno::from)?.endpoint().0;
    let mut s = state::lock()?;
    let files = s.files()?;
    let previous = core::mem::replace(&mut files.cwd, next);
    files.cwd_path = physical;
    drop(s);
    state::release(previous);
    Ok(0)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn chdir(name: *const c_char) -> c_int {
    errno::status(change_dir(name))
}

fn current_dir(buf: *mut c_char, size: usize) -> Result<*mut c_char, Errno> {
    if buf.is_null() || size == 0 {
        return Err(Errno(EINVAL));
    }
    let path = crate::cwd::current_path()?;
    let text = path.as_bytes();
    if text.len() + 1 > size {
        return Err(Errno(ERANGE));
    }
    unsafe {
        core::ptr::copy_nonoverlapping(text.as_ptr(), buf.cast::<u8>(), text.len());
        *buf.add(text.len()) = 0;
    }
    Ok(buf)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn getcwd(buf: *mut c_char, size: usize) -> *mut c_char {
    current_dir(buf, size).unwrap_or_else(|e| {
        errno::set(e);
        core::ptr::null_mut()
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn mkdir(name: *const c_char, mode: u16) -> c_int {
    unsafe { mkdirat(crate::fcntl::AT_FDCWD, name, mode) }
}

fn make_directory(dirfd: c_int, name: *const c_char, mode: u16) -> Result<c_int, Errno> {
    let place = Place::at(dirfd, name)?;
    place.directory().make_dir(place.path(), crate::perm::masked(mode))?;
    Ok(0)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn mkdirat(dirfd: c_int, name: *const c_char, mode: u16) -> c_int {
    errno::status(make_directory(dirfd, name, mode))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn mkfifoat(dirfd: c_int, name: *const c_char, mode: u16) -> c_int {
    let made = Place::at(dirfd, name).and_then(|place| {
        place.directory().make_fifo(place.path(), crate::perm::masked(mode))?;
        Ok(0)
    });
    errno::status(made)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn mkfifo(name: *const c_char, mode: u16) -> c_int {
    unsafe { mkfifoat(crate::fcntl::AT_FDCWD, name, mode) }
}

fn make_file(dirfd: c_int, name: *const c_char, mode: u16) -> Result<c_int, Errno> {
    use crate::fcntl::{O_CREAT, O_EXCL, O_WRONLY, open_at};
    let fd = open_at(dirfd, name, O_CREAT | O_EXCL | O_WRONLY, mode.into())?;
    Ok(close(fd))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn mknodat(dirfd: c_int, name: *const c_char, mode: u16, _device: u64) -> c_int {
    use crate::stat::{S_IFIFO, S_IFMT, S_IFREG};
    let permissions = mode & !S_IFMT;
    match mode & S_IFMT {
        S_IFIFO => unsafe { mkfifoat(dirfd, name, permissions) },
        S_IFREG | 0 => errno::status(make_file(dirfd, name, permissions)),
        _ => errno::status(Err(Errno(EPERM))),
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn mknod(name: *const c_char, mode: u16, device: u64) -> c_int {
    unsafe { mknodat(crate::fcntl::AT_FDCWD, name, mode, device) }
}

pub const AT_REMOVEDIR: c_int = 0x800;

pub fn remove_at(dirfd: c_int, name: *const c_char, flags: c_int) -> Result<c_int, Errno> {
    let directory = match flags {
        0 => false,
        AT_REMOVEDIR => true,
        _ => return Err(Errno(EINVAL)),
    };
    let place = Place::at(dirfd, name)?;
    place.directory().remove(place.path(), directory)?;
    Ok(0)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn unlinkat(dirfd: c_int, name: *const c_char, flags: c_int) -> c_int {
    errno::status(remove_at(dirfd, name, flags))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn unlink(name: *const c_char) -> c_int {
    errno::status(remove_at(crate::fcntl::AT_FDCWD, name, 0))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rmdir(name: *const c_char) -> c_int {
    errno::status(remove_at(crate::fcntl::AT_FDCWD, name, AT_REMOVEDIR))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rename(from: *const c_char, to: *const c_char) -> c_int {
    unsafe { renameat(crate::fcntl::AT_FDCWD, from, crate::fcntl::AT_FDCWD, to) }
}

pub const RENAME_NOREPLACE: c_uint = 1;

fn move_entry(
    from_dir: c_int,
    from: *const c_char,
    to_dir: c_int,
    to: *const c_char,
    flags: c_uint,
) -> Result<c_int, Errno> {
    let (from, to) = (Place::at(from_dir, from)?, Place::at(to_dir, to)?);
    match flags {
        0 => from.directory().rename(from.path(), Cap::Slot(to.slot()), to.path())?,
        RENAME_NOREPLACE => from
            .directory()
            .rename_new(from.path(), Cap::Slot(to.slot()), to.path())?,
        _ => return Err(Errno(EINVAL)),
    }
    Ok(0)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn renameat(from_dir: c_int, from: *const c_char, to_dir: c_int, to: *const c_char) -> c_int {
    unsafe { renameat2(from_dir, from, to_dir, to, 0) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn renameat2(
    from_dir: c_int,
    from: *const c_char,
    to_dir: c_int,
    to: *const c_char,
    flags: c_uint,
) -> c_int {
    errno::status(move_entry(from_dir, from, to_dir, to, flags))
}

pub const AT_SYMLINK_FOLLOW: c_int = 0x400;

#[unsafe(no_mangle)]
pub unsafe extern "C" fn linkat(
    from_dir: c_int,
    from: *const c_char,
    to_dir: c_int,
    to: *const c_char,
    flags: c_int,
) -> c_int {
    if flags & !AT_SYMLINK_FOLLOW != 0 {
        return errno::status(Err(Errno(EINVAL)));
    }
    let linked = Place::at(from_dir, from).and_then(|from| {
        let to = Place::at(to_dir, to)?;
        let source = from.directory();
        match flags {
            0 => source.link(from.path(), Cap::Slot(to.slot()), to.path()),
            _ => source.link_resolved(from.path(), Cap::Slot(to.slot()), to.path()),
        }
        .map(|()| 0)
        .map_err(Errno::from)
    });
    errno::status(linked)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn link(from: *const c_char, to: *const c_char) -> c_int {
    unsafe {
        linkat(
            crate::fcntl::AT_FDCWD,
            from,
            crate::fcntl::AT_FDCWD,
            to,
            AT_SYMLINK_FOLLOW,
        )
    }
}

fn process_id(parent: bool) -> c_int {
    let service = state::lock().and_then(|mut s| s.processes().map(|p| p.service));
    let Ok(service) = service else { return 0 };
    let client = state::proc_client(service);
    let id = if parent { client.getppid() } else { client.getpid() };
    id.map_or(0, |pid| pid as c_int)
}

static OWN_PID: AtomicI32 = AtomicI32::new(0);

pub(crate) fn forget_own_pid() {
    OWN_PID.store(0, Ordering::Relaxed);
}

#[unsafe(no_mangle)]
pub extern "C" fn getpid() -> c_int {
    match OWN_PID.load(Ordering::Relaxed) {
        0 => {
            let pid = process_id(false);
            OWN_PID.store(pid, Ordering::Relaxed);
            pid
        }
        pid => pid,
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn getppid() -> c_int {
    process_id(true)
}

#[unsafe(no_mangle)]
pub extern "C" fn _exit(status: c_int) -> ! {
    crate::sysv::settle_own();
    hxrt::exit(status)
}

fn resize(file: hxrt::sys::abi::CPtr, length: i64) -> Result<c_int, Errno> {
    let length = u64::try_from(length).map_err(|_| Errno(EINVAL))?;
    match state::file(file).truncate(length) {
        Ok(()) => Ok(0),
        Err(vfs::Error::NoAccess) => Err(Errno(EINVAL)),
        Err(e) => Err(e.into()),
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn ftruncate(fd: c_int, length: i64) -> c_int {
    errno::status(
        state::lock()
            .and_then(|s| s.fd(fd))
            .and_then(|d| resize(d.file, length)),
    )
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn truncate(name: *const c_char, length: i64) -> c_int {
    let resized = crate::fcntl::open_at(crate::fcntl::AT_FDCWD, name, O_WRONLY | O_CLOEXEC, 0).and_then(|fd| {
        let file = state::lock()?.fd(fd)?.file;
        let done = resize(file, length);
        let _ = close(fd);
        done
    });
    errno::status(resized)
}
