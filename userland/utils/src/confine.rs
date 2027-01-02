const SILENT: &[&str] = &[
    "basename", "dirname", "echo", "expr", "false", "printenv", "printf", "seq", "sleep", "true", "yes",
];

const READERS: &[&str] = &[
    "[",
    "cal",
    "cat",
    "cksum",
    "cmp",
    "comm",
    "cut",
    "diff",
    "du",
    "expand",
    "fold",
    "grep",
    "head",
    "join",
    "ls",
    "nl",
    "od",
    "paste",
    "pwd",
    "readlink",
    "realpath",
    "rev",
    "sha256",
    "sha256sum",
    "sha512",
    "sha512sum",
    "stat",
    "strings",
    "tail",
    "test",
    "tr",
    "tsort",
    "unexpand",
    "wc",
    "which",
];

const WRITERS: &[&str] = &[
    "chgrp", "chmod", "chown", "cp", "csplit", "link", "ln", "mkdir", "mktemp", "mv", "patch", "rm", "rmdir", "sed",
    "sort", "split", "tee", "touch", "uniq", "unlink",
];

const ACCOUNT_READERS: &[&str] = &["groups", "id", "whoami"];
const ENVIRONMENT_READERS: &[&str] = &["clear", "df", "mount", "more", "pathchk", "tty", "uname"];
const STATISTICS_READERS: &[&str] = &["getconf", "uptime"];
const SIGNALERS: &[&str] = &["kill", "renice"];
const DATA_WRITERS: &[&str] = &["dd", "install", "mkfifo", "tar"];
const LAUNCHERS: &[&str] = &["time", "xargs"];
const EDITORS: &[&str] = &["awk", "ex", "find", "vi"];
const NETWORK_READERS: &[&str] = &["ifconfig", "netstat"];
const NETWORK_TALKERS: &[&str] = &["ping", "sntp"];

fn promises(tool: &str) -> Option<&'static str> {
    let kinds = [
        (SILENT, "stdio"),
        (READERS, "stdio rpath tty"),
        (WRITERS, "stdio rpath wpath cpath dpath fattr chown getpw tty"),
        (ACCOUNT_READERS, "stdio rpath getpw"),
        (ENVIRONMENT_READERS, "stdio rpath tty"),
        (STATISTICS_READERS, "stdio rpath ps vminfo"),
        (SIGNALERS, "stdio rpath getpw proc"),
        (DATA_WRITERS, "stdio rpath wpath cpath dpath fattr chown getpw tty"),
        (LAUNCHERS, "stdio rpath tty proc exec"),
        (&["env"], "stdio rpath exec"),
        (&["nice"], "stdio rpath proc exec"),
        (&["nohup"], "stdio rpath wpath cpath tty exec"),
        (&["swapctl", "swapinfo"], "stdio"),
        (&["sync"], "stdio wpath"),
        (EDITORS, "stdio rpath wpath cpath fattr getpw tty proc exec"),
        (NETWORK_READERS, "stdio rpath inet"),
        (&["ping"], "stdio rpath inet dns"),
        (&["sysctl"], "stdio rpath ps vminfo inet"),
        (&["sntp"], "stdio rpath inet dns settime"),
        (&["date"], "stdio rpath settime"),
        (&["hxctl"], "stdio rpath unix"),
        (&["logger"], "stdio rpath getpw unix"),
        (&["ps"], "stdio rpath getpw tty ps vminfo"),
    ];
    kinds
        .into_iter()
        .find(|(tools, _)| tools.contains(&tool))
        .map(|(_, promises)| promises)
}

fn by_arguments(tool: &str, args: &[String]) -> Option<&'static str> {
    let words: Vec<&str> = args.iter().map(String::as_str).collect();
    match (tool, words.as_slice()) {
        ("hostname", []) => Some("stdio"),
        ("halt" | "poweroff" | "reboot", []) => Some("stdio unix"),
        ("halt" | "poweroff" | "reboot", ["-q"]) => Some("stdio wpath unix"),
        ("wlanctl", [] | ["status" | "scan" | "leave"] | ["forget", _]) => Some("stdio inet"),
        ("wlanctl", ["join", _]) => Some("stdio tty inet"),
        ("wlanctl", ["keep"]) => Some("stdio rpath wpath cpath inet"),
        _ => None,
    }
}

pub fn restrict(tool: &str, args: &[String]) -> hxposix::Result<()> {
    if NETWORK_TALKERS.contains(&tool) {
        hxposix::confine::see_only_network_files()?;
    }
    promises(tool)
        .or_else(|| by_arguments(tool, args))
        .map_or(Ok(()), hxposix::confine::pledge)
}
