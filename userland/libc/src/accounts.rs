use alloc::ffi::CString;
use alloc::vec::Vec;
use core::ffi::{CStr, c_char, c_int};
use core::ptr;

use crate::cred::{Gid, Uid, replace_groups};
use crate::errno::{self, EINVAL, ENOENT, ERANGE, Errno};
use crate::fcntl::{AT_FDCWD, O_CLOEXEC, O_NONBLOCK, O_RDONLY, open_at};
use crate::path::c_bytes;
use crate::spin::Spin;
use crate::stdio::File;
use crate::unistd::{close, read_into};
use alloc::string::ToString;

const PASSWD_FILE: &CStr = c"/etc/passwd";
const MASTER_FILE: &CStr = c"/etc/master.passwd";
const MASTER_FIELDS: usize = 10;
const GROUP_FILE: &CStr = c"/etc/group";
const READ_CHUNK: usize = 1024;
const STATIC_BYTES: usize = 1024;
const PASSWD_FIELDS: usize = 7;
const GROUP_FIELDS: usize = 4;
const MEMBER_SEPARATOR: u8 = b',';
const ALL_FIELDS: c_int = 0x3ff;

#[repr(C)]
pub struct Passwd {
    pub pw_name: *mut c_char,
    pub pw_passwd: *mut c_char,
    pub pw_uid: Uid,
    pub pw_gid: Gid,
    pub pw_change: i64,
    pub pw_class: *mut c_char,
    pub pw_gecos: *mut c_char,
    pub pw_dir: *mut c_char,
    pub pw_shell: *mut c_char,
    pub pw_expire: i64,
    pub pw_fields: c_int,
}

#[repr(C)]
pub struct Group {
    pub gr_name: *mut c_char,
    pub gr_passwd: *mut c_char,
    pub gr_gid: Gid,
    pub gr_mem: *mut *mut c_char,
}

struct User<'a> {
    name: &'a [u8],
    password: &'a [u8],
    uid: Uid,
    gid: Gid,
    class: &'a [u8],
    change: i64,
    expire: i64,
    gecos: &'a [u8],
    home: &'a [u8],
    shell: &'a [u8],
}

struct GroupEntry<'a> {
    name: &'a [u8],
    password: &'a [u8],
    gid: Gid,
    members: Vec<&'a [u8]>,
}

pub(crate) fn read_file(path: &CStr) -> Result<Vec<u8>, Errno> {
    let fd = open_at(AT_FDCWD, path.as_ptr(), O_RDONLY | O_CLOEXEC, 0)?;
    let mut data = Vec::new();
    let mut chunk = [0u8; READ_CHUNK];
    let read = loop {
        match read_into(fd, chunk.as_mut_ptr().cast(), chunk.len()) {
            Ok(0) => break Ok(data),
            Ok(n) => data.extend_from_slice(&chunk[..n as usize]),
            Err(e) => break Err(e),
        }
    };
    close(fd);
    read
}

pub(crate) fn read_regular(path: &CStr, limit: usize) -> Option<Vec<u8>> {
    let fd = open_at(AT_FDCWD, path.as_ptr(), O_RDONLY | O_CLOEXEC | O_NONBLOCK, 0).ok()?;
    let fits = crate::stat::of_fd(fd).is_ok_and(|status| {
        status.kind == hxproto::vfs::KIND_FILE && usize::try_from(status.size).is_ok_and(|size| size <= limit)
    });
    let mut data = Vec::new();
    let mut chunk = [0u8; READ_CHUNK];
    let whole = fits
        && loop {
            match read_into(fd, chunk.as_mut_ptr().cast(), chunk.len()) {
                Ok(0) => break true,
                Ok(n) if data.len() + n as usize <= limit => data.extend_from_slice(&chunk[..n as usize]),
                _ => break false,
            }
        };
    close(fd);
    whole.then_some(data)
}

fn records(text: &[u8], fields: usize) -> impl Iterator<Item = Vec<&[u8]>> {
    text.split(|&b| b == b'\n')
        .filter(|line| !line.is_empty() && line[0] != b'#')
        .map(|line| line.split(|&b| b == b':').collect::<Vec<_>>())
        .filter(move |parts| parts.len() == fields)
}

fn number(field: &[u8]) -> Option<u32> {
    core::str::from_utf8(field).ok()?.parse().ok()
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Accounts {
    Master,
    Public,
}

fn seconds(field: &[u8]) -> Option<i64> {
    match field.is_empty() {
        true => Some(0),
        false => core::str::from_utf8(field).ok()?.parse().ok(),
    }
}

fn users(text: &[u8], kind: Accounts) -> impl Iterator<Item = User<'_>> {
    let fields = match kind {
        Accounts::Master => MASTER_FIELDS,
        Accounts::Public => PASSWD_FIELDS,
    };
    records(text, fields).filter_map(move |f| {
        let (class, change, expire, rest) = match kind {
            Accounts::Master => (f[4], seconds(f[5])?, seconds(f[6])?, &f[7..]),
            Accounts::Public => (&b""[..], 0, 0, &f[4..]),
        };
        Some(User {
            name: f[0],
            password: f[1],
            uid: number(f[2])?,
            gid: number(f[3])?,
            class,
            change,
            expire,
            gecos: rest[0],
            home: rest[1],
            shell: rest[2],
        })
    })
}

fn accounts() -> Result<(Vec<u8>, Accounts), Errno> {
    match read_file(MASTER_FILE) {
        Ok(text) => Ok((text, Accounts::Master)),
        Err(_) => read_file(PASSWD_FILE).map(|text| (text, Accounts::Public)),
    }
}

fn groups(text: &[u8]) -> impl Iterator<Item = GroupEntry<'_>> {
    records(text, GROUP_FIELDS).filter_map(|f| {
        Some(GroupEntry {
            name: f[0],
            password: f[1],
            gid: number(f[2])?,
            members: f[3]
                .split(|&b| b == MEMBER_SEPARATOR)
                .filter(|m| !m.is_empty())
                .collect(),
        })
    })
}

pub(crate) struct Packer {
    pub(crate) at: *mut c_char,
    pub(crate) left: usize,
}

impl Packer {
    pub(crate) fn text(&mut self, bytes: &[u8]) -> Result<*mut c_char, Errno> {
        let needed = bytes.len() + 1;
        if needed > self.left {
            return Err(Errno(ERANGE));
        }
        let start = self.at;
        unsafe {
            ptr::copy_nonoverlapping(bytes.as_ptr(), start.cast(), bytes.len());
            start.add(bytes.len()).write(0);
            self.at = start.add(needed);
        }
        self.left -= needed;
        Ok(start)
    }

    pub(crate) fn pointers(&mut self, count: usize) -> Result<*mut *mut c_char, Errno> {
        let align = align_of::<*mut c_char>();
        let skip = self.at.align_offset(align);
        let needed = skip + (count + 1) * size_of::<*mut c_char>();
        if needed > self.left {
            return Err(Errno(ERANGE));
        }
        let start = unsafe { self.at.add(skip) }.cast::<*mut c_char>();
        self.at = unsafe { self.at.add(needed) };
        self.left -= needed;
        Ok(start)
    }
}

fn fill_user(user: &User, out: &mut Passwd, packer: &mut Packer) -> Result<(), Errno> {
    *out = Passwd {
        pw_name: packer.text(user.name)?,
        pw_passwd: packer.text(user.password)?,
        pw_uid: user.uid,
        pw_gid: user.gid,
        pw_change: user.change,
        pw_class: packer.text(user.class)?,
        pw_gecos: packer.text(user.gecos)?,
        pw_dir: packer.text(user.home)?,
        pw_shell: packer.text(user.shell)?,
        pw_expire: user.expire,
        pw_fields: ALL_FIELDS,
    };
    Ok(())
}

fn fill_group(group: &GroupEntry, out: &mut Group, packer: &mut Packer) -> Result<(), Errno> {
    let list = packer.pointers(group.members.len())?;
    for (i, member) in group.members.iter().enumerate() {
        let text = packer.text(member)?;
        unsafe { list.add(i).write(text) };
    }
    unsafe { list.add(group.members.len()).write(ptr::null_mut()) };
    *out = Group {
        gr_name: packer.text(group.name)?,
        gr_passwd: packer.text(group.password)?,
        gr_gid: group.gid,
        gr_mem: list,
    };
    Ok(())
}

enum Key<'a> {
    Name(&'a [u8]),
    Id(u32),
    Index(usize),
}

fn find_user<'a>(text: &'a [u8], kind: Accounts, key: &Key) -> Option<User<'a>> {
    match *key {
        Key::Name(name) => users(text, kind).find(|u| u.name == name),
        Key::Id(uid) => users(text, kind).find(|u| u.uid == uid),
        Key::Index(i) => users(text, kind).nth(i),
    }
}

fn find_group<'a>(text: &'a [u8], key: &Key) -> Option<GroupEntry<'a>> {
    match *key {
        Key::Name(name) => groups(text).find(|g| g.name == name),
        Key::Id(gid) => groups(text).find(|g| g.gid == gid),
        Key::Index(i) => groups(text).nth(i),
    }
}

fn lookup_user(key: &Key, out: &mut Passwd, buf: *mut c_char, size: usize) -> Result<bool, Errno> {
    let (text, kind) = accounts()?;
    let Some(user) = find_user(&text, kind, key) else {
        return Ok(false);
    };
    fill_user(&user, out, &mut Packer { at: buf, left: size }).map(|()| true)
}

fn lookup_group(key: &Key, out: &mut Group, buf: *mut c_char, size: usize) -> Result<bool, Errno> {
    let text = read_file(GROUP_FILE)?;
    let Some(group) = find_group(&text, key) else {
        return Ok(false);
    };
    fill_group(&group, out, &mut Packer { at: buf, left: size }).map(|()| true)
}

struct Shared<T> {
    entry: T,
    bytes: [u8; STATIC_BYTES],
    cursor: usize,
}

unsafe impl<T> Send for Shared<T> {}

static USER: Spin<Shared<Passwd>> = Spin::new(Shared {
    entry: Passwd {
        pw_name: ptr::null_mut(),
        pw_passwd: ptr::null_mut(),
        pw_uid: 0,
        pw_gid: 0,
        pw_change: 0,
        pw_class: ptr::null_mut(),
        pw_gecos: ptr::null_mut(),
        pw_dir: ptr::null_mut(),
        pw_shell: ptr::null_mut(),
        pw_expire: 0,
        pw_fields: 0,
    },
    bytes: [0; STATIC_BYTES],
    cursor: 0,
});

static GROUP: Spin<Shared<Group>> = Spin::new(Shared {
    entry: Group {
        gr_name: ptr::null_mut(),
        gr_passwd: ptr::null_mut(),
        gr_gid: 0,
        gr_mem: ptr::null_mut(),
    },
    bytes: [0; STATIC_BYTES],
    cursor: 0,
});

fn shared_user(key: Key) -> *mut Passwd {
    USER.with(
        |s| match lookup_user(&key, &mut s.entry, s.bytes.as_mut_ptr().cast(), STATIC_BYTES) {
            Ok(true) => &raw mut s.entry,
            Ok(false) => ptr::null_mut(),
            Err(e) => {
                errno::set(e);
                ptr::null_mut()
            }
        },
    )
}

fn shared_group(key: Key) -> *mut Group {
    GROUP.with(
        |s| match lookup_group(&key, &mut s.entry, s.bytes.as_mut_ptr().cast(), STATIC_BYTES) {
            Ok(true) => &raw mut s.entry,
            Ok(false) => ptr::null_mut(),
            Err(e) => {
                errno::set(e);
                ptr::null_mut()
            }
        },
    )
}

fn name_key<'a>(name: *const c_char) -> Option<Key<'a>> {
    c_bytes(name).ok().map(Key::Name)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn getpwnam(name: *const c_char) -> *mut Passwd {
    name_key(name).map_or(ptr::null_mut(), shared_user)
}

#[unsafe(no_mangle)]
pub extern "C" fn getpwuid(uid: Uid) -> *mut Passwd {
    shared_user(Key::Id(uid))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn getgrnam(name: *const c_char) -> *mut Group {
    name_key(name).map_or(ptr::null_mut(), shared_group)
}

#[unsafe(no_mangle)]
pub extern "C" fn getgrgid(gid: Gid) -> *mut Group {
    shared_group(Key::Id(gid))
}

pub(crate) fn reentrant<T>(found: Result<bool, Errno>, out: *mut T, result: *mut *mut T) -> c_int {
    let (value, code) = match found {
        Ok(true) => (out, 0),
        Ok(false) => (ptr::null_mut(), 0),
        Err(Errno(e)) => (ptr::null_mut(), e),
    };
    if !result.is_null() {
        unsafe { result.write(value) };
    }
    code
}

pub(crate) fn checked<'a, T>(out: *mut T, buf: *mut c_char) -> Result<&'a mut T, Errno> {
    match buf.is_null() {
        true => Err(Errno(EINVAL)),
        false => unsafe { out.as_mut() }.ok_or(Errno(EINVAL)),
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn getpwnam_r(
    name: *const c_char,
    out: *mut Passwd,
    buf: *mut c_char,
    size: usize,
    result: *mut *mut Passwd,
) -> c_int {
    let found = name_key(name)
        .ok_or(Errno(EINVAL))
        .and_then(|key| lookup_user(&key, checked(out, buf)?, buf, size));
    reentrant(found, out, result)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn getpwuid_r(
    uid: Uid,
    out: *mut Passwd,
    buf: *mut c_char,
    size: usize,
    result: *mut *mut Passwd,
) -> c_int {
    let found = checked(out, buf).and_then(|o| lookup_user(&Key::Id(uid), o, buf, size));
    reentrant(found, out, result)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn getgrnam_r(
    name: *const c_char,
    out: *mut Group,
    buf: *mut c_char,
    size: usize,
    result: *mut *mut Group,
) -> c_int {
    let found = name_key(name)
        .ok_or(Errno(EINVAL))
        .and_then(|key| lookup_group(&key, checked(out, buf)?, buf, size));
    reentrant(found, out, result)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn getgrgid_r(
    gid: Gid,
    out: *mut Group,
    buf: *mut c_char,
    size: usize,
    result: *mut *mut Group,
) -> c_int {
    let found = checked(out, buf).and_then(|o| lookup_group(&Key::Id(gid), o, buf, size));
    reentrant(found, out, result)
}

#[unsafe(no_mangle)]
pub extern "C" fn setpwent() {
    USER.with(|s| s.cursor = 0);
}

#[unsafe(no_mangle)]
pub extern "C" fn endpwent() {
    setpwent();
}

#[unsafe(no_mangle)]
pub extern "C" fn getpwent() -> *mut Passwd {
    let index = USER.with(|s| {
        s.cursor += 1;
        s.cursor - 1
    });
    shared_user(Key::Index(index))
}

fn advance(cursor: &mut usize, look: impl FnOnce(&Key) -> Result<bool, Errno>) -> Result<bool, Errno> {
    if !look(&Key::Index(*cursor))? {
        return Err(Errno(ENOENT));
    }
    *cursor += 1;
    Ok(true)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn getpwent_r(
    out: *mut Passwd,
    buf: *mut c_char,
    size: usize,
    result: *mut *mut Passwd,
) -> c_int {
    let found =
        checked(out, buf).and_then(|o| USER.with(|s| advance(&mut s.cursor, |key| lookup_user(key, o, buf, size))));
    reentrant(found, out, result)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn getgrent_r(out: *mut Group, buf: *mut c_char, size: usize, result: *mut *mut Group) -> c_int {
    let found =
        checked(out, buf).and_then(|o| GROUP.with(|s| advance(&mut s.cursor, |key| lookup_group(key, o, buf, size))));
    reentrant(found, out, result)
}

#[unsafe(no_mangle)]
pub extern "C" fn setgrent() {
    GROUP.with(|s| s.cursor = 0);
}

#[unsafe(no_mangle)]
pub extern "C" fn endgrent() {
    setgrent();
}

#[unsafe(no_mangle)]
pub extern "C" fn getgrent() -> *mut Group {
    let index = GROUP.with(|s| {
        s.cursor += 1;
        s.cursor - 1
    });
    shared_group(Key::Index(index))
}

fn group_list(user: &[u8], base: Gid) -> Result<Vec<Gid>, Errno> {
    let text = read_file(GROUP_FILE)?;
    let mut list = Vec::from([base]);
    for g in groups(&text).filter(|g| g.members.contains(&user)) {
        if !list.contains(&g.gid) {
            list.push(g.gid);
        }
    }
    Ok(list)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn getgrouplist(user: *const c_char, base: Gid, out: *mut Gid, count: *mut c_int) -> c_int {
    let Ok(listed) = c_bytes(user).and_then(|u| group_list(u, base)) else {
        return -1;
    };
    let room = unsafe { count.read() }.max(0) as usize;
    let copied = listed.len().min(room);
    unsafe {
        ptr::copy_nonoverlapping(listed.as_ptr(), out, copied);
        count.write(listed.len() as c_int);
    }
    if copied < listed.len() { -1 } else { 0 }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn initgroups(user: *const c_char, base: Gid) -> c_int {
    let set = c_bytes(user)
        .and_then(|u| group_list(u, base))
        .and_then(|list| replace_groups(&list));
    errno::status(set.map(|()| 0))
}

type Remembered = Spin<Vec<(u32, Option<CString>)>>;

static USER_NAMES: Remembered = Spin::new(Vec::new());
static GROUP_NAMES: Remembered = Spin::new(Vec::new());

fn remembered(names: &Remembered, id: u32, plain: c_int, find: impl Fn(u32) -> Option<CString>) -> *const c_char {
    let known = |list: &Vec<(u32, Option<CString>)>| {
        let (_, name) = list.iter().find(|(known, _)| *known == id)?;
        Some(name.as_ref().map(|n| n.as_ptr()))
    };
    let name = names.with(|list| known(list)).unwrap_or_else(|| {
        let found = find(id);
        names.with(|list| {
            known(list).unwrap_or_else(|| {
                list.push((id, found));
                known(list).flatten()
            })
        })
    });
    match (name, plain) {
        (Some(name), _) => name,
        (None, 0) => number_text(id),
        (None, _) => ptr::null(),
    }
}

#[thread_local]
static mut NUMBER: [c_char; 12] = [0; 12];

fn number_text(id: u32) -> *const c_char {
    let text = alloc::format!("{id}");
    let out = (&raw mut NUMBER).cast::<c_char>();
    unsafe {
        ptr::copy_nonoverlapping(text.as_ptr().cast(), out, text.len());
        out.add(text.len()).write(0);
    }
    out
}

#[unsafe(no_mangle)]
pub extern "C" fn user_from_uid(uid: Uid, no_number: c_int) -> *const c_char {
    remembered(&USER_NAMES, uid, no_number, |uid| {
        let (text, kind) = accounts().ok()?;
        CString::new(find_user(&text, kind, &Key::Id(uid))?.name).ok()
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn group_from_gid(gid: Gid, no_number: c_int) -> *const c_char {
    remembered(&GROUP_NAMES, gid, no_number, |gid| {
        let text = read_file(GROUP_FILE).ok()?;
        CString::new(find_group(&text, &Key::Id(gid))?.name).ok()
    })
}

fn found_id(name: *const c_char, out: *mut u32, find: impl FnOnce(&Key) -> Option<u32>) -> c_int {
    match name_key(name).as_ref().and_then(find) {
        Some(id) => {
            unsafe { out.write(id) };
            0
        }
        None => -1,
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn uid_from_user(name: *const c_char, out: *mut Uid) -> c_int {
    found_id(name, out, |key| {
        let (text, kind) = accounts().ok()?;
        Some(find_user(&text, kind, key)?.uid)
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn gid_from_group(name: *const c_char, out: *mut Gid) -> c_int {
    found_id(name, out, |key| {
        Some(find_group(&read_file(GROUP_FILE).ok()?, key)?.gid)
    })
}

const SHELLS_FILE: &CStr = c"/etc/shells";
const STANDARD_SHELLS: &[u8] = b"/bin/sh";

struct Shells {
    list: Option<Vec<CString>>,
    next: usize,
}

static SHELLS: Spin<Shells> = Spin::new(Shells { list: None, next: 0 });

fn read_shells() -> Vec<CString> {
    let text = read_file(SHELLS_FILE).unwrap_or_else(|_| STANDARD_SHELLS.to_vec());
    text.split(|&b| b == b'\n')
        .map(|line| line.split(|&b| b == b'#').next().unwrap_or_default().trim_ascii())
        .filter(|line| line.starts_with(b"/"))
        .filter_map(|line| CString::new(line).ok())
        .collect()
}

#[unsafe(no_mangle)]
pub extern "C" fn getusershell() -> *mut c_char {
    let unread = SHELLS.with(|s| s.list.is_none());
    let read = unread.then(read_shells);
    SHELLS.with(|s| {
        if s.list.is_none() {
            s.list = read;
        }
        let shell = s.list.as_ref().and_then(|list| list.get(s.next));
        s.next += usize::from(shell.is_some());
        shell.map_or(ptr::null_mut(), |shell| shell.as_ptr().cast_mut())
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn setusershell() {
    SHELLS.with(|s| s.next = 0);
}

#[unsafe(no_mangle)]
pub extern "C" fn endusershell() {
    let list = SHELLS.with(|s| {
        s.next = 0;
        s.list.take()
    });
    drop(list);
}

pub(crate) fn is_quiet() -> bool {
    USER.is_free() && GROUP.is_free()
}

fn next_line(stream: *mut File) -> Option<Vec<u8>> {
    let mut line = ptr::null_mut();
    let mut room = 0;
    let got = unsafe { crate::stdio::getline(&raw mut line, &raw mut room, stream) };
    let text = usize::try_from(got)
        .ok()
        .map(|got| unsafe { core::slice::from_raw_parts(line.cast::<u8>(), got) }.to_vec());
    unsafe { crate::malloc::free(line.cast()) };
    text
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn fgetpwent(stream: *mut File) -> *mut Passwd {
    while let Some(line) = next_line(stream) {
        let user = users(&line, Accounts::Master)
            .next()
            .or_else(|| users(&line, Accounts::Public).next());
        if let Some(user) = user {
            return USER.with(|shared| {
                let mut packer = Packer {
                    at: shared.bytes.as_mut_ptr().cast(),
                    left: STATIC_BYTES,
                };
                match fill_user(&user, &mut shared.entry, &mut packer) {
                    Ok(()) => &raw mut shared.entry,
                    Err(e) => {
                        errno::set(e);
                        ptr::null_mut()
                    }
                }
            });
        }
    }
    ptr::null_mut()
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn fgetgrent(stream: *mut File) -> *mut Group {
    while let Some(line) = next_line(stream) {
        if let Some(group) = groups(&line).next() {
            return GROUP.with(|shared| {
                let mut packer = Packer {
                    at: shared.bytes.as_mut_ptr().cast(),
                    left: STATIC_BYTES,
                };
                match fill_group(&group, &mut shared.entry, &mut packer) {
                    Ok(()) => &raw mut shared.entry,
                    Err(e) => {
                        errno::set(e);
                        ptr::null_mut()
                    }
                }
            });
        }
    }
    ptr::null_mut()
}

fn field_text<'a>(text: *const c_char) -> Result<&'a [u8], Errno> {
    let text = match text.is_null() {
        true => &[],
        false => unsafe { CStr::from_ptr(text) }.to_bytes(),
    };
    match text.iter().any(|b| matches!(b, b':' | b'\n')) {
        true => Err(Errno(EINVAL)),
        false => Ok(text),
    }
}

fn write_record(stream: *mut File, parts: &[&[u8]]) -> Result<(), Errno> {
    let mut line = parts.join(&b':');
    line.push(b'\n');
    match unsafe { crate::stdio::fwrite(line.as_ptr().cast(), 1, line.len(), stream) } == line.len() {
        true => Ok(()),
        false => Err(Errno(errno::get())),
    }
}

fn put_user(user: &Passwd, stream: *mut File) -> Result<(), Errno> {
    let (uid, gid) = (user.pw_uid.to_string(), user.pw_gid.to_string());
    write_record(
        stream,
        &[
            field_text(user.pw_name)?,
            field_text(user.pw_passwd)?,
            uid.as_bytes(),
            gid.as_bytes(),
            field_text(user.pw_gecos)?,
            field_text(user.pw_dir)?,
            field_text(user.pw_shell)?,
        ],
    )
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn putpwent(user: *const Passwd, stream: *mut File) -> c_int {
    let put = unsafe { user.as_ref() }.ok_or(Errno(EINVAL));
    errno::status(put.and_then(|user| put_user(user, stream)).map(|()| 0))
}

fn put_group(group: &Group, stream: *mut File) -> Result<(), Errno> {
    let mut members = Vec::new();
    let mut at = group.gr_mem;
    while !at.is_null()
        && let member = unsafe { at.read() }
        && !member.is_null()
    {
        members.push(field_text(member)?);
        at = unsafe { at.add(1) };
    }
    let gid = group.gr_gid.to_string();
    let members = members.join(&MEMBER_SEPARATOR);
    write_record(
        stream,
        &[
            field_text(group.gr_name)?,
            field_text(group.gr_passwd)?,
            gid.as_bytes(),
            &members,
        ],
    )
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn putgrent(group: *const Group, stream: *mut File) -> c_int {
    let put = unsafe { group.as_ref() }.ok_or(Errno(EINVAL));
    errno::status(put.and_then(|group| put_group(group, stream)).map(|()| 0))
}
