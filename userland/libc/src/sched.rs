use core::ffi::{c_int, c_void};

use hxrt::cputime;
use hxrt::sys::abi::CPtr;

use crate::errno::{self, EFAULT, EINVAL, EPERM, ESRCH, Errno};

const CPU_SET_BYTES: usize = 128;

#[unsafe(no_mangle)]
pub extern "C" fn sched_yield() -> c_int {
    hxrt::sys::yield_now();
    0
}

fn own_process(pid: c_int) -> Result<(), Errno> {
    match pid == 0 || pid == crate::unistd::getpid() {
        true => Ok(()),
        false => Err(Errno(EPERM)),
    }
}

pub(crate) fn read_cpus(sched: CPtr, size: usize, mask: *mut c_void) -> Result<(), Errno> {
    let allowed = cputime::allowed_cpus(sched).ok_or(Errno(ESRCH))?;
    if mask.is_null() {
        return Err(Errno(EFAULT));
    }
    if size.min(CPU_SET_BYTES) * 8 < hxrt::space::cpus() {
        return Err(Errno(EINVAL));
    }
    let mask = unsafe { core::slice::from_raw_parts_mut(mask.cast::<u8>(), size) };
    mask.fill(0);
    mask.iter_mut()
        .zip(allowed.to_le_bytes())
        .for_each(|(out, bits)| *out = bits);
    Ok(())
}

pub(crate) fn set_cpus(sched: CPtr, size: usize, mask: *const c_void) -> Result<(), Errno> {
    if mask.is_null() {
        return Err(Errno(EFAULT));
    }
    let mask = unsafe { core::slice::from_raw_parts(mask.cast::<u8>(), size.min(size_of::<usize>())) };
    let wanted = mask.iter().rev().fold(0, |all, &bits| all << 8 | usize::from(bits));
    cputime::allow_cpus(sched, wanted & cputime::every_cpu()).map_err(|_| Errno(EINVAL))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn sched_getaffinity(pid: c_int, size: usize, mask: *mut c_void) -> c_int {
    errno::status(
        own_process(pid)
            .and_then(|()| read_cpus(cputime::current(), size, mask))
            .map(|()| 0),
    )
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn sched_setaffinity(pid: c_int, size: usize, mask: *const c_void) -> c_int {
    errno::status(
        own_process(pid)
            .and_then(|()| set_cpus(cputime::current(), size, mask))
            .map(|()| 0),
    )
}

#[unsafe(no_mangle)]
pub extern "C" fn get_nprocs() -> c_int {
    c_int::try_from(hxrt::space::cpus()).unwrap_or(c_int::MAX)
}

#[unsafe(no_mangle)]
pub extern "C" fn get_nprocs_conf() -> c_int {
    get_nprocs()
}
