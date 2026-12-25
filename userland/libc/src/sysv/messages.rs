use alloc::sync::Arc;
use core::ffi::{c_int, c_long, c_void};
use core::sync::atomic::{AtomicI64, AtomicU32, Ordering};

use super::segment::{self, Common, Kind, Segment, Shape};
use super::{
    IPC_NOWAIT, IPC_RMID, IPC_SET, IPC_STAT, IpcPerm, KeyT, exclusive, own_pid, reference, seconds, size_of_message,
};
use crate::errno::{self, E2BIG, EAGAIN, EFAULT, EINVAL, ENOMSG, Errno};

const QUEUE_BYTES: usize = 65536;
const MOST_IN_MESSAGE: usize = 16384;
const MOST_MESSAGES: usize = 1024;
const MSG_NOERROR: c_int = 0o10000;
const MSG_EXCEPT: c_int = 0o20000;
const TYPE_BYTES: usize = size_of::<c_long>();

#[repr(C)]
struct Header {
    common: Common,
    used: usize,
    count: usize,
    held: usize,
    limit: usize,
    sender: AtomicU32,
    receiver: AtomicU32,
    sent: AtomicI64,
    received: AtomicI64,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct Record {
    class: c_long,
    length: usize,
}

#[repr(C)]
pub struct MsqidDs {
    perm: IpcPerm,
    qnum: usize,
    qbytes: usize,
    lspid: c_int,
    lrpid: c_int,
    stime: i64,
    rtime: i64,
    ctime: i64,
}

const DATA_AT: usize = size_of::<Header>().next_multiple_of(align_of::<Record>());
const AREA: usize = QUEUE_BYTES + MOST_MESSAGES * (size_of::<Record>() + align_of::<Record>());
const TOTAL: usize = DATA_AT + AREA;

const fn footprint(length: usize) -> usize {
    size_of::<Record>() + length.next_multiple_of(align_of::<Record>())
}

fn obtain(key: KeyT, flags: c_int) -> Result<c_int, Errno> {
    let shape = Shape {
        units: QUEUE_BYTES,
        mapped: TOTAL,
        total: TOTAL,
    };
    segment::obtain(Kind::Messages, key, flags, &shape, |_| true)
}

#[unsafe(no_mangle)]
pub extern "C" fn msgget(key: KeyT, flags: c_int) -> c_int {
    errno::status(obtain(key, flags))
}

struct Queue(Arc<Segment>);

impl Queue {
    fn find(id: c_int) -> Result<Self, Errno> {
        let segment = segment::find(Kind::Messages, id, None)?;
        match segment.bytes >= TOTAL {
            true => Ok(Self(segment)),
            false => Err(Errno(EINVAL)),
        }
    }

    fn header(&self) -> *mut Header {
        self.0.at(0)
    }

    fn shape(&self) -> (usize, usize, usize, usize) {
        let h = self.header();
        unsafe { ((*h).used.min(AREA), (*h).count, (*h).held, (*h).limit) }
    }

    fn limit(&self) -> usize {
        match self.shape().3 {
            0 => QUEUE_BYTES,
            chosen => chosen.min(QUEUE_BYTES),
        }
    }

    fn record(&self, at: usize) -> Option<Record> {
        let used = self.shape().0;
        let fits = at.checked_add(size_of::<Record>()).is_some_and(|end| end <= used);
        let record = fits.then(|| unsafe { self.0.at::<Record>(DATA_AT + at).read() })?;
        (record.length <= MOST_IN_MESSAGE && at + footprint(record.length) <= used).then_some(record)
    }

    fn records(&self) -> impl Iterator<Item = (usize, Record)> + '_ {
        let mut at = 0;
        core::iter::from_fn(move || {
            let record = self.record(at)?;
            let here = at;
            at += footprint(record.length);
            Some((here, record))
        })
    }

    fn chosen(&self, wanted: c_long, except: bool) -> Option<(usize, Record)> {
        match wanted {
            0 => self.records().next(),
            1.. => self.records().find(|(_, r)| (r.class == wanted) != except),
            _ => self
                .records()
                .filter(|(_, r)| r.class <= wanted.saturating_neg())
                .min_by_key(|(_, r)| r.class),
        }
    }

    fn append(&self, class: c_long, message: &[u8]) {
        let used = self.shape().0;
        let length = message.len();
        unsafe {
            self.0.at::<Record>(DATA_AT + used).write(Record { class, length });
            let data = self.0.at::<u8>(DATA_AT + used + size_of::<Record>());
            core::ptr::copy_nonoverlapping(message.as_ptr(), data, length);
            let h = self.header();
            (*h).used = used + footprint(length);
            (*h).count += 1;
            (*h).held += length;
        }
    }

    fn discard(&self, at: usize, record: Record) {
        let used = self.shape().0;
        let next = at + footprint(record.length);
        unsafe {
            core::ptr::copy(
                self.0.at::<u8>(DATA_AT + next),
                self.0.at::<u8>(DATA_AT + at),
                used - next,
            );
            let h = self.header();
            (*h).used = used - footprint(record.length);
            (*h).count = (*h).count.saturating_sub(1);
            (*h).held = (*h).held.saturating_sub(record.length);
        }
    }

    fn admits(&self, length: usize) -> bool {
        let (used, count, held, _) = self.shape();
        count < MOST_MESSAGES && held + length <= self.limit() && used + footprint(length) <= AREA
    }

    fn send(&self, class: c_long, message: &[u8], flags: c_int) -> Result<c_int, Errno> {
        if class < 1 || message.len() > MOST_IN_MESSAGE.min(self.limit()) {
            return Err(Errno(EINVAL));
        }
        let mut locked = self.0.lock()?;
        while !self.admits(message.len()) {
            if flags & IPC_NOWAIT != 0 {
                return Err(Errno(EAGAIN));
            }
            locked = self.0.wait(locked, None)?;
        }
        self.append(class, message);
        let header = unsafe { &*self.header() };
        header.sender.store(own_pid(), Ordering::Relaxed);
        header.sent.store(seconds(), Ordering::Relaxed);
        self.0.announce();
        Ok(0)
    }

    fn receive(&self, out: *mut c_void, room: usize, wanted: c_long, flags: c_int) -> Result<isize, Errno> {
        let mut locked = self.0.lock()?;
        let (at, record) = loop {
            if let Some(found) = self.chosen(wanted, flags & MSG_EXCEPT != 0) {
                break found;
            }
            if flags & IPC_NOWAIT != 0 {
                return Err(Errno(ENOMSG));
            }
            locked = self.0.wait(locked, None)?;
        };
        if record.length > room && flags & MSG_NOERROR == 0 {
            return Err(Errno(E2BIG));
        }
        let length = record.length.min(room);
        unsafe {
            out.cast::<c_long>().write_unaligned(record.class);
            let data = self.0.at::<u8>(DATA_AT + at + size_of::<Record>());
            core::ptr::copy_nonoverlapping(data, out.cast::<u8>().add(TYPE_BYTES), length);
        }
        self.discard(at, record);
        let header = unsafe { &*self.header() };
        header.receiver.store(own_pid(), Ordering::Relaxed);
        header.received.store(seconds(), Ordering::Relaxed);
        self.0.announce();
        Ok(length as isize)
    }

    fn describe(&self) -> MsqidDs {
        let header = unsafe { &*self.header() };
        MsqidDs {
            perm: self.0.permissions(),
            qnum: self.shape().1,
            qbytes: self.limit(),
            lspid: header.sender.load(Ordering::Relaxed) as c_int,
            lrpid: header.receiver.load(Ordering::Relaxed) as c_int,
            stime: header.sent.load(Ordering::Relaxed),
            rtime: header.received.load(Ordering::Relaxed),
            ctime: self.0.common().changed,
        }
    }

    fn set(&self, wanted: &MsqidDs) -> Result<(), Errno> {
        if wanted.qbytes == 0 || wanted.qbytes > QUEUE_BYTES {
            return Err(Errno(EINVAL));
        }
        self.0.set_permissions(&wanted.perm)?;
        let _locked = self.0.lock()?;
        unsafe { (*self.header()).limit = wanted.qbytes };
        self.0.announce();
        Ok(())
    }
}

fn send(id: c_int, message: *const c_void, size: usize, flags: c_int) -> Result<c_int, Errno> {
    if message.is_null() {
        return Err(Errno(EFAULT));
    }
    if size > MOST_IN_MESSAGE {
        return Err(Errno(EINVAL));
    }
    let (class, text) = unsafe {
        let data = message.cast::<u8>().add(TYPE_BYTES);
        (
            message.cast::<c_long>().read_unaligned(),
            core::slice::from_raw_parts(data, size),
        )
    };
    Queue::find(id)?.send(class, text, flags)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn msgsnd(id: c_int, message: *const c_void, size: usize, flags: c_int) -> c_int {
    errno::status(send(id, message, size, flags))
}

fn receive(id: c_int, out: *mut c_void, room: usize, wanted: c_long, flags: c_int) -> Result<isize, Errno> {
    if out.is_null() {
        return Err(Errno(EFAULT));
    }
    size_of_message(room as c_long)?;
    Queue::find(id)?.receive(out, room, wanted, flags)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn msgrcv(id: c_int, out: *mut c_void, room: usize, wanted: c_long, flags: c_int) -> isize {
    errno::size(receive(id, out, room, wanted, flags))
}

fn control(id: c_int, command: c_int, buffer: *mut MsqidDs) -> Result<c_int, Errno> {
    let queue = Queue::find(id)?;
    match command {
        IPC_RMID => queue.0.remove()?,
        IPC_SET => queue.set(reference(buffer)?)?,
        IPC_STAT => *exclusive(buffer)? = queue.describe(),
        _ => return Err(Errno(EINVAL)),
    }
    Ok(0)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn msgctl(id: c_int, command: c_int, buffer: *mut MsqidDs) -> c_int {
    errno::status(control(id, command, buffer))
}
