use core::ffi::{c_int, c_void};
use core::ops::Range;
use core::sync::atomic::{AtomicUsize, Ordering};

use hxrt::signal::on_main_thread;

use crate::errno::{EINVAL, ENOMEM, EPERM, Errno};

use super::{FRAME_SPACE, SA_ONSTACK, STACK_ALIGN};

pub const SS_ONSTACK: c_int = 0x1;
pub const SS_DISABLE: c_int = 0x4;
pub const MINSIGSTKSZ: usize = 8192;
pub const SIGSTKSZ: usize = MINSIGSTKSZ + 32768;

const _: () = assert!(FRAME_SPACE + 4096 <= MINSIGSTKSZ);

#[repr(C)]
pub struct StackT {
    pub ss_sp: *mut c_void,
    pub ss_size: usize,
    pub ss_flags: c_int,
}

pub(super) struct Region {
    base: AtomicUsize,
    size: AtomicUsize,
}

impl Region {
    const fn none() -> Self {
        Self {
            base: AtomicUsize::new(0),
            size: AtomicUsize::new(0),
        }
    }

    fn bounds(&self) -> (usize, usize) {
        (self.base.load(Ordering::Acquire), self.size.load(Ordering::Acquire))
    }

    fn set(&self, base: usize, size: usize) {
        self.size.store(0, Ordering::Release);
        self.base.store(base, Ordering::Release);
        self.size.store(size, Ordering::Release);
    }

    fn contains(&self, sp: usize) -> bool {
        let (base, size) = self.bounds();
        size != 0 && sp > base && sp <= base + size
    }

    fn range(&self) -> Range<usize> {
        let (base, size) = self.bounds();
        base..base + size
    }

    pub(super) fn handler_stack(&self, interrupted_sp: usize, flags: c_int) -> Option<usize> {
        let (base, size) = self.bounds();
        let wanted = flags & SA_ONSTACK != 0 && size != 0 && !self.contains(interrupted_sp);
        wanted.then(|| (base + size - FRAME_SPACE) & !(STACK_ALIGN - 1))
    }
}

pub(crate) fn alternate_stack() -> Range<usize> {
    of_caller().range()
}

static OF_MAIN: Region = Region::none();

#[thread_local]
static OWN: Region = Region::none();

pub(super) fn of_main() -> &'static Region {
    &OF_MAIN
}

pub(super) fn of_caller() -> &'static Region {
    let own = &raw const OWN;
    match on_main_thread() {
        true => &OF_MAIN,
        false => unsafe { &*own },
    }
}

fn here() -> usize {
    let marker = 0u8;
    core::hint::black_box(&marker) as *const u8 as usize
}

fn describe(region: &Region) -> StackT {
    let (base, size) = region.bounds();
    let ss_flags = match (size, region.contains(here())) {
        (0, _) => SS_DISABLE,
        (_, true) => SS_ONSTACK,
        (_, false) => 0,
    };
    StackT {
        ss_sp: base as *mut c_void,
        ss_size: size,
        ss_flags,
    }
}

fn install(new: &StackT) -> Result<(), Errno> {
    let region = of_caller();
    if region.contains(here()) {
        return Err(Errno(EPERM));
    }
    let (base, size) = match new.ss_flags {
        SS_DISABLE => (0, 0),
        0 if new.ss_size < MINSIGSTKSZ => return Err(Errno(ENOMEM)),
        0 => (new.ss_sp as usize, new.ss_size),
        _ => return Err(Errno(EINVAL)),
    };
    if base.checked_add(size).is_none() {
        return Err(Errno(EINVAL));
    }
    region.set(base, size);
    Ok(())
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn sigaltstack(new: *const StackT, old: *mut StackT) -> c_int {
    let before = describe(of_caller());
    let installed = match unsafe { new.as_ref() } {
        Some(new) => install(new),
        None => Ok(()),
    };
    if installed.is_ok() && !old.is_null() {
        unsafe { old.write(before) };
    }
    super::status(installed)
}
