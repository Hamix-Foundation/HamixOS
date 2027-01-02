use std::ffi::{c_char, c_int, c_long, c_uint, c_ulong, c_void};

pub type Pid = c_int;
pub type Mode = u16;

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Statfs {
    pub version: u32,
    pub kind: u32,
    pub flags: u64,
    pub block_size: u64,
    pub io_size: u64,
    pub blocks: u64,
    pub free: u64,
    pub available: i64,
    pub files: u64,
    pub files_free: i64,
    pub name_max: u32,
    pub owner: u32,
    pub id: [c_int; 2],
    pub kind_name: [c_char; 16],
    pub from: [c_char; 1024],
    pub on: [c_char; 1024],
}

#[repr(C)]
pub struct FileActions {
    pub actions: *mut c_void,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct SigSet {
    pub bits: [u32; 4],
}

#[repr(C)]
pub struct SpawnAttr {
    pub flags: i16,
    pub group: Pid,
    pub default: SigSet,
    pub mask: SigSet,
}

#[repr(C)]
pub struct SigAction {
    pub handler: usize,
    pub flags: c_int,
    pub mask: SigSet,
}

#[repr(C)]
pub struct PollFd {
    pub fd: c_int,
    pub events: i16,
    pub revents: i16,
}

#[repr(C)]
pub struct IfAddrs {
    pub next: *mut IfAddrs,
    pub name: *const c_char,
    pub flags: c_uint,
    pub address: *mut c_void,
    pub netmask: *mut c_void,
    pub destination: *mut c_void,
    pub data: *const IfData,
}

#[repr(C)]
pub struct IfData {
    pub kind: u8,
    pub link_state: u8,
    pub mtu: u32,
    pub received: u64,
    pub sent: u64,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct KinfoProc {
    pub size: c_int,
    pub pid: Pid,
    pub parent: Pid,
    pub group: Pid,
    pub session: Pid,
    pub uid: u32,
    pub real_uid: u32,
    pub real_gid: u32,
    pub state: c_char,
    pub resident_pages: c_long,
    pub runtime_us: u64,
    pub command: [c_char; 20],
    pub flag: c_int,
}

pub const NCCS: usize = 20;

#[repr(C)]
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub struct Termios {
    pub iflag: c_uint,
    pub oflag: c_uint,
    pub cflag: c_uint,
    pub lflag: c_uint,
    pub cc: [u8; NCCS],
    pub ispeed: c_uint,
    pub ospeed: c_uint,
}

#[repr(C)]
#[derive(Default)]
pub struct WinSize {
    pub rows: u16,
    pub columns: u16,
    pub xpixel: u16,
    pub ypixel: u16,
}

#[repr(C)]
pub struct SessionRecord {
    pub kind: i16,
    pub seconds: i64,
    pub microseconds: i64,
    pub id: [u8; 8],
    pub pid: c_int,
    pub user: [u8; 32],
    pub line: [u8; 16],
    pub host: [u8; 128],
}

#[repr(C)]
pub struct BrokenTime {
    pub fields: [c_int; 9],
    pub offset: i64,
    pub zone: *const c_char,
}

#[repr(C)]
pub struct Passwd {
    pub name: *mut c_char,
    pub passwd: *mut c_char,
    pub uid: u32,
    pub gid: u32,
    pub change: i64,
    pub class: *mut c_char,
    pub gecos: *mut c_char,
    pub dir: *mut c_char,
    pub shell: *mut c_char,
    pub expire: i64,
    pub fields: c_int,
}

#[repr(C)]
pub struct Group {
    pub name: *mut c_char,
    pub passwd: *mut c_char,
    pub gid: u32,
    pub members: *mut *mut c_char,
}

pub const SYS_NMLN: usize = 256;

#[repr(C)]
pub struct Utsname {
    pub sysname: [c_char; SYS_NMLN],
    pub nodename: [c_char; SYS_NMLN],
    pub release: [c_char; SYS_NMLN],
    pub version: [c_char; SYS_NMLN],
    pub machine: [c_char; SYS_NMLN],
}

#[repr(C)]
#[derive(Default)]
pub struct Rlimit {
    pub current: u64,
    pub maximum: u64,
}

#[repr(C)]
#[derive(Default)]
pub struct Tms {
    pub user: i64,
    pub system: i64,
    pub children_user: i64,
    pub children_system: i64,
}

pub const CLK_TCK: u64 = 100;

pub const KS_LISTEN: c_int = 1;

#[repr(C, align(8))]
pub struct SockaddrStorage(pub [u8; 128]);

#[repr(C)]
pub struct KinfoSocket {
    pub family: c_int,
    pub kind: c_int,
    pub state: c_int,
    pub received: c_uint,
    pub unsent: c_uint,
    pub local: SockaddrStorage,
    pub remote: SockaddrStorage,
}

unsafe extern "C" {
    pub fn getrlimit(resource: c_int, out: *mut Rlimit) -> c_int;
    pub fn setrlimit(resource: c_int, new: *const Rlimit) -> c_int;
    pub fn times(out: *mut Tms) -> i64;
    pub fn __error() -> *mut c_int;
    pub fn read(fd: c_int, buf: *mut c_void, count: usize) -> isize;
    pub fn write(fd: c_int, buf: *const c_void, count: usize) -> isize;
    pub fn close(fd: c_int) -> c_int;
    pub fn dup2(from: c_int, to: c_int) -> c_int;
    pub fn fcntl(fd: c_int, command: c_int, ...) -> c_int;
    pub fn pledge(promises: *const c_char, execpromises: *const c_char) -> c_int;
    pub fn unveil(path: *const c_char, permissions: *const c_char) -> c_int;
    pub fn pipe2(fds: *mut c_int, flags: c_int) -> c_int;
    pub fn open(path: *const c_char, flags: c_int, ...) -> c_int;
    pub fn lseek(fd: c_int, offset: i64, whence: c_int) -> i64;
    pub fn ioctl(fd: c_int, request: c_ulong, ...) -> c_int;
    pub fn isatty(fd: c_int) -> c_int;
    pub fn access(path: *const c_char, mode: c_int) -> c_int;
    pub fn mkfifo(path: *const c_char, mode: Mode) -> c_int;
    pub fn chdir(path: *const c_char) -> c_int;
    pub fn umask(mask: Mode) -> Mode;

    pub fn posix_spawn(
        pid: *mut Pid,
        path: *const c_char,
        actions: *const FileActions,
        attr: *const SpawnAttr,
        argv: *const *const c_char,
        envp: *const *const c_char,
    ) -> c_int;
    pub fn posix_spawn_file_actions_init(actions: *mut FileActions) -> c_int;
    pub fn posix_spawn_file_actions_destroy(actions: *mut FileActions) -> c_int;
    pub fn posix_spawn_file_actions_adddup2(actions: *mut FileActions, from: c_int, to: c_int) -> c_int;
    pub fn posix_spawn_file_actions_addclose(actions: *mut FileActions, fd: c_int) -> c_int;
    pub fn posix_spawn_file_actions_addchdir(actions: *mut FileActions, path: *const c_char) -> c_int;
    pub fn posix_spawnattr_init(attr: *mut SpawnAttr) -> c_int;
    pub fn posix_spawnattr_destroy(attr: *mut SpawnAttr) -> c_int;
    pub fn posix_spawnattr_setflags(attr: *mut SpawnAttr, flags: i16) -> c_int;
    pub fn posix_spawnattr_setpgroup(attr: *mut SpawnAttr, group: Pid) -> c_int;
    pub fn posix_spawnattr_setsigdefault(attr: *mut SpawnAttr, set: *const SigSet) -> c_int;
    pub fn execve(path: *const c_char, argv: *const *const c_char, envp: *const *const c_char) -> c_int;

    pub fn waitpid(pid: Pid, status: *mut c_int, options: c_int) -> Pid;
    pub fn getpriority(which: c_int, who: c_int) -> c_int;
    pub fn setpriority(which: c_int, who: c_int, niceness: c_int) -> c_int;
    pub fn kill(pid: Pid, number: c_int) -> c_int;
    pub fn killpg(group: Pid, number: c_int) -> c_int;
    pub fn getpid() -> Pid;
    pub fn getppid() -> Pid;
    pub fn getpgrp() -> Pid;
    pub fn setpgid(pid: Pid, group: Pid) -> c_int;
    pub fn setsid() -> Pid;
    pub fn flock(fd: c_int, operation: c_int) -> c_int;
    pub fn getsid(pid: Pid) -> Pid;
    pub fn openlog(ident: *const c_char, options: c_int, facility: c_int);
    pub fn hxseat_give(user: u32) -> c_int;
    pub fn hxseat_shell(process: Pid) -> c_int;
    pub fn hxwlan_scan() -> c_int;
    pub fn hxwlan_network(position: c_uint, out: *mut crate::wireless::NetworkRecord) -> c_int;
    pub fn hxwlan_state(out: *mut crate::wireless::StateRecord) -> c_int;
    pub fn hxwlan_join(name: *const c_void, length: usize, passphrase: *const c_char) -> c_int;
    pub fn hxwlan_leave() -> c_int;
    pub fn hxwlan_known(position: c_uint, out: *mut crate::wireless::KnownRecord) -> c_int;
    pub fn hxwlan_remember(network: *const crate::wireless::KnownRecord) -> c_int;
    pub fn hxwlan_forget(name: *const c_void, length: usize) -> c_int;
    pub fn hxwlan_wait() -> c_int;
    pub fn hxswap_usage(out: *mut crate::swap::Usage) -> c_int;
    pub fn hxswap_room() -> i64;
    pub fn hxswap_create(mebibytes: u64) -> c_int;
    pub fn hxsetup_disks() -> c_int;
    pub fn hxsetup_target(disk: c_int, out: *mut crate::setup::Target) -> c_int;
    pub fn hxsetup_claim(disk: c_int) -> c_int;
    pub fn hxsetup_read(disk: c_int, out: *mut c_void, size: usize, first: u64) -> isize;
    pub fn hxsetup_write(disk: c_int, data: *const c_void, size: usize, first: u64) -> isize;
    pub fn hxsetup_flush(disk: c_int) -> c_int;
    pub fn hxslot_active() -> c_int;
    pub fn hxslot_switch() -> c_int;
    pub fn hxslot_capacity(part: c_int) -> i64;
    pub fn hxslot_read(part: c_int, out: *mut c_void, size: usize, offset: i64) -> isize;
    pub fn hxslot_write(part: c_int, data: *const c_void, size: usize, offset: i64) -> isize;
    pub fn hxslot_finish(part: c_int, length: i64) -> c_int;
    pub fn hxslot_lock_read(keyhole: c_int, out: *mut c_void, size: usize) -> isize;
    pub fn hxslot_lock_write(keyhole: c_int, lock: *const c_void, size: usize) -> c_int;
    pub fn hxslot_lock_forget() -> c_int;
    pub fn getentropy(out: *mut c_void, size: usize) -> c_int;
    pub fn syslog(priority: c_int, format: *const c_char, ...);
    pub fn _exit(code: c_int) -> !;

    pub fn sigaction(number: c_int, action: *const SigAction, old: *mut SigAction) -> c_int;
    pub fn sigemptyset(set: *mut SigSet) -> c_int;
    pub fn sigaddset(set: *mut SigSet, number: c_int) -> c_int;

    pub fn tcgetattr(fd: c_int, out: *mut Termios) -> c_int;
    pub fn tcsetattr(fd: c_int, action: c_int, from: *const Termios) -> c_int;
    pub fn tcgetpgrp(fd: c_int) -> Pid;
    pub fn tcsetpgrp(fd: c_int, group: Pid) -> c_int;

    pub fn getuid() -> u32;
    pub fn geteuid() -> u32;
    pub fn getgid() -> u32;
    pub fn getegid() -> u32;
    pub fn getgroups(size: c_int, list: *mut u32) -> c_int;
    pub fn setuid(uid: u32) -> c_int;
    pub fn setgid(gid: u32) -> c_int;
    pub fn initgroups(name: *const c_char, gid: u32) -> c_int;
    pub fn crypt_checkpass(pass: *const c_char, goodhash: *const c_char) -> c_int;
    pub fn crypt_newhash(pass: *const c_char, pref: *const c_char, hash: *mut c_char, size: usize) -> c_int;
    pub fn getpwnam(name: *const c_char) -> *mut Passwd;
    pub fn getpwuid(uid: u32) -> *mut Passwd;
    pub fn getgrouplist(name: *const c_char, base: u32, groups: *mut u32, count: *mut c_int) -> c_int;
    pub fn getgrnam(name: *const c_char) -> *mut Group;
    pub fn getgrgid(gid: u32) -> *mut Group;
    pub fn ttyname(fd: c_int) -> *mut c_char;
    pub fn setutxdb(database: c_int, path: *const c_char) -> c_int;
    pub fn endutxent();
    pub fn getutxent() -> *mut SessionRecord;
    pub fn pututxline(record: *const SessionRecord) -> *mut SessionRecord;
    pub fn localtime_r(when: *const i64, out: *mut BrokenTime) -> *mut BrokenTime;
    pub fn strftime(out: *mut c_char, size: usize, format: *const c_char, time: *const BrokenTime) -> usize;
    pub fn setpwent();
    pub fn getpwent() -> *mut Passwd;
    pub fn endpwent();

    pub fn uname(out: *mut Utsname) -> c_int;
    pub fn poll(fds: *mut PollFd, count: c_uint, timeout: c_int) -> c_int;
    pub fn socket(family: c_int, kind: c_int, protocol: c_int) -> c_int;
    pub fn connect(fd: c_int, address: *const c_void, length: c_uint) -> c_int;
    pub fn setsockopt(fd: c_int, level: c_int, name: c_int, value: *const c_void, length: c_uint) -> c_int;
    pub fn getifaddrs(out: *mut *mut IfAddrs) -> c_int;
    pub fn freeifaddrs(list: *mut IfAddrs);
    pub fn sysctl(
        name: *const c_int,
        count: c_uint,
        old: *mut c_void,
        old_length: *mut usize,
        new: *const c_void,
        new_length: usize,
    ) -> c_int;
    pub fn sysctlbyname(
        name: *const c_char,
        old: *mut core::ffi::c_void,
        old_len: *mut usize,
        new: *const core::ffi::c_void,
        new_len: usize,
    ) -> c_int;
    pub fn sync();
    pub fn sysconf(name: c_int) -> c_long;
    pub fn pathconf(path: *const c_char, name: c_int) -> c_long;
    pub fn confstr(name: c_int, out: *mut c_char, size: usize) -> usize;
    pub fn getloadavg(out: *mut f64, count: c_int) -> c_int;
    pub fn statfs(path: *const c_char, out: *mut Statfs) -> c_int;
    pub fn getfsstat(out: *mut Statfs, bytes: c_long, mode: c_int) -> c_int;
    pub fn sethostname(name: *const c_char, length: c_int) -> c_int;
    pub fn reboot(howto: c_int) -> c_int;
    pub fn clock_gettime(clock: c_int, out: *mut TimeSpec) -> c_int;
    pub fn clock_settime(clock: c_int, wanted: *const TimeSpec) -> c_int;
    pub fn strsignal(number: c_int) -> *const c_char;
}

#[repr(C)]
#[derive(Default)]
pub struct TimeSpec {
    pub seconds: i64,
    pub nanoseconds: c_long,
}
