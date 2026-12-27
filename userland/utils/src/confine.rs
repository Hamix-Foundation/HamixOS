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

fn promises(tool: &str) -> Option<&'static str> {
    let kinds = [
        (SILENT, "stdio"),
        (READERS, "stdio rpath tty"),
        (WRITERS, "stdio rpath wpath cpath dpath fattr chown getpw tty"),
        (ACCOUNT_READERS, "stdio rpath getpw"),
    ];
    kinds
        .into_iter()
        .find(|(tools, _)| tools.contains(&tool))
        .map(|(_, promises)| promises)
}

pub fn restrict(tool: &str) -> hxposix::Result<()> {
    promises(tool).map_or(Ok(()), hxposix::confine::pledge)
}
