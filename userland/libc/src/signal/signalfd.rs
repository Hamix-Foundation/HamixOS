use alloc::vec::Vec;
use core::ffi::c_int;
use core::sync::atomic::Ordering;

use hxproto::Bytes;
use hxproto::vfs::{IO_BYTES, READY_WRITE};
use hxrt::sys::abi::CPtr;

use super::{ALL, MASK, PENDING, SigInfo, SigSet, UNBLOCKABLE, info_for, take_pending};
use crate::errno::{self, EFAULT, EINVAL, ENOMEM, Errno};
use crate::fcntl::{O_CLOEXEC, O_NONBLOCK, O_RDONLY};
use crate::spin::Spin;
use crate::state::{self, Fd};

const NEW_DESCRIPTOR: c_int = -1;
const RECORD_BYTES: usize = 128;

struct Reader {
    file: CPtr,
    record: CPtr,
    signals: u64,
}

static READERS: Spin<Vec<Reader>> = Spin::new(Vec::new());
static WRITING: Spin<()> = Spin::new(());

#[repr(C)]
struct Record {
    number: u32,
    error: i32,
    code: i32,
    pid: u32,
    uid: u32,
    fd: i32,
    tid: u32,
    band: u32,
    overrun: u32,
    trap: u32,
    status: i32,
    int: i32,
    pointer: u64,
    user_time: u64,
    system_time: u64,
    address: u64,
    address_bits: u16,
    reserved: [u8; 46],
}

const _: () = assert!(size_of::<Record>() == RECORD_BYTES);

impl Record {
    fn new(info: &SigInfo) -> Self {
        Self {
            number: info.si_signo.cast_unsigned(),
            error: 0,
            code: info.si_code,
            pid: info.si_pid.cast_unsigned(),
            uid: info.si_uid,
            fd: 0,
            tid: 0,
            band: 0,
            overrun: 0,
            trap: 0,
            status: info.si_status,
            int: info.si_value as i32,
            pointer: info.si_value as u64,
            user_time: 0,
            system_time: 0,
            address: info.si_addr as u64,
            address_bits: 0,
            reserved: [0; 46],
        }
    }

    fn wire(&self) -> Option<Bytes<IO_BYTES>> {
        Bytes::from_slice(unsafe { core::slice::from_raw_parts((&raw const *self).cast(), RECORD_BYTES) })
    }
}

fn blocked_by(reader: u64) -> u64 {
    reader & MASK.load(Ordering::Acquire) & ALL
}

fn awaited() -> Option<(CPtr, u64)> {
    let pending = PENDING.load(Ordering::Acquire);
    READERS.with(|readers| {
        readers
            .iter()
            .map(|reader| (reader.record, blocked_by(reader.signals)))
            .find(|(_, signals)| signals & pending != 0)
    })
}

fn has_readers() -> bool {
    READERS.with(|readers| !readers.is_empty())
}

pub fn divert() {
    if has_readers() {
        WRITING.with(|()| write_records());
    }
}

fn write_records() {
    while let Some((writer, signals)) = awaited() {
        match state::file(writer).poll(READY_WRITE, None) {
            Ok(READY_WRITE) => {}
            Ok(0) => return,
            _ => {
                forget(writer);
                continue;
            }
        }
        if let Some(number) = take_pending(signals) {
            write_record(writer, &Record::new(&info_for(number)));
        }
    }
}

fn write_record(writer: CPtr, record: &Record) {
    if let Some(wire) = record.wire() {
        let _ = state::file(writer).write_now(wire);
    }
}

fn forget(writer: CPtr) {
    READERS.with(|readers| readers.retain(|reader| reader.record != writer));
    state::release(writer);
}

fn change(fd: c_int, signals: u64) -> Result<c_int, Errno> {
    let file = state::lock()?.fd(fd)?.file;
    READERS.with(|readers| {
        let reader = readers.iter_mut().find(|r| r.file == file).ok_or(Errno(EINVAL))?;
        reader.signals = signals;
        Ok(fd)
    })
}

fn create(signals: u64, flags: c_int) -> Result<c_int, Errno> {
    super::ensure_running()?;
    let root = state::lock()?.files()?.root;
    let (reading, writing) = state::file(root).open_pipe()?;
    let (file, record) = (reading.endpoint().0, writing.endpoint().0);
    let placed = READERS
        .with(|readers| readers.try_reserve(1).map_err(|_| Errno(ENOMEM)))
        .and_then(|()| {
            let fd = Fd::new(file, O_RDONLY | flags & O_NONBLOCK, flags & O_CLOEXEC != 0);
            state::lock()?.insert(0, fd)
        });
    match placed {
        Ok(_) => READERS.with(|readers| readers.push(Reader { file, record, signals })),
        Err(_) => [file, record].into_iter().for_each(state::release),
    }
    placed
}

fn open(fd: c_int, mask: Option<&SigSet>, flags: c_int) -> Result<c_int, Errno> {
    if flags & !(O_CLOEXEC | O_NONBLOCK) != 0 {
        return Err(Errno(EINVAL));
    }
    let signals = mask.ok_or(Errno(EFAULT))?.mask() & !UNBLOCKABLE;
    let opened = match fd {
        NEW_DESCRIPTOR => create(signals, flags),
        fd => change(fd, signals),
    }?;
    divert();
    Ok(opened)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn signalfd(fd: c_int, mask: *const SigSet, flags: c_int) -> c_int {
    errno::status(open(fd, unsafe { mask.as_ref() }, flags))
}

pub(super) fn is_quiet() -> bool {
    READERS.is_free() && WRITING.is_free()
}

pub(super) fn forget_all() {
    READERS.with(Vec::clear);
}
