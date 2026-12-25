use alloc::format;
use alloc::string::String;
use core::ffi::{CStr, c_char, c_int};
use core::hash::Hasher;
use core::ptr;

use crate::errno::{self, EFAULT, EINVAL, Errno};
use crate::malloc::malloc;

const TEXT_BYTES: usize = 36;
const NODE_BYTES: usize = 6;
const MOST_AT_ONCE: c_int = 2048;
const STATUS_OK: u32 = 0;
const STATUS_BAD_VERSION: u32 = 1;
const STATUS_INVALID_TEXT: u32 = 2;
const STATUS_NO_MEMORY: u32 = 3;
const HYPHENS: [usize; 4] = [8, 13, 18, 23];

#[repr(C)]
#[derive(Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct Uuid {
    time_low: u32,
    time_mid: u16,
    time_hi_and_version: u16,
    clock_seq_hi_and_reserved: u8,
    clock_seq_low: u8,
    node: [u8; NODE_BYTES],
}

impl Uuid {
    fn random() -> Self {
        let mut octets = [0; size_of::<Self>()];
        hxrt::random::fill(&mut octets);
        octets[6] = octets[6] & 0x0f | 0x40;
        octets[8] = octets[8] & 0x3f | 0x80;
        Self::from_big_endian(octets)
    }

    fn from_big_endian(octets: [u8; 16]) -> Self {
        let [a, b, c, d, e, f, g, h, high, low, node @ ..] = octets;
        Self {
            time_low: u32::from_be_bytes([a, b, c, d]),
            time_mid: u16::from_be_bytes([e, f]),
            time_hi_and_version: u16::from_be_bytes([g, h]),
            clock_seq_hi_and_reserved: high,
            clock_seq_low: low,
            node,
        }
    }

    fn big_endian(self) -> [u8; 16] {
        let mut out = [0; 16];
        out[..4].copy_from_slice(&self.time_low.to_be_bytes());
        out[4..6].copy_from_slice(&self.time_mid.to_be_bytes());
        out[6..8].copy_from_slice(&self.time_hi_and_version.to_be_bytes());
        out[8] = self.clock_seq_hi_and_reserved;
        out[9] = self.clock_seq_low;
        out[10..].copy_from_slice(&self.node);
        out
    }

    fn little_endian(self) -> [u8; 16] {
        let mut out = self.big_endian();
        out[..4].reverse();
        out[4..6].reverse();
        out[6..8].reverse();
        out
    }

    fn from_little_endian(mut octets: [u8; 16]) -> Self {
        octets[..4].reverse();
        octets[4..6].reverse();
        octets[6..8].reverse();
        Self::from_big_endian(octets)
    }

    fn text(self) -> String {
        let node: u64 = self.node.iter().fold(0, |all, &b| all << 8 | u64::from(b));
        format!(
            "{:08x}-{:04x}-{:04x}-{:02x}{:02x}-{node:012x}",
            self.time_low, self.time_mid, self.time_hi_and_version, self.clock_seq_hi_and_reserved, self.clock_seq_low
        )
    }

    fn parse(text: &[u8]) -> Option<Self> {
        if text.len() != TEXT_BYTES || HYPHENS.iter().any(|&at| text[at] != b'-') {
            return None;
        }
        let mut octets = [0; 16];
        let mut digits = text
            .iter()
            .enumerate()
            .filter(|(at, _)| !HYPHENS.contains(at))
            .map(|(_, &digit)| char::from(digit).to_digit(16));
        for octet in &mut octets {
            let (high, low) = (digits.next()??, digits.next()??);
            *octet = (high << 4 | low) as u8;
        }
        Some(Self::from_big_endian(octets))
    }
}

fn report(status: *mut u32, value: u32) {
    if let Some(status) = unsafe { status.as_mut() } {
        *status = value;
    }
}

fn read(uuid: *const Uuid) -> Uuid {
    unsafe { uuid.as_ref() }.copied().unwrap_or_default()
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn uuidgen(store: *mut Uuid, count: c_int) -> c_int {
    if store.is_null() {
        return errno::status(Err(Errno(EFAULT)));
    }
    if !(1..=MOST_AT_ONCE).contains(&count) {
        return errno::status(Err(Errno(EINVAL)));
    }
    (0..count as usize).for_each(|at| unsafe { store.add(at).write(Uuid::random()) });
    0
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn uuid_create(out: *mut Uuid, status: *mut u32) {
    unsafe { out.write(Uuid::random()) };
    report(status, STATUS_OK);
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn uuid_create_nil(out: *mut Uuid, status: *mut u32) {
    unsafe { out.write(Uuid::default()) };
    report(status, STATUS_OK);
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn uuid_compare(a: *const Uuid, b: *const Uuid, status: *mut u32) -> i32 {
    report(status, STATUS_OK);
    read(a).cmp(&read(b)) as i32
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn uuid_equal(a: *const Uuid, b: *const Uuid, status: *mut u32) -> i32 {
    report(status, STATUS_OK);
    i32::from(read(a) == read(b))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn uuid_is_nil(uuid: *const Uuid, status: *mut u32) -> i32 {
    report(status, STATUS_OK);
    i32::from(read(uuid) == Uuid::default())
}

struct Fold(u32);

impl Hasher for Fold {
    fn finish(&self) -> u64 {
        u64::from(self.0)
    }

    fn write(&mut self, bytes: &[u8]) {
        const PRIME: u32 = 0x0100_0193;
        self.0 = bytes
            .iter()
            .fold(self.0, |h, &b| (h ^ u32::from(b)).wrapping_mul(PRIME));
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn uuid_hash(uuid: *const Uuid, status: *mut u32) -> u16 {
    const BASIS: u32 = 0x811c_9dc5;
    report(status, STATUS_OK);
    let mut hash = Fold(BASIS);
    hash.write(&read(uuid).big_endian());
    (hash.0 ^ hash.0 >> 16) as u16
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn uuid_to_string(uuid: *const Uuid, out: *mut *mut c_char, status: *mut u32) {
    if out.is_null() {
        return report(status, STATUS_BAD_VERSION);
    }
    let text = read(uuid).text();
    let copy = malloc(TEXT_BYTES + 1).cast::<c_char>();
    unsafe { out.write(copy) };
    if copy.is_null() {
        return report(status, STATUS_NO_MEMORY);
    }
    unsafe {
        ptr::copy_nonoverlapping(text.as_ptr(), copy.cast(), TEXT_BYTES);
        copy.add(TEXT_BYTES).write(0);
    }
    report(status, STATUS_OK);
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn uuid_from_string(text: *const c_char, out: *mut Uuid, status: *mut u32) {
    let text = match text.is_null() {
        true => &[],
        false => unsafe { CStr::from_ptr(text) }.to_bytes(),
    };
    let parsed = match text.is_empty() {
        true => Some(Uuid::default()),
        false => Uuid::parse(text),
    };
    match parsed {
        Some(uuid) => {
            unsafe { out.write(uuid) };
            report(status, STATUS_OK);
        }
        None => report(status, STATUS_INVALID_TEXT),
    }
}

fn store(octets: [u8; 16], out: *mut u8) {
    unsafe { ptr::copy_nonoverlapping(octets.as_ptr(), out, octets.len()) };
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn uuid_enc_be(out: *mut u8, uuid: *const Uuid) {
    store(read(uuid).big_endian(), out);
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn uuid_enc_le(out: *mut u8, uuid: *const Uuid) {
    store(read(uuid).little_endian(), out);
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn uuid_dec_be(octets: *const u8, out: *mut Uuid) {
    unsafe { out.write(Uuid::from_big_endian(octets.cast::<[u8; 16]>().read_unaligned())) };
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn uuid_dec_le(octets: *const u8, out: *mut Uuid) {
    unsafe { out.write(Uuid::from_little_endian(octets.cast::<[u8; 16]>().read_unaligned())) };
}
