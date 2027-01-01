use crate::{Bytes, Cap};

pub const HOST_NAME_BYTES: usize = 64;
pub const SERVICE: &str = "/svc/proc";
pub const DEFAULT_HOST_NAME: &str = "hamixos";
pub const USER_PROCESSES: usize = 256;
pub const PATH_BYTES: usize = 64;
pub const ARGS_BYTES: usize = 512;
pub const ANY_CHILD: u64 = 0;
pub const SELF: u64 = 0;
pub const NEW_GROUP: u64 = 0;
pub const SAME_GROUP: u64 = u64::MAX;
pub const STAGE_BYTES: usize = 768;
pub const LAUNCH_BYTES: usize = 256 * 1024;
pub use crate::cred::{Credentials, KEEP_ID, MAX_GROUPS, ROOT_ID};
pub const EXITED: u8 = 0;
pub const FAULTED: u8 = 1;
pub const KILLED: u8 = 2;
pub const SIGNALED: u8 = 3;
pub const STOPPED: u8 = 4;
pub const CONTINUED: u8 = 5;
pub const SENT: u8 = 6;
pub const QUEUED: u8 = 7;
pub const NO_SENDER: u64 = 0;
pub const RUNNING_AGAIN: u8 = 0;
pub const REPORT_STOPPED: u8 = 1;
pub const REPORT_CONTINUED: u8 = 2;
pub const REPORT_ENDED: u8 = 4;
pub const STDIN: &str = "/fd/0";
pub const STDOUT: &str = "/fd/1";
pub const STDERR: &str = "/fd/2";
pub const STDIO: [&str; 3] = [STDIN, STDOUT, STDERR];
pub const FILES: &str = "/proc/files";
pub const MAX_FILES: usize = 1024;

pub mod signal {
    pub const SIGHUP: u8 = 1;
    pub const SIGINT: u8 = 2;
    pub const SIGQUIT: u8 = 3;
    pub const SIGILL: u8 = 4;
    pub const SIGTRAP: u8 = 5;
    pub const SIGABRT: u8 = 6;
    pub const SIGEMT: u8 = 7;
    pub const SIGFPE: u8 = 8;
    pub const SIGKILL: u8 = 9;
    pub const SIGBUS: u8 = 10;
    pub const SIGSEGV: u8 = 11;
    pub const SIGSYS: u8 = 12;
    pub const SIGPIPE: u8 = 13;
    pub const SIGALRM: u8 = 14;
    pub const SIGTERM: u8 = 15;
    pub const SIGURG: u8 = 16;
    pub const SIGSTOP: u8 = 17;
    pub const SIGTSTP: u8 = 18;
    pub const SIGCONT: u8 = 19;
    pub const SIGCHLD: u8 = 20;
    pub const SIGTTIN: u8 = 21;
    pub const SIGTTOU: u8 = 22;
    pub const SIGIO: u8 = 23;
    pub const SIGXCPU: u8 = 24;
    pub const SIGXFSZ: u8 = 25;
    pub const SIGVTALRM: u8 = 26;
    pub const SIGPROF: u8 = 27;
    pub const SIGWINCH: u8 = 28;
    pub const SIGINFO: u8 = 29;
    pub const SIGUSR1: u8 = 30;
    pub const SIGUSR2: u8 = 31;
    pub const LAST: u8 = 31;

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub enum Default {
        Terminate,
        Ignore,
        Stop,
        Continue,
    }

    pub fn is_valid(number: u8) -> bool {
        (1..=LAST).contains(&number)
    }

    pub fn bit(number: u8) -> u64 {
        1 << number
    }

    #[cfg(target_os = "hamixos")]
    pub fn of_fault(kind: hxrt::fault::Kind) -> u8 {
        use hxrt::fault::Kind;
        match kind {
            Kind::Memory => SIGSEGV,
            Kind::Alignment => SIGBUS,
            Kind::Arithmetic => SIGFPE,
            Kind::Instruction => SIGILL,
            Kind::Breakpoint => SIGTRAP,
            Kind::SystemCall => SIGSYS,
        }
    }

    pub fn default_action(number: u8) -> Default {
        match number {
            SIGURG | SIGCHLD | SIGIO | SIGWINCH | SIGINFO => Default::Ignore,
            SIGSTOP | SIGTSTP | SIGTTIN | SIGTTOU => Default::Stop,
            SIGCONT => Default::Continue,
            _ => Default::Terminate,
        }
    }
}

crate::structure! {
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub struct Exit {
        pub pid: u64,
        pub how: u8,
        pub code: i64,
    }
}

crate::structure! {
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub struct Inherited {
        pub fd: u32,
        pub status: u32,
    }
}

crate::structure! {
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub struct ReceivedSignal {
        pub number: u8,
        pub how: u8,
        pub pid: u64,
        pub uid: u32,
        pub code: i64,
        pub more: bool,
    }
}

crate::structure! {
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub struct ChildReport {
        pub pid: u64,
        pub how: u8,
        pub code: i64,
        pub uid: u32,
        pub cpu_us: u64,
    }
}

pub const NAME_BYTES: usize = 32;
pub const STATE_RUNNING: u8 = 0;
pub const STATE_STOPPED: u8 = 1;
pub const STATE_ZOMBIE: u8 = 2;

crate::structure! {
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub struct System {
        pub model: Bytes<{ crate::root::MODEL_BYTES }>,
        pub cpus: u32,
        pub memory_total: u64,
        pub memory_used: u64,
        pub processes: u32,
        pub uptime_ns: u64,
    }
}

crate::structure! {
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub struct ProcessInfo {
        pub pid: u64,
        pub parent: u64,
        pub group: u64,
        pub session: u64,
        pub uid: u32,
        pub gid: u32,
        pub state: u8,
        pub memory: u64,
        pub cpu_us: u64,
        pub name: Bytes<NAME_BYTES>,
    }
}

crate::structure! {
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub struct CpuLoad {
        pub busy_us: u64,
        pub idle_us: u64,
    }
}

crate::structure! {
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub struct LoadAverage {
        pub one: u32,
        pub five: u32,
        pub fifteen: u32,
    }
}

pub const CONSOLE_TERMINAL: u32 = u32::MAX;

pub const NICE_PROCESS: u8 = 0;
pub const NICE_GROUP: u8 = 1;
pub const NICE_USER: u8 = 2;
pub const KINDEST: i32 = 20;
pub const LEAST_KIND: i32 = -20;

pub const LOAD_SCALE: u32 = 2048;

pub const MEMORY_PLENTY: u8 = 0;
pub const MEMORY_LOW: u8 = 1;
pub const MEMORY_WANTED: u8 = 2;

pub const MIN_MEMORY_BITS: u8 = 12;
pub const MAX_MEMORY_BITS: u8 = 26;

#[cfg(target_os = "hamixos")]
pub fn grow_from_parent() {
    use crate::Request;
    if let Some(start) = hxrt::start_info() {
        hxrt::space::set_memory_source(hxrt::space::MemorySource {
            endpoint: start.parent,
            ordinal: msg::memory::ORDINAL,
            reply: crate::REPLY,
        });
    }
}

crate::protocol! {
    name "hxproc";
    version (2, 17);
    errors {
        NotFound = 1,
        BadImage = 2,
        NoMemory = 3,
        NoChild = 4,
        NotAProcess = 5,
        BadArguments = 6,
        BadSignal = 7,
        Unsupported = 8,
        NotPermitted = 9,
        NoAccess = 10,
        TooLong = 11,
        TooManyProcesses = 12,
    }
    messages {
        16 spawn(path: Bytes<PATH_BYTES>, args: Bytes<ARGS_BYTES>) -> u64;
        17 wait(pid: u64) -> Option<Exit>;
        18 notify(signal: Cap) -> ();
        19 kill(pid: u64) -> ();
        20 getpid() -> u64;
        21 getppid() -> u64;
        22 spawn_io(path: Bytes<PATH_BYTES>, args: Bytes<ARGS_BYTES>, stdio: [Option<Cap>; 3]) -> u64;
        23 signal(pid: u64, number: u8) -> ();
        24 receive_signals(signal: Cap) -> ();
        25 take_signals() -> u64;
        26 terminate(number: u8) -> ();
        27 set_group(pid: u64, group: u64) -> ();
        28 group_of(pid: u64) -> u64;
        29 new_session() -> u64;
        30 session_of(pid: u64) -> u64;
        31 signal_group(group: u64, number: u8) -> ();
        32 wait_group(group: u64) -> Option<Exit>;
        33 spawn_job(path: Bytes<PATH_BYTES>, args: Bytes<ARGS_BYTES>, stdio: [Option<Cap>; 3], group: u64) -> u64;
        34 session_signaler() -> Cap;
        35 stage(part: Bytes<STAGE_BYTES>, first: bool) -> ();
        36 spawn_staged(path: Bytes<PATH_BYTES>, stdio: [Option<Cap>; 3], group: u64, argc: u32) -> u64;
        37 credentials() -> Credentials;
        38 set_user_ids(real: u32, effective: u32, saved: u32) -> ();
        39 set_group_ids(real: u32, effective: u32, saved: u32) -> ();
        40 set_groups(count: u8, groups: [u32; MAX_GROUPS]) -> ();
        41 stage_directory(directory: Cap) -> ();
        42 report_stop(number: u8) -> ();
        43 wait_event(pid: u64, group: bool, report: u8) -> Option<Exit>;
        44 exec_staged(path: Bytes<PATH_BYTES>, stdio: [Option<Cap>; 3], argc: u32) -> ();
        45 stage_file(file: Inherited, handle: Cap) -> ();
        46 take_file() -> (Cap, Inherited);
        47 report_child_stops(report: bool) -> ();
        48 memory(size_bits: u8) -> Cap;
        49 stage_inheritance(ignored_signals: u64, blocked_signals: u64, umask: u16) -> ();
        50 system() -> System;
        51 process(index: u32) -> Option<ProcessInfo>;
        52 cpu_load(cpu: u32) -> Option<CpuLoad>;
        53 server(index: u32) -> Option<crate::root::ServerInfo>;
        54 take_signal() -> Option<ReceivedSignal>;
        55 fork_begin() -> (u64, Cap, Cap, Option<Cap>);
        56 fork_memory(size_bits: u8) -> Cap;
        57 fork_start(entry: u64, stack: u64, argument: u64, thread_pointer: u64) -> ();
        58 fork_abandon() -> ();
        59 report_child(pid: u64, group: bool, report: u8, keep: bool) -> Option<ChildReport>;
        60 children_usage() -> u64;
        61 discard_children(discard: bool) -> ();
        62 launch(stdio: [Option<Cap>; 3], group: u64, argc: u32) -> u64;
        63 replace(stdio: [Option<Cap>; 3], argc: u32) -> ();
        64 queue_signal(pid: u64, number: u8, value: i64) -> ();
        65 signal_all(number: u8) -> ();
        67 stage_limits(descriptors: u64, descriptor_ceiling: u64, cores: u64, core_ceiling: u64) -> ();
        68 host_name() -> Bytes<HOST_NAME_BYTES>;
        69 set_host_name(name: Bytes<HOST_NAME_BYTES>) -> ();
        70 set_clock(realtime_at_zero: i64) -> ();
        71 load_average() -> LoadAverage;
        72 pledge(own: Option<u32>, programs: Option<u32>) -> ();
        73 program_path(pid: u64) -> Bytes<STAGE_BYTES>;
        74 command_line(pid: u64, offset: u32) -> Bytes<STAGE_BYTES>;
        75 set_command_line(line: Bytes<STAGE_BYTES>) -> ();
        76 niceness(scope: u8, who: u64) -> i32;
        77 set_niceness(scope: u8, who: u64, value: i32) -> ();
        78 session_terminal() -> Option<u32>;
        79 set_session_terminal(number: u32) -> ();
        80 stage_program(program: Cap) -> ();
        81 lend_memory(size_bits: u8, id: u64, urgent: bool) -> Cap;
        82 reclaim_memory(id: u64) -> ();
        83 memory_state() -> u8;
        84 energy() -> Option<u64>;
        66 watch_exit(pid: u64, waiter: u64, signal: Option<Cap>) -> Option<Exit>;
    }
}
