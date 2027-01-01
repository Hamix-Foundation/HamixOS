use core::ffi::{CStr, c_char, c_int, c_long, c_uint, c_void};
use core::ptr;

use crate::errno::{self, EINVAL, ENOENT, ENOMEM, ENOTDIR, EPERM, Errno};
use crate::random::GETENTROPY_MAX;
use crate::time::Timeval;
use hxproto::proc::{LOAD_SCALE, STAGE_BYTES};
use hxproto::{Bytes, gpu_info};
use hxrt::ipc::Endpoint;

pub const CTL_KERN: c_int = 1;
pub const CTL_HW: c_int = 6;
pub const KERN_OSTYPE: c_int = 1;
pub const KERN_OSRELEASE: c_int = 2;
pub const KERN_ARGMAX: c_int = 8;
pub const KERN_HOSTNAME: c_int = 10;
pub const KERN_BOOTTIME: c_int = 21;
pub const HW_MACHINE: c_int = 1;
pub const HW_NCPU: c_int = 3;
pub const HW_PAGESIZE: c_int = 7;
pub const HW_MODEL: c_int = 2;
pub const HW_PHYSMEM: c_int = 5;
pub const HW_USERMEM: c_int = 6;
pub const HW_REALMEM: c_int = 25;
pub const HW_GPU_NAMES: c_int = 256;
pub const HW_GPU_LOADS: c_int = 257;
pub const HW_ENERGY: c_int = 258;
pub const CTL_VM: c_int = 2;
pub const CTL_NET: c_int = 4;
pub const NET_SOCKETS: c_int = 256;
pub const VM_LOADAVG: c_int = 2;
pub const VM_PAGE_COUNT: c_int = 100;
pub const VM_FREE_COUNT: c_int = 101;
pub const KERN_CP_TIME: c_int = 102;
pub const KERN_CP_TIMES: c_int = 103;
pub const KERN_ARND: c_int = 37;
pub const KERN_PROC: c_int = 14;
pub const KERN_PROC_ALL: c_int = 0;
pub const KERN_PROC_PID: c_int = 1;
pub const KERN_PROC_PROC: c_int = 8;
pub const KERN_PROC_ARGS: c_int = 7;
pub const KERN_PROC_PATHNAME: c_int = 12;
const SELF: c_int = -1;
const UNKNOWN_LOAD: i64 = -1;
pub const COMMLEN: usize = 19;
pub const SRUN: c_char = 2;
pub const P_SYSTEM: c_int = 0x200;
pub const SSTOP: c_char = 4;
pub const SZOMB: c_char = 5;
pub const CPUSTATES: usize = 5;
pub const CP_USER: usize = 0;
pub const CP_IDLE: usize = 4;

const ARG_MAX: c_int = crate::spawn::ARG_MAX as c_int;
const NANOS_PER_MICRO: i64 = 1000;
const NANOS_PER_SECOND: i64 = 1_000_000_000;

#[repr(C)]
#[derive(Clone, Copy)]
pub struct LoadAvg {
    ldavg: [u32; 3],
    fscale: c_long,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct KinfoProc {
    pub ki_structsize: c_int,
    pub ki_pid: c_int,
    pub ki_ppid: c_int,
    pub ki_pgid: c_int,
    pub ki_sid: c_int,
    pub ki_uid: c_uint,
    pub ki_ruid: c_uint,
    pub ki_rgid: c_uint,
    pub ki_stat: c_char,
    pub ki_rssize: core::ffi::c_long,
    pub ki_runtime: u64,
    pub ki_comm: [c_char; COMMLEN + 1],
    pub ki_flag: c_int,
}

fn command(name: &[u8]) -> [c_char; COMMLEN + 1] {
    let mut comm = [0 as c_char; COMMLEN + 1];
    for (slot, &b) in comm.iter_mut().zip(name.iter().take(COMMLEN)) {
        *slot = b as c_char;
    }
    comm
}

fn server_kinfo(s: &hxproto::root::ServerInfo) -> KinfoProc {
    KinfoProc {
        ki_structsize: size_of::<KinfoProc>() as c_int,
        ki_pid: 0,
        ki_ppid: 0,
        ki_pgid: 0,
        ki_sid: 0,
        ki_uid: 0,
        ki_ruid: 0,
        ki_rgid: 0,
        ki_stat: SRUN,
        ki_rssize: (s.memory / hxrt::space::PAGE_SIZE as u64) as core::ffi::c_long,
        ki_runtime: s.cpu_us,
        ki_comm: command(s.name.as_slice()),
        ki_flag: P_SYSTEM,
    }
}

fn kinfo(p: &hxproto::proc::ProcessInfo) -> KinfoProc {
    let comm = command(p.name.as_slice());
    let id = |v: u64| c_int::try_from(v).unwrap_or(c_int::MAX);
    KinfoProc {
        ki_structsize: size_of::<KinfoProc>() as c_int,
        ki_pid: id(p.pid),
        ki_ppid: id(p.parent),
        ki_pgid: id(p.group),
        ki_sid: id(p.session),
        ki_uid: p.uid,
        ki_ruid: p.uid,
        ki_rgid: p.gid,
        ki_stat: match p.state {
            hxproto::proc::STATE_STOPPED => SSTOP,
            hxproto::proc::STATE_ZOMBIE => SZOMB,
            _ => SRUN,
        },
        ki_rssize: (p.memory / hxrt::space::PAGE_SIZE as u64) as core::ffi::c_long,
        ki_runtime: p.cpu_us,
        ki_comm: comm,
        ki_flag: 0,
    }
}

fn one_process(pid: c_int) -> Result<alloc::vec::Vec<KinfoProc>, Errno> {
    let found = all_processes()?.into_iter().find(|p| p.ki_pid == pid);
    found.map(|p| alloc::vec![p]).ok_or(Errno(crate::errno::ESRCH))
}

fn all_processes() -> Result<alloc::vec::Vec<KinfoProc>, Errno> {
    let client = crate::job::processes()?;
    let mut all = alloc::vec::Vec::new();
    for index in 0.. {
        match client.process(index).map_err(|_| Errno(ENOENT))? {
            Some(p) => all.push(kinfo(&p)),
            None => break,
        }
    }
    Ok(all)
}

fn with_servers(mut all: alloc::vec::Vec<KinfoProc>) -> Result<alloc::vec::Vec<KinfoProc>, Errno> {
    let client = crate::job::processes()?;
    for index in 0.. {
        match client.server(index) {
            Ok(Some(s)) => all.push(server_kinfo(&s)),
            _ => break,
        }
    }
    Ok(all)
}

enum Value {
    Bytes(alloc::vec::Vec<u8>),
    Text(&'static str),
    Owned(alloc::string::String),
    Int(c_int),
    Long(i64),
    Longs(alloc::vec::Vec<i64>),
    Time(Timeval),
    Load(LoadAvg),
    Processes(alloc::vec::Vec<KinfoProc>),
}

pub(crate) fn system() -> Result<hxproto::proc::System, Errno> {
    crate::job::processes()?.system().map_err(|_| Errno(ENOENT))
}

fn page_count(bytes: u64) -> c_int {
    c_int::try_from(bytes / hxrt::space::PAGE_SIZE as u64).unwrap_or(c_int::MAX)
}

fn cpu_states(cpu: u32) -> Result<Option<[i64; CPUSTATES]>, Errno> {
    let load = crate::job::processes()?.cpu_load(cpu).map_err(|_| Errno(ENOENT))?;
    Ok(load.map(|l| {
        let mut states = [0; CPUSTATES];
        states[CP_USER] = l.busy_us as i64;
        states[CP_IDLE] = l.idle_us as i64;
        states
    }))
}

fn every_cpu() -> Result<alloc::vec::Vec<[i64; CPUSTATES]>, Errno> {
    let cpus = system()?.cpus;
    let mut all = alloc::vec::Vec::new();
    for cpu in 0..cpus {
        if let Some(states) = cpu_states(cpu)? {
            all.push(states);
        }
    }
    Ok(all)
}

fn process_id(pid: c_int) -> u64 {
    match pid {
        SELF => crate::unistd::getpid() as u64,
        pid => u64::try_from(pid).unwrap_or(u64::MAX),
    }
}

fn gpus() -> Result<(gpu_info::Client, u8), Errno> {
    let service = hxrt::lookup(gpu_info::SERVICE).ok_or(Errno(ENOENT))?;
    let client = gpu_info::Client::connect(Endpoint(service)).map_err(|_| Errno(ENOENT))?;
    let count = client.count().map_err(|_| Errno(ENOENT))?;
    Ok((client, count))
}

fn gpu_names() -> Result<alloc::vec::Vec<alloc::string::String>, Errno> {
    let (client, count) = gpus()?;
    let names = (0..count).filter_map(|index| client.name(index).ok());
    Ok(names
        .map(|name| alloc::string::String::from_utf8_lossy(name.as_slice()).into_owned())
        .collect())
}

fn gpu_loads() -> Result<alloc::vec::Vec<i64>, Errno> {
    let (client, count) = gpus()?;
    Ok((0..count)
        .map(|index| client.load(index).map_or(UNKNOWN_LOAD, i64::from))
        .collect())
}

fn energy() -> Result<i64, Errno> {
    let spent = crate::job::processes()?.energy()?.ok_or(Errno(ENOENT))?;
    Ok(i64::try_from(spent).unwrap_or(i64::MAX))
}

fn command_line(pid: c_int) -> Result<alloc::vec::Vec<u8>, Errno> {
    let (client, pid) = (crate::job::processes()?, process_id(pid));
    let mut line = alloc::vec::Vec::new();
    loop {
        let part = client.command_line(pid, line.len() as u32)?;
        line.extend_from_slice(part.as_slice());
        if part.as_slice().len() < STAGE_BYTES {
            return Ok(line);
        }
    }
}

pub(crate) fn rename_process(line: &[u8]) -> Result<(), Errno> {
    let line = Bytes::from_slice(line).ok_or(Errno(EINVAL))?;
    crate::job::processes()?.set_command_line(line).map_err(Errno::from)
}

fn value(mib: &[c_int]) -> Result<Value, Errno> {
    Ok(match mib {
        [CTL_KERN, KERN_OSTYPE] => Value::Text(crate::system::SYSNAME),
        [CTL_KERN, KERN_OSRELEASE] => Value::Text(crate::system::RELEASE),
        [CTL_KERN, KERN_ARGMAX] => Value::Int(ARG_MAX),
        [CTL_KERN, KERN_HOSTNAME] => Value::Owned(crate::system::host_name()),
        [CTL_KERN, KERN_BOOTTIME] => {
            let ns = crate::time::realtime_at_zero()?;
            Value::Time(Timeval {
                tv_sec: ns.div_euclid(NANOS_PER_SECOND),
                tv_usec: ns.rem_euclid(NANOS_PER_SECOND) / NANOS_PER_MICRO,
            })
        }
        [CTL_HW, HW_MACHINE] => Value::Text(crate::system::MACHINE),
        [CTL_HW, HW_NCPU] => Value::Int(c_int::try_from(hxrt::space::cpus()).unwrap_or(c_int::MAX)),
        [CTL_HW, HW_PAGESIZE] => Value::Int(hxrt::space::PAGE_SIZE as c_int),
        [CTL_HW, HW_MODEL] => {
            let model = system()?.model;
            Value::Owned(alloc::string::String::from_utf8_lossy(model.as_slice()).into_owned())
        }
        [CTL_HW, HW_PHYSMEM | HW_REALMEM] => Value::Long(system()?.memory_total as i64),
        [CTL_HW, HW_USERMEM] => {
            let s = system()?;
            Value::Long(s.memory_total.saturating_sub(s.memory_used) as i64)
        }
        [CTL_HW, HW_GPU_NAMES] => Value::Owned(gpu_names()?.join("\n")),
        [CTL_HW, HW_GPU_LOADS] => Value::Longs(gpu_loads()?),
        [CTL_HW, HW_ENERGY] => Value::Long(energy()?),
        [CTL_VM, VM_PAGE_COUNT] => Value::Int(page_count(system()?.memory_total)),
        [CTL_VM, VM_FREE_COUNT] => {
            let s = system()?;
            Value::Int(page_count(s.memory_total.saturating_sub(s.memory_used)))
        }
        [CTL_KERN, KERN_CP_TIME] => {
            let mut sum = [0i64; CPUSTATES];
            for states in every_cpu()? {
                sum.iter_mut().zip(states).for_each(|(s, v)| *s += v);
            }
            Value::Longs(sum.to_vec())
        }
        [CTL_VM, VM_LOADAVG] => {
            let load = crate::job::processes()?.load_average()?;
            Value::Load(LoadAvg {
                ldavg: [load.one, load.five, load.fifteen],
                fscale: c_long::from(LOAD_SCALE as c_int),
            })
        }
        [CTL_KERN, KERN_PROC, KERN_PROC_ALL] => Value::Processes(with_servers(all_processes()?)?),
        [CTL_KERN, KERN_PROC, KERN_PROC_PROC] => Value::Processes(all_processes()?),
        [CTL_KERN, KERN_PROC, KERN_PROC_PID, pid] => Value::Processes(one_process(*pid)?),
        [CTL_KERN, KERN_PROC, KERN_PROC_ARGS, pid] => Value::Bytes(command_line(*pid)?),
        [CTL_KERN, KERN_PROC, KERN_PROC_PATHNAME, pid] => {
            let path = crate::job::processes()?.program_path(process_id(*pid))?;
            Value::Owned(alloc::string::String::from_utf8_lossy(path.as_slice()).into_owned())
        }
        [CTL_KERN, KERN_CP_TIMES] => Value::Longs(every_cpu()?.into_iter().flatten().collect()),
        [CTL_NET, NET_SOCKETS] => Value::Bytes(crate::net::conversations()?),
        [CTL_KERN | CTL_HW | CTL_VM | CTL_NET] => return Err(Errno(ENOTDIR)),
        _ => return Err(Errno(ENOENT)),
    })
}

fn copy_out(bytes: &[u8], old: *mut c_void, old_len: *mut usize) -> Result<(), Errno> {
    let Some(len) = (unsafe { old_len.as_mut() }) else {
        return match old.is_null() {
            true => Ok(()),
            false => Err(Errno(EINVAL)),
        };
    };
    if old.is_null() {
        *len = bytes.len();
        return Ok(());
    }
    if *len < bytes.len() {
        unsafe { ptr::copy_nonoverlapping(bytes.as_ptr(), old.cast::<u8>(), *len) };
        return Err(Errno(ENOMEM));
    }
    unsafe { ptr::copy_nonoverlapping(bytes.as_ptr(), old.cast::<u8>(), bytes.len()) };
    *len = bytes.len();
    Ok(())
}

fn random_bytes(old: *mut c_void, old_len: *mut usize) -> Result<(), Errno> {
    let mut bytes = [0u8; GETENTROPY_MAX];
    let wanted = match (old.is_null(), unsafe { old_len.as_ref() }) {
        (false, Some(&len)) => len.min(GETENTROPY_MAX),
        _ => GETENTROPY_MAX,
    };
    hxrt::random::fill(&mut bytes[..wanted]);
    copy_out(&bytes[..wanted], old, old_len)
}

fn change(mib: &[c_int], new: &[u8]) -> Result<(), Errno> {
    match mib {
        [CTL_KERN, KERN_HOSTNAME] => crate::system::set_host_name(new.strip_suffix(&[0]).unwrap_or(new)),
        [CTL_KERN, KERN_PROC, KERN_PROC_ARGS, pid] if process_id(*pid) == process_id(SELF) => rename_process(new),
        _ => Err(Errno(EPERM)),
    }
}

fn query(
    mib: &[c_int],
    old: *mut c_void,
    old_len: *mut usize,
    new: *const c_void,
    new_len: usize,
) -> Result<(), Errno> {
    let read = !old_len.is_null() || new.is_null();
    if read {
        report(mib, old, old_len)?;
    }
    match new.is_null() {
        true => Ok(()),
        false => change(mib, unsafe { core::slice::from_raw_parts(new.cast(), new_len) }),
    }
}

fn report(mib: &[c_int], old: *mut c_void, old_len: *mut usize) -> Result<(), Errno> {
    if mib == [CTL_KERN, KERN_ARND] {
        return random_bytes(old, old_len);
    }
    match value(mib)? {
        Value::Text(text) => {
            let mut bytes = alloc::vec::Vec::from(text.as_bytes());
            bytes.push(0);
            copy_out(&bytes, old, old_len)
        }
        Value::Owned(text) => {
            let mut bytes = alloc::vec::Vec::from(text.as_bytes());
            bytes.push(0);
            copy_out(&bytes, old, old_len)
        }
        Value::Bytes(bytes) => copy_out(&bytes, old, old_len),
        Value::Int(v) => copy_out(&v.to_ne_bytes(), old, old_len),
        Value::Long(v) => copy_out(&v.to_ne_bytes(), old, old_len),
        Value::Longs(values) => {
            let bytes: alloc::vec::Vec<u8> = values.iter().flat_map(|v| v.to_ne_bytes()).collect();
            copy_out(&bytes, old, old_len)
        }
        Value::Processes(list) => {
            let raw =
                unsafe { core::slice::from_raw_parts(list.as_ptr().cast::<u8>(), list.len() * size_of::<KinfoProc>()) };
            copy_out(raw, old, old_len)
        }
        Value::Load(load) => {
            let raw = unsafe { core::slice::from_raw_parts((&raw const load).cast::<u8>(), size_of::<LoadAvg>()) };
            copy_out(raw, old, old_len)
        }
        Value::Time(t) => {
            let raw = unsafe { core::slice::from_raw_parts((&raw const t).cast::<u8>(), size_of::<Timeval>()) };
            copy_out(raw, old, old_len)
        }
    }
}

fn finish(r: Result<(), Errno>) -> c_int {
    match r {
        Ok(()) => 0,
        Err(e) => {
            errno::set(e);
            -1
        }
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn sysctl(
    name: *const c_int,
    count: c_uint,
    old: *mut c_void,
    old_len: *mut usize,
    new: *const c_void,
    new_len: usize,
) -> c_int {
    if name.is_null() || count == 0 || count > 24 {
        return finish(Err(Errno(EINVAL)));
    }
    let mib = unsafe { core::slice::from_raw_parts(name, count as usize) };
    finish(query(mib, old, old_len, new, new_len))
}

fn mib_of(name: &[u8]) -> Option<&'static [c_int]> {
    Some(match name {
        b"kern.ostype" => &[CTL_KERN, KERN_OSTYPE],
        b"kern.osrelease" => &[CTL_KERN, KERN_OSRELEASE],
        b"kern.argmax" => &[CTL_KERN, KERN_ARGMAX],
        b"kern.hostname" => &[CTL_KERN, KERN_HOSTNAME],
        b"kern.arandom" => &[CTL_KERN, KERN_ARND],
        b"kern.boottime" => &[CTL_KERN, KERN_BOOTTIME],
        b"hw.machine" => &[CTL_HW, HW_MACHINE],
        b"hw.ncpu" => &[CTL_HW, HW_NCPU],
        b"hw.pagesize" => &[CTL_HW, HW_PAGESIZE],
        b"hw.model" => &[CTL_HW, HW_MODEL],
        b"hw.physmem" => &[CTL_HW, HW_PHYSMEM],
        b"hw.usermem" => &[CTL_HW, HW_USERMEM],
        b"hw.realmem" => &[CTL_HW, HW_REALMEM],
        b"hw.gpu.names" => &[CTL_HW, HW_GPU_NAMES],
        b"hw.gpu.loads" => &[CTL_HW, HW_GPU_LOADS],
        b"hw.energy" => &[CTL_HW, HW_ENERGY],
        b"vm.stats.vm.v_page_count" => &[CTL_VM, VM_PAGE_COUNT],
        b"vm.stats.vm.v_free_count" => &[CTL_VM, VM_FREE_COUNT],
        b"net.sockets" => &[CTL_NET, NET_SOCKETS],
        b"vm.loadavg" => &[CTL_VM, VM_LOADAVG],
        b"kern.cp_time" => &[CTL_KERN, KERN_CP_TIME],
        b"kern.cp_times" => &[CTL_KERN, KERN_CP_TIMES],
        b"kern.proc.all" => &[CTL_KERN, KERN_PROC, KERN_PROC_ALL],
        b"kern.proc.proc" => &[CTL_KERN, KERN_PROC, KERN_PROC_PROC],
        _ => return None,
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn sysctlbyname(
    name: *const c_char,
    old: *mut c_void,
    old_len: *mut usize,
    new: *const c_void,
    new_len: usize,
) -> c_int {
    if name.is_null() {
        return finish(Err(Errno(EINVAL)));
    }
    let name = unsafe { CStr::from_ptr(name) }.to_bytes();
    match mib_of(name) {
        Some(mib) => finish(query(mib, old, old_len, new, new_len)),
        None => finish(Err(Errno(ENOENT))),
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn sysctlnametomib(name: *const c_char, out: *mut c_int, len: *mut usize) -> c_int {
    if name.is_null() || out.is_null() || len.is_null() {
        return finish(Err(Errno(EINVAL)));
    }
    let Some(mib) = mib_of(unsafe { CStr::from_ptr(name) }.to_bytes()) else {
        return finish(Err(Errno(ENOENT)));
    };
    if unsafe { *len } < mib.len() {
        return finish(Err(Errno(ENOMEM)));
    }
    unsafe {
        ptr::copy_nonoverlapping(mib.as_ptr(), out, mib.len());
        *len = mib.len();
    }
    0
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn getloadavg(out: *mut f64, count: c_int) -> c_int {
    let Ok(load) = crate::job::processes().and_then(|p| Ok(p.load_average()?)) else {
        return -1;
    };
    let averages = [load.one, load.five, load.fifteen];
    let count = usize::try_from(count).unwrap_or(0).min(averages.len());
    for (i, average) in averages.into_iter().take(count).enumerate() {
        unsafe { out.add(i).write(f64::from(average) / f64::from(LOAD_SCALE)) };
    }
    count as c_int
}
