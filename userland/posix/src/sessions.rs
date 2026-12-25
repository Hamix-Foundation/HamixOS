use std::ffi::CStr;

use crate::{Errno, Result, check, ffi};

const LOGGED_IN: i16 = 4;
const LOGGED_OUT: i16 = 7;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Journal {
    Active = 0,
    LastLogins = 1,
    History = 2,
}

#[derive(Clone, Debug)]
pub struct Session {
    pub is_open: bool,
    pub seconds: i64,
    pub user: String,
    pub line: String,
    pub pid: i32,
}

fn text(field: &[u8]) -> String {
    let end = field.iter().position(|&b| b == 0).unwrap_or(field.len());
    String::from_utf8_lossy(&field[..end]).into_owned()
}

fn field<const SIZE: usize>(text: &str) -> [u8; SIZE] {
    let mut out = [0; SIZE];
    for (slot, byte) in out.iter_mut().zip(text.bytes().take(SIZE - 1)) {
        *slot = byte;
    }
    out
}

fn last_bytes(text: &str, most: usize) -> &str {
    text.get(text.len().saturating_sub(most)..).unwrap_or(text)
}

pub fn read(journal: Journal) -> Result<Vec<Session>> {
    check(unsafe { ffi::setutxdb(journal as i32, std::ptr::null()) })?;
    let mut found = Vec::new();
    while let Some(record) = unsafe { ffi::getutxent().as_ref() } {
        found.push(Session {
            is_open: record.kind == LOGGED_IN,
            seconds: record.seconds,
            user: text(&record.user),
            line: text(&record.line),
            pid: record.pid,
        });
    }
    unsafe { ffi::endutxent() };
    Ok(found)
}

pub fn note(session: &Session) -> Result<()> {
    const ID_LENGTH: usize = 7;
    let record = ffi::SessionRecord {
        kind: if session.is_open { LOGGED_IN } else { LOGGED_OUT },
        seconds: session.seconds,
        microseconds: 0,
        id: field(last_bytes(&session.line, ID_LENGTH)),
        pid: session.pid,
        user: field(&session.user),
        line: field(&session.line),
        host: [0; 128],
    };
    match unsafe { ffi::pututxline(&raw const record) }.is_null() {
        true => Err(Errno::last()),
        false => Ok(()),
    }
}

pub fn local_time(seconds: i64, format: &CStr) -> String {
    let mut broken = ffi::BrokenTime {
        fields: [0; 9],
        offset: 0,
        zone: std::ptr::null(),
    };
    if unsafe { ffi::localtime_r(&raw const seconds, &raw mut broken) }.is_null() {
        return String::new();
    }
    let mut out = [0u8; 64];
    let length = unsafe { ffi::strftime(out.as_mut_ptr().cast(), out.len(), format.as_ptr(), &raw const broken) };
    text(&out[..length])
}
