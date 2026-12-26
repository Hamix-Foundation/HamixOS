use std::ffi::{CString, c_int, c_uint};

use crate::{EINVAL, Result, check, ffi};

pub const NAME_BYTES: usize = 32;
pub const MASTER_BYTES: usize = 32;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Security {
    Open,
    Unsupported,
    Wpa2,
    Wpa3,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Activity {
    Idle,
    Scanning,
    Joining,
    Connected,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Failure {
    NotFound,
    NeedsPassphrase,
    Unsupported,
    Refused,
    NoAnswer,
    WrongPassphrase,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct NetworkRecord {
    name: [u8; NAME_BYTES],
    name_length: u8,
    quality: u8,
    security: u8,
    channel: u8,
    connected: u8,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct StateRecord {
    name: [u8; NAME_BYTES],
    name_length: u8,
    state: u8,
    failure: u8,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct KnownRecord {
    name: [u8; NAME_BYTES],
    name_length: u8,
    secured: u8,
    master: [u8; MASTER_BYTES],
}

pub struct Network {
    pub name: Vec<u8>,
    pub quality: u8,
    pub security: Security,
    pub channel: u8,
    pub is_current: bool,
}

pub struct State {
    pub name: Vec<u8>,
    pub activity: Activity,
    pub failure: Option<Failure>,
}

#[derive(Clone, PartialEq, Eq)]
pub struct Known {
    pub name: Vec<u8>,
    pub master: Option<[u8; MASTER_BYTES]>,
}

fn text(name: &[u8; NAME_BYTES], length: u8) -> Vec<u8> {
    name[..usize::from(length).min(NAME_BYTES)].to_vec()
}

fn each<T: Default>(read: impl Fn(c_uint, &mut T) -> c_int) -> Result<Vec<T>> {
    let mut found = Vec::new();
    loop {
        let mut record = T::default();
        match check(read(found.len() as c_uint, &mut record))? {
            0 => return Ok(found),
            _ => found.push(record),
        }
    }
}

pub fn scan() -> Result<()> {
    check(unsafe { ffi::hxwlan_scan() }).map(drop)
}

pub fn networks() -> Result<Vec<Network>> {
    let found = each(|at, record: &mut NetworkRecord| unsafe { ffi::hxwlan_network(at, record) })?;
    let network = |record: NetworkRecord| Network {
        name: text(&record.name, record.name_length),
        quality: record.quality,
        security: match record.security {
            0 => Security::Open,
            2 => Security::Wpa2,
            3 => Security::Wpa3,
            _ => Security::Unsupported,
        },
        channel: record.channel,
        is_current: record.connected != 0,
    };
    Ok(found.into_iter().map(network).collect())
}

pub fn state() -> Result<State> {
    let mut record = StateRecord::default();
    check(unsafe { ffi::hxwlan_state(&raw mut record) })?;
    Ok(State {
        name: text(&record.name, record.name_length),
        activity: match record.state {
            1 => Activity::Scanning,
            2 => Activity::Joining,
            3 => Activity::Connected,
            _ => Activity::Idle,
        },
        failure: match record.failure {
            1 => Some(Failure::NotFound),
            2 => Some(Failure::NeedsPassphrase),
            3 => Some(Failure::Unsupported),
            4 => Some(Failure::Refused),
            5 => Some(Failure::NoAnswer),
            6 => Some(Failure::WrongPassphrase),
            _ => None,
        },
    })
}

pub fn join(name: &[u8], passphrase: &str) -> Result<()> {
    let passphrase = CString::new(passphrase).map_err(|_| EINVAL)?;
    check(unsafe { ffi::hxwlan_join(name.as_ptr().cast(), name.len(), passphrase.as_ptr()) }).map(drop)
}

pub fn leave() -> Result<()> {
    check(unsafe { ffi::hxwlan_leave() }).map(drop)
}

pub fn known() -> Result<Vec<Known>> {
    let found = each(|at, record: &mut KnownRecord| unsafe { ffi::hxwlan_known(at, record) })?;
    let known = |record: KnownRecord| Known {
        name: text(&record.name, record.name_length),
        master: (record.secured != 0).then_some(record.master),
    };
    Ok(found.into_iter().map(known).collect())
}

pub fn remember(known: &Known) -> Result<()> {
    let mut record = KnownRecord {
        name_length: u8::try_from(known.name.len()).map_err(|_| EINVAL)?,
        secured: known.master.is_some().into(),
        master: known.master.unwrap_or_default(),
        ..KnownRecord::default()
    };
    let place = record.name.get_mut(..known.name.len()).ok_or(EINVAL)?;
    place.copy_from_slice(&known.name);
    check(unsafe { ffi::hxwlan_remember(&raw const record) }).map(drop)
}

pub fn forget(name: &[u8]) -> Result<()> {
    check(unsafe { ffi::hxwlan_forget(name.as_ptr().cast(), name.len()) }).map(drop)
}

pub fn wait_for_change() -> Result<()> {
    check(unsafe { ffi::hxwlan_wait() }).map(drop)
}
