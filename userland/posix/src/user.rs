use std::ffi::{CStr, c_char};

use crate::{Errno, Result, c_string, check, ffi};

#[derive(Clone, Debug)]
pub struct User {
    pub name: String,
    pub password: String,
    pub uid: u32,
    pub gid: u32,
    pub home: String,
    pub shell: String,
    pub gecos: String,
    pub change: i64,
    pub expire: i64,
}

#[derive(Clone, Debug)]
pub struct Group {
    pub name: String,
    pub gid: u32,
    pub members: Vec<String>,
}

fn text(p: *const c_char) -> String {
    match p.is_null() {
        true => String::new(),
        false => unsafe { CStr::from_ptr(p) }.to_string_lossy().into_owned(),
    }
}

fn user(p: *mut ffi::Passwd) -> Option<User> {
    let p = unsafe { p.as_ref()? };
    Some(User {
        name: text(p.name),
        password: text(p.passwd),
        uid: p.uid,
        gid: p.gid,
        home: text(p.dir),
        shell: text(p.shell),
        gecos: text(p.gecos),
        change: p.change,
        expire: p.expire,
    })
}

fn group(p: *mut ffi::Group) -> Option<Group> {
    let g = unsafe { p.as_ref()? };
    let mut members = Vec::new();
    let mut at = g.members;
    while !at.is_null() && !unsafe { *at }.is_null() {
        members.push(text(unsafe { *at }));
        at = unsafe { at.add(1) };
    }
    Some(Group {
        name: text(g.name),
        gid: g.gid,
        members,
    })
}

pub fn by_uid(uid: u32) -> Option<User> {
    user(unsafe { ffi::getpwuid(uid) })
}

pub fn by_name(name: &str) -> Option<User> {
    let name = c_string(name).ok()?;
    user(unsafe { ffi::getpwnam(name.as_ptr()) })
}

pub fn all() -> Vec<User> {
    let mut out = Vec::new();
    unsafe { ffi::setpwent() };
    while let Some(u) = user(unsafe { ffi::getpwent() }) {
        out.push(u);
    }
    unsafe { ffi::endpwent() };
    out
}

pub fn group_by_gid(gid: u32) -> Option<Group> {
    group(unsafe { ffi::getgrgid(gid) })
}

pub fn group_by_name(name: &str) -> Option<Group> {
    let name = c_string(name).ok()?;
    group(unsafe { ffi::getgrnam(name.as_ptr()) })
}

pub fn uid() -> u32 {
    unsafe { ffi::getuid() }
}

pub fn euid() -> u32 {
    unsafe { ffi::geteuid() }
}

pub fn gid() -> u32 {
    unsafe { ffi::getgid() }
}

pub fn egid() -> u32 {
    unsafe { ffi::getegid() }
}

pub fn groups() -> Vec<u32> {
    let count = unsafe { ffi::getgroups(0, std::ptr::null_mut()) };
    let mut list = vec![0u32; usize::try_from(count).unwrap_or(0)];
    let got = unsafe { ffi::getgroups(count, list.as_mut_ptr()) };
    list.truncate(usize::try_from(got).unwrap_or(0));
    list
}

pub fn become_user(u: &User) -> Result<()> {
    let name = c_string(&u.name)?;
    check(unsafe { ffi::initgroups(name.as_ptr(), u.gid) })?;
    check(unsafe { ffi::setgid(u.gid) })?;
    check(unsafe { ffi::setuid(u.uid) })?;
    match euid() == u.uid && uid() == u.uid {
        true => Ok(()),
        false => Err(Errno(1)),
    }
}

const HASH_BYTES: usize = 128;
const HASH_PREFERENCE: &std::ffi::CStr = c"bcrypt,a";

pub fn password_matches(password: &str, hash: &str) -> bool {
    let (Ok(password), Ok(hash)) = (c_string(password), c_string(hash)) else {
        return false;
    };
    unsafe { ffi::crypt_checkpass(password.as_ptr(), hash.as_ptr()) == 0 }
}

pub fn refuse_password(password: &str) {
    if let Ok(password) = c_string(password) {
        unsafe { ffi::crypt_checkpass(password.as_ptr(), std::ptr::null()) };
    }
}

pub fn new_password_hash(password: &str) -> Result<String> {
    let password = c_string(password)?;
    let mut out = [0u8; HASH_BYTES];
    check(unsafe {
        ffi::crypt_newhash(
            password.as_ptr(),
            HASH_PREFERENCE.as_ptr(),
            out.as_mut_ptr().cast(),
            out.len(),
        )
    })?;
    let end = out.iter().position(|&b| b == 0).unwrap_or(out.len());
    Ok(String::from_utf8_lossy(&out[..end]).into_owned())
}

pub fn parse_id(text: &str, by_name: impl Fn(&str) -> Option<u32>) -> Option<u32> {
    text.parse().ok().or_else(|| by_name(text))
}

pub fn all_groups_of(name: &str) -> Vec<u32> {
    let Some(base) = by_name(name).map(|u| u.gid) else {
        return Vec::new();
    };
    let Ok(cname) = c_string(name) else {
        return Vec::new();
    };
    let mut count: std::ffi::c_int = 64;
    let mut list = vec![0u32; 64];
    unsafe { ffi::getgrouplist(cname.as_ptr(), base, list.as_mut_ptr(), &mut count) };
    list.truncate(usize::try_from(count).unwrap_or(0).min(64));
    list
}
