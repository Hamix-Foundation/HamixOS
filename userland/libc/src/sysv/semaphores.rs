use alloc::sync::Arc;
use core::ffi::{c_int, c_short, c_ushort};
use core::sync::atomic::{AtomicBool, AtomicI32, AtomicI64, AtomicU32, Ordering};

use super::segment::{self, Common, Kind, Locked, Segment, Shape};
use super::{
    IPC_CREAT, IPC_NOWAIT, IPC_PRIVATE, IPC_RMID, IPC_SET, IPC_STAT, IpcPerm, KeyT, exclusive, is_alive, own_pid,
    reference, seconds,
};
use crate::errno::{self, E2BIG, EAGAIN, EFAULT, EFBIG, EINVAL, ENOSPC, ERANGE, Errno};
use crate::spin::Spin;

const MOST_SEMAPHORES: usize = 256;
const MOST_OPERATIONS: usize = 128;
const HIGHEST: i32 = 32767;
const UNDOS: usize = 512;
const NOBODY: u32 = 0;
const SEM_UNDO: c_short = 0o10000;
const GETNCNT: c_int = 3;
const GETPID: c_int = 4;
const GETVAL: c_int = 5;
const GETALL: c_int = 6;
const GETZCNT: c_int = 7;
const SETVAL: c_int = 8;
const SETALL: c_int = 9;

#[repr(C)]
struct Header {
    common: Common,
    operated: AtomicI64,
}

#[repr(C)]
struct Undo {
    pid: AtomicU32,
    index: AtomicU32,
    change: AtomicI32,
}

#[repr(C)]
struct Semaphore {
    value: AtomicI32,
    last: AtomicU32,
    growing: AtomicU32,
    emptying: AtomicU32,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Sembuf {
    index: c_ushort,
    change: c_short,
    flags: c_short,
}

#[repr(C)]
pub struct SemidDs {
    perm: IpcPerm,
    nsems: c_ushort,
    otime: i64,
    ctime: i64,
}

const UNDOS_AT: usize = size_of::<Header>();
const SEMAPHORES_AT: usize = UNDOS_AT + UNDOS * size_of::<Undo>();

static OWES: AtomicBool = AtomicBool::new(false);
static OWED: Spin<alloc::vec::Vec<Arc<Segment>>> = Spin::new(alloc::vec::Vec::new());

fn obtain(key: KeyT, count: c_int, flags: c_int) -> Result<c_int, Errno> {
    let count = usize::try_from(count)
        .ok()
        .filter(|&n| n <= MOST_SEMAPHORES)
        .ok_or(Errno(EINVAL))?;
    let mapped = SEMAPHORES_AT + count * size_of::<Semaphore>();
    let shape = Shape {
        units: count,
        mapped,
        total: mapped,
    };
    if count == 0 && (key == IPC_PRIVATE || flags & IPC_CREAT != 0) {
        return Err(Errno(EINVAL));
    }
    segment::obtain(Kind::Semaphores, key, flags, &shape, |s| count <= s.common().shape)
}

#[unsafe(no_mangle)]
pub extern "C" fn semget(key: KeyT, count: c_int, flags: c_int) -> c_int {
    errno::status(obtain(key, count, flags))
}

struct Set(Arc<Segment>);

enum Blocked {
    Growing(usize),
    Emptying(usize),
}

impl Set {
    fn find(id: c_int) -> Result<Self, Errno> {
        let segment = segment::find(Kind::Semaphores, id, None)?;
        let set = Self(segment);
        match set.0.bytes >= SEMAPHORES_AT && set.0.common().shape <= MOST_SEMAPHORES && set.fits() {
            true => Ok(set),
            false => Err(Errno(EINVAL)),
        }
    }

    fn fits(&self) -> bool {
        SEMAPHORES_AT + self.0.common().shape * size_of::<Semaphore>() <= self.0.bytes
    }

    fn header(&self) -> &Header {
        unsafe { &*self.0.at(0) }
    }

    fn undos(&self) -> &[Undo] {
        unsafe { core::slice::from_raw_parts(self.0.at(UNDOS_AT), UNDOS) }
    }

    fn all(&self) -> &[Semaphore] {
        let count = self.0.common().shape.min(MOST_SEMAPHORES);
        unsafe { core::slice::from_raw_parts(self.0.at(SEMAPHORES_AT), count) }
    }

    fn one(&self, index: c_int) -> Result<&Semaphore, Errno> {
        usize::try_from(index)
            .ok()
            .and_then(|i| self.all().get(i))
            .ok_or(Errno(EINVAL))
    }

    fn undo_of(&self, pid: u32) -> bool {
        let mut changed = false;
        for undo in self.undos().iter().filter(|u| u.pid.load(Ordering::Relaxed) == pid) {
            if let Some(semaphore) = self.all().get(undo.index.load(Ordering::Relaxed) as usize) {
                let value = semaphore.value.load(Ordering::Relaxed) + undo.change.load(Ordering::Relaxed);
                semaphore.value.store(value.clamp(0, HIGHEST), Ordering::Relaxed);
                changed = true;
            }
            undo.pid.store(NOBODY, Ordering::Relaxed);
        }
        changed
    }

    fn settle_dead(&self) {
        let mut changed = false;
        for undo in self.undos() {
            let pid = undo.pid.load(Ordering::Relaxed);
            if pid != NOBODY && !is_alive(pid) {
                changed |= self.undo_of(pid);
            }
        }
        if changed {
            self.0.announce();
        }
    }

    fn lock(&self) -> Result<Locked<'_>, Errno> {
        let locked = self.0.lock()?;
        self.settle_dead();
        Ok(locked)
    }

    fn undo_slot(&self, pid: u32, index: usize) -> Option<&Undo> {
        let owned =
            |u: &&Undo| u.pid.load(Ordering::Relaxed) == pid && u.index.load(Ordering::Relaxed) as usize == index;
        let undos = self.undos();
        undos
            .iter()
            .find(owned)
            .or_else(|| undos.iter().find(|u| u.pid.load(Ordering::Relaxed) == NOBODY))
    }

    fn note_undo(&self, pid: u32, index: usize, change: i32) {
        let Some(undo) = self.undo_slot(pid, index) else {
            return;
        };
        let before = match undo.pid.load(Ordering::Relaxed) == pid {
            true => undo.change.load(Ordering::Relaxed),
            false => 0,
        };
        undo.index.store(index as u32, Ordering::Relaxed);
        undo.change.store(before + change, Ordering::Relaxed);
        let holder = if before + change == 0 { NOBODY } else { pid };
        undo.pid.store(holder, Ordering::Relaxed);
    }

    fn forget_undos(&self, index: usize) {
        self.undos()
            .iter()
            .filter(|u| u.index.load(Ordering::Relaxed) as usize == index)
            .for_each(|u| u.pid.store(NOBODY, Ordering::Relaxed));
    }

    fn plan(&self, operations: &[Sembuf], values: &mut [i32]) -> Result<Option<(Blocked, bool)>, Errno> {
        for (value, semaphore) in values.iter_mut().zip(self.all()) {
            *value = semaphore.value.load(Ordering::Relaxed);
        }
        for operation in operations {
            let index = usize::from(operation.index);
            let nowait = c_int::from(operation.flags) & IPC_NOWAIT != 0;
            let change = i32::from(operation.change);
            let value = &mut values[index];
            match change {
                0 if *value != 0 => return Ok(Some((Blocked::Emptying(index), nowait))),
                _ if *value + change < 0 => return Ok(Some((Blocked::Growing(index), nowait))),
                _ if *value + change > HIGHEST => return Err(Errno(ERANGE)),
                _ => *value += change,
            }
        }
        Ok(None)
    }

    fn undo_room(&self, operations: &[Sembuf]) -> bool {
        let wanted = operations.iter().filter(|o| o.flags & SEM_UNDO != 0).count();
        let free = self
            .undos()
            .iter()
            .filter(|u| u.pid.load(Ordering::Relaxed) == NOBODY)
            .count();
        wanted <= free
    }

    fn apply(&self, operations: &[Sembuf], values: &[i32]) {
        let pid = own_pid();
        for (value, semaphore) in values.iter().zip(self.all()) {
            semaphore.value.store(*value, Ordering::Relaxed);
        }
        for operation in operations {
            let index = usize::from(operation.index);
            self.all()[index].last.store(pid, Ordering::Relaxed);
            if operation.flags & SEM_UNDO != 0 && operation.change != 0 {
                self.note_undo(pid, index, -i32::from(operation.change));
                self.owe();
            }
        }
        self.header().operated.store(seconds(), Ordering::Relaxed);
        if operations.iter().any(|o| o.change != 0) {
            self.0.announce();
        }
    }

    fn owe(&self) {
        OWES.store(true, Ordering::Relaxed);
        OWED.with(|owed| {
            if !owed.iter().any(|s| Arc::ptr_eq(s, &self.0)) {
                owed.push(self.0.clone());
            }
        });
    }

    fn operate(&self, operations: &[Sembuf], deadline: Option<u64>) -> Result<(), Errno> {
        if operations.iter().any(|o| usize::from(o.index) >= self.all().len()) {
            return Err(Errno(EFBIG));
        }
        let mut values = [0; MOST_SEMAPHORES];
        let mut locked = self.lock()?;
        loop {
            let Some((blocked, nowait)) = self.plan(operations, &mut values)? else {
                if !self.undo_room(operations) {
                    return Err(Errno(ENOSPC));
                }
                self.apply(operations, &values);
                return Ok(());
            };
            if nowait || deadline.is_some_and(|at| hxrt::time::ticks() >= at) {
                return Err(Errno(EAGAIN));
            }
            let waiting = match blocked {
                Blocked::Growing(index) => &self.all()[index].growing,
                Blocked::Emptying(index) => &self.all()[index].emptying,
            };
            waiting.fetch_add(1, Ordering::Relaxed);
            let woken = self.0.wait(locked, deadline);
            waiting.fetch_sub(1, Ordering::Relaxed);
            locked = woken?;
            self.settle_dead();
        }
    }

    fn assign(&self, index: usize, value: c_int) -> Result<(), Errno> {
        if !(0..=HIGHEST).contains(&value) {
            return Err(Errno(ERANGE));
        }
        let semaphore = self.all().get(index).ok_or(Errno(EINVAL))?;
        semaphore.value.store(value, Ordering::Relaxed);
        semaphore.last.store(own_pid(), Ordering::Relaxed);
        self.forget_undos(index);
        Ok(())
    }
}

pub fn is_quiet() -> bool {
    OWED.is_free()
}

pub(crate) fn forget_owed() {
    OWES.store(false, Ordering::Relaxed);
    drop(OWED.with(core::mem::take));
}

pub(crate) fn settle_own() {
    if !OWES.swap(false, Ordering::Relaxed) {
        return;
    }
    let owed = OWED.with(core::mem::take);
    for segment in owed {
        let set = Set(segment);
        if let Ok(_locked) = set.0.lock_soon()
            && set.undo_of(own_pid())
        {
            set.0.announce();
        }
    }
}

fn operate(
    id: c_int,
    operations: *const Sembuf,
    count: usize,
    timeout: *const crate::time::Timespec,
) -> Result<c_int, Errno> {
    if count == 0 {
        return Err(Errno(EINVAL));
    }
    if count > MOST_OPERATIONS {
        return Err(Errno(E2BIG));
    }
    if operations.is_null() {
        return Err(Errno(EFAULT));
    }
    let deadline = match unsafe { timeout.as_ref() } {
        Some(limit) => {
            let left = u64::try_from(limit.to_ns()?).map_err(|_| Errno(EINVAL))?;
            Some(crate::park::deadline_after_ns(left))
        }
        None => None,
    };
    let operations = unsafe { core::slice::from_raw_parts(operations, count) };
    Set::find(id)?.operate(operations, deadline).map(|()| 0)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn semop(id: c_int, operations: *const Sembuf, count: usize) -> c_int {
    errno::status(operate(id, operations, count, core::ptr::null()))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn semtimedop(
    id: c_int,
    operations: *const Sembuf,
    count: usize,
    timeout: *const crate::time::Timespec,
) -> c_int {
    errno::status(operate(id, operations, count, timeout))
}

fn control(id: c_int, index: c_int, command: c_int, argument: usize) -> Result<c_int, Errno> {
    let set = Set::find(id)?;
    let read = |counter: &AtomicU32| counter.load(Ordering::Relaxed) as c_int;
    match command {
        IPC_RMID => set.0.remove()?,
        IPC_SET => set.0.set_permissions(&reference(argument as *const SemidDs)?.perm)?,
        IPC_STAT => {
            *exclusive(argument as *mut SemidDs)? = SemidDs {
                perm: set.0.permissions(),
                nsems: set.all().len() as c_ushort,
                otime: set.header().operated.load(Ordering::Relaxed),
                ctime: set.0.common().changed,
            }
        }
        GETVAL => {
            let _locked = set.lock()?;
            return Ok(set.one(index)?.value.load(Ordering::Relaxed));
        }
        GETPID => return Ok(read(&set.one(index)?.last)),
        GETNCNT => return Ok(read(&set.one(index)?.growing)),
        GETZCNT => return Ok(read(&set.one(index)?.emptying)),
        GETALL => {
            exclusive(argument as *mut c_ushort)?;
            let _locked = set.lock()?;
            for (i, semaphore) in set.all().iter().enumerate() {
                let value = semaphore.value.load(Ordering::Relaxed) as c_ushort;
                unsafe { (argument as *mut c_ushort).add(i).write(value) };
            }
        }
        SETVAL => {
            let index = usize::try_from(index).map_err(|_| Errno(EINVAL))?;
            let _locked = set.lock()?;
            set.assign(index, argument as c_int)?;
            set.0.touch();
            set.0.announce();
        }
        SETALL => {
            reference(argument as *const c_ushort)?;
            let values = unsafe { core::slice::from_raw_parts(argument as *const c_ushort, set.all().len()) };
            if values.iter().any(|&v| i32::from(v) > HIGHEST) {
                return Err(Errno(ERANGE));
            }
            let _locked = set.lock()?;
            for (i, &value) in values.iter().enumerate() {
                set.assign(i, value.into())?;
            }
            set.0.touch();
            set.0.announce();
        }
        _ => return Err(Errno(EINVAL)),
    }
    Ok(0)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn semctl(id: c_int, index: c_int, command: c_int, mut arguments: ...) -> c_int {
    let argument = match command {
        SETVAL => unsafe { arguments.next_arg::<c_int>() as usize },
        SETALL | GETALL | IPC_STAT | IPC_SET => unsafe { arguments.next_arg::<usize>() },
        _ => 0,
    };
    errno::status(control(id, index, command, argument))
}
