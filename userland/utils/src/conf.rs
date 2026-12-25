use hxposix::system;

use crate::util::{Flags, Status, Tool};

const PORTABLE_PATH: usize = 256;
const PORTABLE_NAME: usize = 14;

const SYSTEM: &[(&str, i32)] = &[
    ("AIO_LISTIO_MAX", 42),
    ("AIO_MAX", 43),
    ("AIO_PRIO_DELTA_MAX", 44),
    ("ARG_MAX", 1),
    ("ATEXIT_MAX", 107),
    ("AVPHYS_PAGES", 122),
    ("BC_BASE_MAX", 9),
    ("BC_DIM_MAX", 10),
    ("BC_SCALE_MAX", 11),
    ("BC_STRING_MAX", 12),
    ("CHILD_MAX", 2),
    ("CLK_TCK", 3),
    ("COLL_WEIGHTS_MAX", 13),
    ("DELAYTIMER_MAX", 45),
    ("EXPR_NEST_MAX", 14),
    ("GETGR_R_SIZE_MAX", 70),
    ("GETPW_R_SIZE_MAX", 71),
    ("HOST_NAME_MAX", 72),
    ("IOV_MAX", 56),
    ("LINE_MAX", 15),
    ("LOGIN_NAME_MAX", 73),
    ("MQ_OPEN_MAX", 46),
    ("MQ_PRIO_MAX", 75),
    ("NGROUPS_MAX", 4),
    ("NPROCESSORS_CONF", 57),
    ("NPROCESSORS_ONLN", 58),
    ("OPEN_MAX", 5),
    ("PAGESIZE", 47),
    ("PAGE_SIZE", 47),
    ("PHYS_PAGES", 121),
    ("POSIX2_CHAR_TERM", 20),
    ("POSIX2_C_BIND", 18),
    ("POSIX2_C_DEV", 19),
    ("POSIX2_FORT_DEV", 21),
    ("POSIX2_FORT_RUN", 22),
    ("POSIX2_LOCALEDEF", 23),
    ("POSIX2_PBS", 59),
    ("POSIX2_PBS_ACCOUNTING", 60),
    ("POSIX2_PBS_CHECKPOINT", 61),
    ("POSIX2_PBS_LOCATE", 62),
    ("POSIX2_PBS_MESSAGE", 63),
    ("POSIX2_PBS_TRACK", 64),
    ("POSIX2_SW_DEV", 24),
    ("POSIX2_UPE", 25),
    ("POSIX2_VERSION", 17),
    ("PTHREAD_DESTRUCTOR_ITERATIONS", 85),
    ("PTHREAD_KEYS_MAX", 86),
    ("PTHREAD_STACK_MIN", 93),
    ("PTHREAD_THREADS_MAX", 94),
    ("RE_DUP_MAX", 16),
    ("RTSIG_MAX", 48),
    ("SEM_NSEMS_MAX", 49),
    ("SEM_VALUE_MAX", 50),
    ("SIGQUEUE_MAX", 51),
    ("STREAM_MAX", 26),
    ("SYMLOOP_MAX", 120),
    ("TIMER_MAX", 52),
    ("TTY_NAME_MAX", 101),
    ("TZNAME_MAX", 27),
    ("_NPROCESSORS_CONF", 57),
    ("_NPROCESSORS_ONLN", 58),
    ("_POSIX_ADVISORY_INFO", 65),
    ("_POSIX_ASYNCHRONOUS_IO", 28),
    ("_POSIX_BARRIERS", 66),
    ("_POSIX_CLOCK_SELECTION", 67),
    ("_POSIX_CPUTIME", 68),
    ("_POSIX_FILE_LOCKING", 69),
    ("_POSIX_FSYNC", 38),
    ("_POSIX_IPV6", 118),
    ("_POSIX_JOB_CONTROL", 6),
    ("_POSIX_MAPPED_FILES", 29),
    ("_POSIX_MEMLOCK", 30),
    ("_POSIX_MEMLOCK_RANGE", 31),
    ("_POSIX_MEMORY_PROTECTION", 32),
    ("_POSIX_MESSAGE_PASSING", 33),
    ("_POSIX_MONOTONIC_CLOCK", 74),
    ("_POSIX_PRIORITIZED_IO", 34),
    ("_POSIX_PRIORITY_SCHEDULING", 35),
    ("_POSIX_RAW_SOCKETS", 119),
    ("_POSIX_READER_WRITER_LOCKS", 76),
    ("_POSIX_REALTIME_SIGNALS", 36),
    ("_POSIX_REGEXP", 77),
    ("_POSIX_SAVED_IDS", 7),
    ("_POSIX_SEMAPHORES", 37),
    ("_POSIX_SHARED_MEMORY_OBJECTS", 39),
    ("_POSIX_SHELL", 78),
    ("_POSIX_SPAWN", 79),
    ("_POSIX_SPIN_LOCKS", 80),
    ("_POSIX_SPORADIC_SERVER", 81),
    ("_POSIX_SYNCHRONIZED_IO", 40),
    ("_POSIX_THREADS", 96),
    ("_POSIX_THREAD_ATTR_STACKADDR", 82),
    ("_POSIX_THREAD_ATTR_STACKSIZE", 83),
    ("_POSIX_THREAD_CPUTIME", 84),
    ("_POSIX_THREAD_PRIORITY_SCHEDULING", 89),
    ("_POSIX_THREAD_PRIO_INHERIT", 87),
    ("_POSIX_THREAD_PRIO_PROTECT", 88),
    ("_POSIX_THREAD_PROCESS_SHARED", 90),
    ("_POSIX_THREAD_SAFE_FUNCTIONS", 91),
    ("_POSIX_THREAD_SPORADIC_SERVER", 92),
    ("_POSIX_TIMEOUTS", 95),
    ("_POSIX_TIMERS", 41),
    ("_POSIX_TRACE", 97),
    ("_POSIX_TRACE_EVENT_FILTER", 98),
    ("_POSIX_TRACE_INHERIT", 99),
    ("_POSIX_TRACE_LOG", 100),
    ("_POSIX_TYPED_MEMORY_OBJECTS", 102),
    ("_POSIX_V6_ILP32_OFF32", 103),
    ("_POSIX_V6_ILP32_OFFBIG", 104),
    ("_POSIX_V6_LP64_OFF64", 105),
    ("_POSIX_V6_LPBIG_OFFBIG", 106),
    ("_POSIX_VERSION", 8),
    ("_XOPEN_CRYPT", 108),
    ("_XOPEN_ENH_I18N", 109),
    ("_XOPEN_LEGACY", 110),
    ("_XOPEN_REALTIME", 111),
    ("_XOPEN_REALTIME_THREADS", 112),
    ("_XOPEN_SHM", 113),
    ("_XOPEN_STREAMS", 114),
    ("_XOPEN_UNIX", 115),
    ("_XOPEN_VERSION", 116),
    ("_XOPEN_XCU_VERSION", 117),
];

const PATHS: &[(&str, i32)] = &[
    ("LINK_MAX", 1),
    ("MAX_CANON", 2),
    ("MAX_INPUT", 3),
    ("NAME_MAX", 4),
    ("PATH_MAX", 5),
    ("PIPE_BUF", 6),
    ("_POSIX_CHOWN_RESTRICTED", 7),
    ("_POSIX_NO_TRUNC", 8),
    ("_POSIX_VDISABLE", 9),
    ("FILESIZEBITS", 12),
];

const TEXTS: &[(&str, i32)] = &[
    ("PATH", 1),
    ("V7_ENV", 2),
    ("POSIX_V7_LP64_OFF64_CFLAGS", 3),
    ("POSIX_V7_LP64_OFF64_LDFLAGS", 4),
    ("POSIX_V7_LP64_OFF64_LIBS", 5),
    ("POSIX_V7_WIDTH_RESTRICTED_ENVS", 6),
];

const COMPILED: &[(&str, i64)] = &[
    ("CHAR_BIT", 8),
    ("INT_MAX", 2147483647),
    ("LONG_BIT", 64),
    ("SSIZE_MAX", 9223372036854775807),
    ("UID_MAX", 4294967295),
    ("WORD_BIT", 32),
];

fn find<T: Copy>(table: &[(&str, T)], name: &str) -> Option<T> {
    table.iter().find(|(known, _)| *known == name).map(|&(_, value)| value)
}

fn shown(value: Option<i64>) -> String {
    value.map_or_else(|| "undefined".to_string(), |v| v.to_string())
}

fn system_value(name: &str) -> Option<hxposix::Result<String>> {
    if let Some(text) = find(TEXTS, name) {
        return Some(system::configuration_text(text));
    }
    if let Some(value) = find(COMPILED, name) {
        return Some(Ok(value.to_string()));
    }
    find(SYSTEM, name).map(|variable| system::limit(variable).map(shown))
}

fn print_all(tool: &mut Tool, path: &str) {
    let names = SYSTEM.iter().chain(TEXTS).map(|(name, _)| name);
    for name in names {
        if let Some(Ok(value)) = system_value(name) {
            println!("{name}: {value}");
        }
    }
    for &(name, variable) in PATHS {
        match system::path_limit(path, variable) {
            Ok(value) => println!("{name}: {}", shown(value)),
            Err(e) => tool.warn(format!("{path}: {}", e.describe())),
        }
    }
}

pub fn getconf(tool: &mut Tool, args: &[String]) -> Status {
    const USAGE: &str = "[-v specification] variable [path] | -a [path]";
    let flags = match Flags::parse(args, "av:") {
        Ok(flags) => flags,
        Err(_) => return tool.usage(USAGE),
    };
    let found = match (flags.has('a'), flags.operands.as_slice()) {
        (true, []) => {
            print_all(tool, "/");
            return tool.status;
        }
        (true, [path]) => {
            print_all(tool, path);
            return tool.status;
        }
        (false, [name]) => system_value(name),
        (false, [name, path]) => find(PATHS, name).map(|variable| system::path_limit(path, variable).map(shown)),
        _ => return tool.usage(USAGE),
    };
    match found {
        Some(Ok(value)) => println!("{value}"),
        Some(Err(e)) => tool.warn(e.describe()),
        None => tool.warn(format!("{}: unknown variable", flags.operands[0])),
    }
    tool.status
}

fn is_portable(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-' | '/')
}

fn path_limit(name: &str, otherwise: usize) -> usize {
    let limit = find(PATHS, name).and_then(|variable| system::path_limit("/", variable).ok().flatten());
    limit.and_then(|v| usize::try_from(v).ok()).unwrap_or(otherwise)
}

fn problem(path: &str, portable: bool, careful: bool) -> Option<String> {
    let names = || path.split('/').filter(|name| !name.is_empty());
    if careful && path.is_empty() {
        return Some("empty path".to_string());
    }
    if careful && let Some(name) = names().find(|name| name.starts_with('-')) {
        return Some(format!("{path}: {name} begins with a hyphen"));
    }
    if portable && let Some(c) = path.chars().find(|&c| !is_portable(c)) {
        return Some(format!("{path}: contains non-portable character {c:?}"));
    }
    let (longest_path, longest_name) = match portable {
        true => (PORTABLE_PATH, PORTABLE_NAME),
        false => (
            path_limit("PATH_MAX", PORTABLE_PATH),
            path_limit("NAME_MAX", PORTABLE_NAME),
        ),
    };
    if path.len() >= longest_path {
        return Some(format!("{path}: path is longer than {longest_path} bytes"));
    }
    if let Some(name) = names().find(|name| name.len() > longest_name) {
        return Some(format!("{path}: {name} is longer than {longest_name} bytes"));
    }
    match std::fs::symlink_metadata(path) {
        Err(e) if !portable && !matches!(e.kind(), std::io::ErrorKind::NotFound) => {
            Some(format!("{path}: {}", crate::util::describe(&e)))
        }
        _ => None,
    }
}

pub fn pathchk(tool: &mut Tool, args: &[String]) -> Status {
    let flags = match Flags::parse(args, "pP") {
        Ok(flags) if !flags.operands.is_empty() => flags,
        _ => return tool.usage("[-pP] path ..."),
    };
    for path in &flags.operands {
        if let Some(text) = problem(path, flags.has('p'), flags.has('P')) {
            tool.warn(text);
        }
    }
    tool.status
}
