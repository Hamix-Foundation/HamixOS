use std::ffi::{CStr, c_char, c_int, c_long, c_uint};

use crate::{Errno, Result, check, ffi};

pub struct Uname {
    pub sysname: String,
    pub nodename: String,
    pub release: String,
    pub version: String,
    pub machine: String,
}

fn field(raw: &[c_char]) -> String {
    unsafe { CStr::from_ptr(raw.as_ptr()) }.to_string_lossy().into_owned()
}

pub fn uname() -> Result<Uname> {
    let mut raw = std::mem::MaybeUninit::<ffi::Utsname>::zeroed();
    check(unsafe { ffi::uname(raw.as_mut_ptr()) })?;
    let raw = unsafe { raw.assume_init() };
    Ok(Uname {
        sysname: field(&raw.sysname),
        nodename: field(&raw.nodename),
        release: field(&raw.release),
        version: field(&raw.version),
        machine: field(&raw.machine),
    })
}

const SYSCTL_ATTEMPTS: usize = 8;

pub fn sysctl(name: &str) -> Result<Vec<u8>> {
    let name = std::ffi::CString::new(name).map_err(|_| crate::EINVAL)?;
    for _ in 0..SYSCTL_ATTEMPTS {
        let mut len = 0usize;
        check(unsafe { ffi::sysctlbyname(name.as_ptr(), std::ptr::null_mut(), &mut len, std::ptr::null(), 0) })?;
        len += len / 4;
        let mut bytes = vec![0u8; len];
        match check(unsafe {
            ffi::sysctlbyname(name.as_ptr(), bytes.as_mut_ptr().cast(), &mut len, std::ptr::null(), 0)
        }) {
            Ok(_) => {
                bytes.truncate(len);
                return Ok(bytes);
            }
            Err(crate::ENOMEM) => continue,
            Err(e) => return Err(e),
        }
    }
    Err(crate::ENOMEM)
}

const INIT_SOCKET: &str = "/var/run/hxinit.sock";

pub fn ask_init(request: &str) -> std::io::Result<String> {
    use std::io::{Read, Write};
    let mut stream = std::os::unix::net::UnixStream::connect(INIT_SOCKET)?;
    stream.write_all(format!("{request}\n").as_bytes())?;
    let mut answer = String::new();
    stream.read_to_string(&mut answer)?;
    Ok(answer)
}

pub const RB_AUTOBOOT: i32 = 0;
pub const RB_HALT: i32 = 0x8;
pub const RB_POWEROFF: i32 = 0x4000;

pub fn reboot(howto: i32) -> Result<()> {
    check(unsafe { ffi::reboot(howto) }).map(drop)
}

pub fn load_average() -> Option<[f64; 3]> {
    let mut out = [0.0; 3];
    let count = unsafe { ffi::getloadavg(out.as_mut_ptr(), out.len() as i32) };
    (count == out.len() as i32).then_some(out)
}

pub fn sync() {
    unsafe { ffi::sync() }
}

const MNT_RDONLY: u64 = 0x1;
const MNT_NOEXEC: u64 = 0x4;
const MNT_NOSUID: u64 = 0x8;
const MNT_NOWAIT: i32 = 2;
const SPARE_MOUNTS: usize = 4;

pub struct Mount {
    pub kind: String,
    pub from: String,
    pub on: String,
    pub options: Vec<&'static str>,
    pub total: u64,
    pub free: u64,
    pub available: u64,
}

fn mount_from(raw: &ffi::Statfs) -> Mount {
    let options = [
        (MNT_RDONLY, "read-only"),
        (MNT_NOEXEC, "noexec"),
        (MNT_NOSUID, "nosuid"),
    ];
    Mount {
        kind: field(&raw.kind_name),
        from: field(&raw.from),
        on: field(&raw.on),
        options: options
            .into_iter()
            .filter(|(flag, _)| raw.flags & flag != 0)
            .map(|(_, name)| name)
            .collect(),
        total: raw.blocks.saturating_mul(raw.block_size),
        free: raw.free.saturating_mul(raw.block_size),
        available: u64::try_from(raw.available).unwrap_or(0).saturating_mul(raw.block_size),
    }
}

pub fn mount_of(path: &str) -> Result<Mount> {
    let path = std::ffi::CString::new(path).map_err(|_| crate::EINVAL)?;
    let mut raw = std::mem::MaybeUninit::<ffi::Statfs>::zeroed();
    check(unsafe { ffi::statfs(path.as_ptr(), raw.as_mut_ptr()) })?;
    Ok(mount_from(&unsafe { raw.assume_init() }))
}

pub fn mounts() -> Result<Vec<Mount>> {
    let count = check(unsafe { ffi::getfsstat(std::ptr::null_mut(), 0, MNT_NOWAIT) })?;
    let room = usize::try_from(count).unwrap_or(0) + SPARE_MOUNTS;
    let mut raw: Vec<ffi::Statfs> = Vec::with_capacity(room);
    let bytes = room * size_of::<ffi::Statfs>();
    let filled = check(unsafe { ffi::getfsstat(raw.as_mut_ptr(), bytes as c_long, MNT_NOWAIT) })?;
    unsafe { raw.set_len(usize::try_from(filled).unwrap_or(0).min(room)) };
    Ok(raw.iter().map(mount_from).collect())
}

pub fn set_host_name(name: &str) -> Result<()> {
    let length = i32::try_from(name.len()).map_err(|_| crate::EINVAL)?;
    check(unsafe { ffi::sethostname(name.as_ptr().cast(), length) }).map(drop)
}

const CLOCK_REALTIME: i32 = 0;

pub fn set_clock(seconds: i64, nanoseconds: i64) -> Result<()> {
    let wanted = ffi::TimeSpec { seconds, nanoseconds };
    check(unsafe { ffi::clock_settime(CLOCK_REALTIME, &wanted) }).map(drop)
}

const CLOCK_MONOTONIC: i32 = 4;

const LOG_AUTH: i32 = 4 << 3;
const LOG_PID: i32 = 1;
const ENODEV: i32 = 19;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Severity {
    Warning = 4,
    Notice = 5,
}

pub fn log_authentication(severity: Severity, text: &str) {
    if let Ok(text) = std::ffi::CString::new(text.replace('\0', "?")) {
        unsafe {
            ffi::openlog(std::ptr::null(), LOG_PID, LOG_AUTH);
            ffi::syslog(LOG_AUTH | severity as i32, c"%s".as_ptr(), text.as_ptr());
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Seat {
    Given,
    NoDisplay,
}

pub fn appoint_shell(process: crate::process::Pid) -> Result<()> {
    match check(unsafe { ffi::hxseat_shell(process) }) {
        Err(Errno(ENODEV)) => Ok(()),
        appointed => appointed.map(drop),
    }
}

pub fn give_seat(user: u32) -> Result<Seat> {
    match check(unsafe { ffi::hxseat_give(user) }) {
        Err(Errno(ENODEV)) => Ok(Seat::NoDisplay),
        given => given.map(|_| Seat::Given),
    }
}

pub fn uptime_ms() -> Result<u64> {
    let mut now = ffi::TimeSpec::default();
    check(unsafe { ffi::clock_gettime(CLOCK_MONOTONIC, &mut now) })?;
    let ms = now.seconds as u64 * 1000 + now.nanoseconds as u64 / 1_000_000;
    Ok(ms)
}

pub const PROCESS_STOPPED: u8 = 4;
pub const PROCESS_ZOMBIE: u8 = 5;
const P_SYSTEM: i32 = 0x200;

pub struct ProcessEntry {
    pub pid: i32,
    pub parent: i32,
    pub uid: u32,
    pub state: u8,
    pub memory: u64,
    pub runtime_us: u64,
    pub command: String,
    pub system: bool,
}

const CTL_KERN: c_int = 1;
const KERN_PROC: c_int = 14;
const KERN_PROC_ARGS: c_int = 7;
const LONGEST_COMMAND: usize = 4096;

pub fn command_line(pid: i32) -> Result<Vec<String>> {
    let name = [CTL_KERN, KERN_PROC, KERN_PROC_ARGS, pid];
    let mut bytes = vec![0u8; LONGEST_COMMAND];
    let mut length = bytes.len();
    let (count, out) = (name.len() as c_uint, bytes.as_mut_ptr().cast());
    check(unsafe { ffi::sysctl(name.as_ptr(), count, out, &mut length, std::ptr::null(), 0) })?;
    bytes.truncate(length);
    let words = bytes.split(|&b| b == 0).filter(|word| !word.is_empty());
    Ok(words.map(|word| String::from_utf8_lossy(word).into_owned()).collect())
}

fn page_bytes() -> Result<u64> {
    let raw = sysctl("hw.pagesize")?;
    let word = raw.get(..4).and_then(|b| b.try_into().ok()).ok_or(crate::EINVAL)?;
    Ok(u64::from(u32::from_ne_bytes(word)))
}

pub fn processes() -> Result<Vec<ProcessEntry>> {
    let page = page_bytes()?;
    let bytes = sysctl("kern.proc.all")?;
    let entry = size_of::<ffi::KinfoProc>();
    Ok(bytes
        .chunks_exact(entry)
        .map(|raw| {
            let p = unsafe { raw.as_ptr().cast::<ffi::KinfoProc>().read_unaligned() };
            let command: Vec<u8> = p
                .command
                .iter()
                .take_while(|&&c| c != 0)
                .map(|&c| c.to_ne_bytes()[0])
                .collect();
            ProcessEntry {
                pid: p.pid,
                parent: p.parent,
                uid: p.uid,
                state: p.state.to_ne_bytes()[0],
                system: p.flag & P_SYSTEM != 0,
                memory: p.resident_pages.max(0) as u64 * page,
                runtime_us: p.runtime_us,
                command: String::from_utf8_lossy(&command).into_owned(),
            }
        })
        .collect())
}

fn limit_of(ask: impl FnOnce() -> c_long) -> Result<Option<i64>> {
    unsafe { *ffi::__error() = 0 };
    match ask() {
        -1 => match Errno::last() {
            Errno(0) => Ok(None),
            e => Err(e),
        },
        value => Ok(Some(value)),
    }
}

pub fn limit(name: c_int) -> Result<Option<i64>> {
    limit_of(|| unsafe { ffi::sysconf(name) })
}

pub fn path_limit(path: &str, name: c_int) -> Result<Option<i64>> {
    let path = crate::c_string(path)?;
    limit_of(|| unsafe { ffi::pathconf(path.as_ptr(), name) })
}

pub fn configuration_text(name: c_int) -> Result<String> {
    let size = unsafe { ffi::confstr(name, std::ptr::null_mut(), 0) };
    if size == 0 {
        return Err(Errno::last());
    }
    let mut text = vec![0u8; size];
    unsafe { ffi::confstr(name, text.as_mut_ptr().cast(), size) };
    text.pop();
    Ok(String::from_utf8_lossy(&text).into_owned())
}
