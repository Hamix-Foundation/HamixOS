use core::ffi::{c_char, c_int};

use hxproto::pledge::Promises;
use hxproto::vfs::{self, DIRECTORY, SEARCH, UNVEIL_CREATE, UNVEIL_EXECUTE, UNVEIL_READ, UNVEIL_WRITE};

use crate::errno::{self, EINVAL, ENOENT, Errno};
use crate::path::{Place, c_bytes};
use crate::state;

fn change_root(name: *const c_char) -> Result<(), Errno> {
    let cwd = state::lock()?.files()?.cwd;
    let place = Place::named(cwd, name)?;
    let opened = place.directory().open(place.path(), SEARCH | DIRECTORY, 0)?;
    let root = vfs::handle(opened).map_err(Errno::from)?;
    if let Err(e) = root.change_root() {
        let _ = root.release();
        return Err(e.into());
    }
    let previous = {
        let mut s = state::lock()?;
        let files = s.files()?;
        files.cwd_path = None;
        core::mem::replace(&mut files.root, root.endpoint().0)
    };
    state::release(previous);
    Ok(())
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn chroot(name: *const c_char) -> c_int {
    errno::status(change_root(name).map(|()| 0))
}

fn permissions(text: *const c_char) -> Result<u8, Errno> {
    c_bytes(text)?.iter().try_fold(0, |permits, letter| {
        let permit = match letter {
            b'r' => UNVEIL_READ,
            b'w' => UNVEIL_WRITE,
            b'x' => UNVEIL_EXECUTE,
            b'c' => UNVEIL_CREATE,
            _ => return Err(Errno(EINVAL)),
        };
        Ok(permits | permit)
    })
}

fn open_up(name: *const c_char, permits: *const c_char) -> Result<(), Errno> {
    if name.is_null() && permits.is_null() {
        let root = state::lock()?.files()?.root;
        return state::file(root).seal_view().map_err(Errno::from);
    }
    let permits = permissions(permits)?;
    if c_bytes(name)?.is_empty() {
        return Err(Errno(ENOENT));
    }
    let cwd = state::lock()?.files()?.cwd;
    let place = Place::named(cwd, name)?;
    place.directory().unveil(place.path(), permits).map_err(Errno::from)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn unveil(name: *const c_char, permits: *const c_char) -> c_int {
    errno::status(open_up(name, permits).map(|()| 0))
}

const PROMISES: &[(&[u8], Promises)] = &[
    (b"stdio", Promises::STDIO),
    (b"rpath", Promises::READ_PATH),
    (b"wpath", Promises::WRITE_PATH),
    (b"cpath", Promises::CREATE_PATH),
    (b"dpath", Promises::SPECIAL_PATH),
    (b"fattr", Promises::FILE_ATTRIBUTES),
    (b"chown", Promises::CHANGE_OWNER),
    (b"flock", Promises::FILE_LOCK),
    (b"unix", Promises::LOCAL_SOCKETS),
    (b"inet", Promises::INTERNET),
    (b"dns", Promises::NAMES),
    (b"tty", Promises::TERMINAL),
    (b"proc", Promises::PROCESSES),
    (b"exec", Promises::PROGRAMS),
    (b"id", Promises::IDENTITY),
    (b"getpw", Promises::ACCOUNTS),
    (b"settime", Promises::SET_TIME),
    (b"ps", Promises::LIST_PROCESSES),
    (b"vminfo", Promises::STATISTICS),
    (b"unveil", Promises::UNVEIL),
    (b"sendfd", Promises::SEND_FILES),
    (b"recvfd", Promises::RECEIVE_FILES),
    (b"audio", Promises::SOUND),
    (b"disklabel", Promises::DISKS),
    (b"error", Promises::NONE),
    (b"prot_exec", Promises::NONE),
];

fn promises(text: *const c_char) -> Result<Option<Promises>, Errno> {
    if text.is_null() {
        return Ok(None);
    }
    let words = c_bytes(text)?.split(|&b| b == b' ').filter(|word| !word.is_empty());
    words
        .map(|word| {
            let known = PROMISES.iter().find(|(name, _)| *name == word);
            known.map(|&(_, promise)| promise).ok_or(Errno(EINVAL))
        })
        .try_fold(Promises::NONE, |all, promise| promise.map(|p| all.or(p)))
        .map(Some)
}

fn give_up(own: *const c_char, programs: *const c_char) -> Result<(), Errno> {
    let (own, programs) = (promises(own)?, promises(programs)?);
    let bits = |promises: Option<Promises>| promises.map(Promises::bits);
    crate::job::processes()?.pledge(bits(own), bits(programs))?;
    if own.is_some_and(|own| !own.meets(Promises::INTERNET.or(Promises::NAMES))) {
        crate::net::forget_service();
    }
    Ok(())
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pledge(own: *const c_char, programs: *const c_char) -> c_int {
    errno::status(give_up(own, programs).map(|()| 0))
}
