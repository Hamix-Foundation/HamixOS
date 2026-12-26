use core::ffi::{CStr, c_char, c_int, c_uint, c_void};
use core::slice;

use hxproto::net::{Client, KnownNetwork, LINK_WIRELESS, MASTER_BYTES, PASSPHRASE_BYTES, SERVICE, SSID_BYTES};
use hxproto::{Bytes, Cap};
use hxrt::ipc::{Endpoint, Notification};

use crate::errno::{self, EFAULT, EINVAL, EIO, ENODEV, Errno};
use crate::spin::Spin;

#[repr(C)]
pub struct NetworkRecord {
    name: [u8; SSID_BYTES],
    name_length: u8,
    quality: u8,
    security: u8,
    channel: u8,
    connected: u8,
}

#[repr(C)]
pub struct StateRecord {
    name: [u8; SSID_BYTES],
    name_length: u8,
    state: u8,
    failure: u8,
}

#[repr(C)]
pub struct KnownRecord {
    name: [u8; SSID_BYTES],
    name_length: u8,
    secured: u8,
    master: [u8; MASTER_BYTES],
}

struct Radio {
    net: Client,
    index: u32,
}

fn radio() -> Result<Radio, Errno> {
    let service = hxrt::lookup(SERVICE).ok_or(Errno(ENODEV))?;
    let net = Client::connect(Endpoint(service)).map_err(|_| Errno(EIO))?;
    for index in 0.. {
        match net.link(index)? {
            Some(link) if link.kind == LINK_WIRELESS => return Ok(Radio { net, index }),
            Some(_) => {}
            None => break,
        }
    }
    Err(Errno(ENODEV))
}

fn split(name: &Bytes<SSID_BYTES>) -> ([u8; SSID_BYTES], u8) {
    let mut bytes = [0; SSID_BYTES];
    let given = name.as_slice();
    bytes[..given.len()].copy_from_slice(given);
    (bytes, given.len() as u8)
}

fn joined(bytes: &[u8; SSID_BYTES], length: u8) -> Result<Bytes<SSID_BYTES>, Errno> {
    let bytes = bytes.get(..length.into()).ok_or(Errno(EINVAL))?;
    Bytes::from_slice(bytes).ok_or(Errno(EINVAL))
}

unsafe fn name_of(name: *const c_void, length: usize) -> Result<Bytes<SSID_BYTES>, Errno> {
    if name.is_null() {
        return Err(Errno(EFAULT));
    }
    if length == 0 || length > SSID_BYTES {
        return Err(Errno(EINVAL));
    }
    let bytes = unsafe { slice::from_raw_parts(name.cast::<u8>(), length) };
    Bytes::from_slice(bytes).ok_or(Errno(EINVAL))
}

unsafe fn fill<T>(out: *mut T, value: Result<Option<T>, Errno>) -> c_int {
    errno::status(value.and_then(|value| match (value, unsafe { out.as_mut() }) {
        (_, None) => Err(Errno(EFAULT)),
        (None, _) => Ok(0),
        (Some(value), Some(out)) => {
            *out = value;
            Ok(1)
        }
    }))
}

#[unsafe(no_mangle)]
pub extern "C" fn hxwlan_scan() -> c_int {
    let scanned = radio().and_then(|r| r.net.scan(r.index).map_err(Errno::from));
    errno::status(scanned.map(|_| 0))
}

fn network(position: c_uint) -> Result<Option<NetworkRecord>, Errno> {
    let radio = radio()?;
    let station = radio.net.station(radio.index, position)?;
    Ok(station.map(|station| {
        let (name, name_length) = split(&station.ssid);
        NetworkRecord {
            name,
            name_length,
            quality: station.quality,
            security: station.security,
            channel: station.channel,
            connected: station.connected.into(),
        }
    }))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn hxwlan_network(position: c_uint, out: *mut NetworkRecord) -> c_int {
    unsafe { fill(out, network(position)) }
}

fn state() -> Result<Option<StateRecord>, Errno> {
    let radio = radio()?;
    let state = radio.net.radio(radio.index)?;
    let (name, name_length) = split(&state.ssid);
    Ok(Some(StateRecord {
        name,
        name_length,
        state: state.state,
        failure: state.failure,
    }))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn hxwlan_state(out: *mut StateRecord) -> c_int {
    unsafe { fill(out, state()) }
}

unsafe fn join(name: *const c_void, length: usize, passphrase: *const c_char) -> Result<c_int, Errno> {
    let name = unsafe { name_of(name, length) }?;
    let passphrase = match passphrase.is_null() {
        true => &[],
        false => unsafe { CStr::from_ptr(passphrase) }.to_bytes(),
    };
    let passphrase = Bytes::<PASSPHRASE_BYTES>::from_slice(passphrase).ok_or(Errno(EINVAL))?;
    let radio = radio()?;
    radio.net.join(radio.index, name, passphrase)?;
    Ok(0)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn hxwlan_join(name: *const c_void, length: usize, passphrase: *const c_char) -> c_int {
    errno::status(unsafe { join(name, length, passphrase) })
}

#[unsafe(no_mangle)]
pub extern "C" fn hxwlan_leave() -> c_int {
    let left = radio().and_then(|r| r.net.leave(r.index).map_err(Errno::from));
    errno::status(left.map(|()| 0))
}

fn known(position: c_uint) -> Result<Option<KnownRecord>, Errno> {
    let radio = radio()?;
    let known = radio.net.known(radio.index, position)?;
    Ok(known.map(|known| {
        let (name, name_length) = split(&known.ssid);
        let mut master = [0; MASTER_BYTES];
        let given = known.master.as_slice();
        master[..given.len()].copy_from_slice(given);
        KnownRecord {
            name,
            name_length,
            secured: known.secured.into(),
            master,
        }
    }))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn hxwlan_known(position: c_uint, out: *mut KnownRecord) -> c_int {
    unsafe { fill(out, known(position)) }
}

fn remember(record: &KnownRecord) -> Result<c_int, Errno> {
    let secured = record.secured != 0;
    let master = if secured { &record.master[..] } else { &[] };
    let network = KnownNetwork {
        ssid: joined(&record.name, record.name_length)?,
        secured,
        master: Bytes::from_slice(master).ok_or(Errno(EINVAL))?,
    };
    let radio = radio()?;
    radio.net.remember(radio.index, network)?;
    Ok(0)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn hxwlan_remember(network: *const KnownRecord) -> c_int {
    errno::status(match unsafe { network.as_ref() } {
        Some(record) => remember(record),
        None => Err(Errno(EFAULT)),
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn hxwlan_forget(name: *const c_void, length: usize) -> c_int {
    let forgotten = unsafe { name_of(name, length) }.and_then(|name| {
        let radio = radio()?;
        radio.net.forget(radio.index, name).map_err(Errno::from)
    });
    errno::status(forgotten.map(|()| 0))
}

static CHANGES: Spin<Option<Notification>> = Spin::new(None);

fn watch_changes() -> Result<Notification, Errno> {
    let radio = radio()?;
    let signal = Notification::new().map_err(|_| Errno(EIO))?;
    let minted = signal.mint(1).map_err(|_| Errno(EIO))?;
    radio.net.watch(Cap::Slot(minted.0))?;
    Ok(signal)
}

fn wait() -> Result<c_int, Errno> {
    let watched = CHANGES.with(|signal| *signal);
    match watched {
        Some(signal) => {
            signal.wait();
        }
        None => {
            let signal = watch_changes()?;
            CHANGES.with(|kept| *kept = Some(signal));
        }
    }
    Ok(0)
}

#[unsafe(no_mangle)]
pub extern "C" fn hxwlan_wait() -> c_int {
    errno::status(wait())
}
