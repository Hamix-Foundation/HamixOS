use hxproto::cred::Credentials;
use hxproto::vfs::{Error, MAY_EXECUTE, MAY_READ, MAY_WRITE, SET_GROUP_ID, SET_USER_ID, STICKY};

use crate::fs::{Attributes, Kind, Owner};

const OWNER_SHIFT: u16 = 6;
const GROUP_SHIFT: u16 = 3;
const ANY_EXECUTE: u16 = 0o111;
const GROUP_EXECUTE: u16 = 0o010;
const CLASS_BITS: u16 = 0o7;

pub const LOOKUP: u8 = MAY_EXECUTE;
pub const MODIFY_DIRECTORY: u8 = MAY_WRITE | MAY_EXECUTE;

pub fn wanted(read: bool, write: bool) -> u8 {
    (if read { MAY_READ } else { 0 }) | (if write { MAY_WRITE } else { 0 })
}

fn class_bits(c: &Credentials, a: &Attributes) -> u8 {
    let shift = if c.euid == a.owner.uid {
        OWNER_SHIFT
    } else if c.in_group(a.owner.gid) {
        GROUP_SHIFT
    } else {
        0
    };
    ((a.mode >> shift) & CLASS_BITS) as u8
}

pub fn permits(c: &Credentials, a: &Attributes, wanted: u8) -> bool {
    if c.privileged() {
        let executable = a.kind == Kind::Directory || a.mode & ANY_EXECUTE != 0;
        return wanted & MAY_EXECUTE == 0 || executable;
    }
    class_bits(c, a) & wanted == wanted
}

pub fn check(c: &Credentials, a: &Attributes, wanted: u8) -> Result<(), Error> {
    match permits(c, a, wanted) {
        true => Ok(()),
        false => Err(Error::PermissionDenied),
    }
}

pub fn may_delete(c: &Credentials, directory: &Attributes, victim: &Attributes) -> Result<(), Error> {
    check(c, directory, MODIFY_DIRECTORY)?;
    let protected =
        directory.mode & STICKY != 0 && !c.privileged() && c.euid != victim.owner.uid && c.euid != directory.owner.uid;
    match protected {
        true => Err(Error::NotPermitted),
        false => Ok(()),
    }
}

fn shared_by_strangers(directory: &Attributes) -> bool {
    directory.mode & STICKY != 0 && directory.mode & u16::from(MAY_WRITE) != 0
}

fn planted_by_stranger(c: &Credentials, directory: &Attributes, entry: &Attributes) -> bool {
    shared_by_strangers(directory) && entry.owner.uid != c.euid && entry.owner.uid != directory.owner.uid
}

pub fn may_follow(c: &Credentials, directory: &Attributes, link: &Attributes) -> Result<(), Error> {
    match planted_by_stranger(c, directory, link) {
        true => Err(Error::PermissionDenied),
        false => Ok(()),
    }
}

pub fn may_reuse(c: &Credentials, directory: &Attributes, existing: &Attributes) -> Result<(), Error> {
    match existing.kind == Kind::File && planted_by_stranger(c, directory, existing) {
        true => Err(Error::PermissionDenied),
        false => Ok(()),
    }
}

pub fn may_link(c: &Credentials, source: &Attributes) -> Result<(), Error> {
    if c.privileged() || c.euid == source.owner.uid {
        return Ok(());
    }
    let gains_group = source.mode & SET_GROUP_ID != 0 && source.mode & GROUP_EXECUTE != 0;
    let safe = source.kind == Kind::File
        && source.mode & SET_USER_ID == 0
        && !gains_group
        && permits(c, source, MAY_READ | MAY_WRITE);
    match safe {
        true => Ok(()),
        false => Err(Error::NotPermitted),
    }
}

pub fn new_mode(c: &Credentials, a: &Attributes, mode: u16) -> Result<u16, Error> {
    if !c.privileged() && c.euid != a.owner.uid {
        return Err(Error::NotPermitted);
    }
    let sticky_file = mode & STICKY != 0 && a.kind != Kind::Directory;
    let foreign_group = mode & SET_GROUP_ID != 0 && !c.in_group(a.owner.gid);
    if !c.privileged() && (sticky_file || foreign_group) {
        return Err(Error::NotPermitted);
    }
    Ok(mode)
}

pub fn may_set_times(c: &Credentials, a: &Attributes, to_now: bool) -> Result<(), Error> {
    if c.privileged() || c.euid == a.owner.uid {
        return Ok(());
    }
    match to_now {
        true => check(c, a, MAY_WRITE),
        false => Err(Error::NotPermitted),
    }
}

pub fn new_owner(c: &Credentials, a: &Attributes, wanted: Owner) -> Result<(Owner, u16), Error> {
    if c.privileged() {
        return Ok((wanted, a.mode));
    }
    let allowed = c.euid == a.owner.uid && wanted.uid == a.owner.uid && c.in_group(wanted.gid);
    match allowed {
        true => Ok((wanted, a.mode & !(SET_USER_ID | SET_GROUP_ID))),
        false => Err(Error::NotPermitted),
    }
}

pub fn created_owner(c: &Credentials, directory: &Attributes) -> Owner {
    Owner {
        uid: c.euid,
        gid: directory.owner.gid,
    }
}
