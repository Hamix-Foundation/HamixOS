#![no_std]
#![no_main]

extern crate alloc;

use alloc::sync::Arc;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicBool, Ordering};

use hxproto::cred::{Credentials, KEEP_ID, MAX_GROUPS};
use hxproto::transport::{BULK_BYTES, Bulk};
use hxproto::vfs::{
    self, APPEND, CREATE, Client, DIRECTORY, EXCLUSIVE, Error, IO_BYTES, KIND_CHARACTER, KIND_DIRECTORY, KIND_FIFO,
    KIND_FILE, KIND_SOCKET, KIND_SYMLINK, MAY_EXECUTE, MAY_READ, MAY_WRITE, NAME_BYTES, NOFOLLOW, PATH_BYTES,
    PIPE_BYTES, READ, READY_HANGUP, READY_READ, READY_WRITE, SEEK_CUR, SEEK_END, SEEK_SET, SHUT_WRITE, TRUNCATE, WRITE,
};
use hxproto::{Bytes, Cap};
use hxrt::ipc::{Endpoint, Notification};
use hxrt::sys::invoke::frame_address;
use hxrt::{println, sys, thread};

hxrt::main!(main);

const PASS: &str = "HXVFS-TEST: PASS";
const FAIL: &str = "HXVFS-TEST: FAIL";
const SERVICE: &str = "/svc/vfs";
const PATTERN: &str = "/etc/selftest/pattern";
const PATTERN_LEN: usize = 4099;
const PATTERN_SYMLINK: &str = "/etc/selftest/pattern-symlink";
const DIE_HANDLES: usize = 50;
const TOTAL_HANDLES: usize = 64;
const RECLAIM_HANDLES: usize = 40;
const RECLAIM_SECONDS: u64 = 60;
const DIE_FILE_BYTES: usize = 8192;
const PAGE: u64 = 4096;
const READY: &str = "/tmp/die-ready";
const TMP_FILES: usize = 64;
const RW: u32 = READ | WRITE;
const NEW: u32 = CREATE | EXCLUSIVE | READ | WRITE;
const SETTLE_YIELDS: usize = 2000;
const WINDOW_ATTEMPTS: usize = 16;
const SESSION_WINDOWS: usize = 4;
const STREAM_BYTES: usize = 64 * 1024;
const USER_ID: u32 = 1000;
const SECRET: &str = "/tmp/cred-secret";
const MINE: &str = "/tmp/cred-mine";
const LOCKED: &str = "/tmp/cred-locked";
const SEARCH: &str = "/tmp/cred-search";
const INSIDE: &str = "/tmp/cred-search/inside";

type Outcome = Result<(), ()>;
type Step = (&'static str, fn(&Client) -> Outcome);

macro_rules! check {
    ($cond:expr, $($arg:tt)*) => {
        if !$cond {
            println!("  check failed: {}", format_args!($($arg)*));
            return Err(());
        }
    };
}

fn pattern(i: usize) -> u8 {
    (i * 7 + i / 251) as u8
}

fn path(text: &str) -> Bytes<PATH_BYTES> {
    vfs::path(text).unwrap_or_default()
}

fn data(bytes: &[u8]) -> Bytes<IO_BYTES> {
    Bytes::from_slice(bytes).unwrap_or_default()
}

fn service() -> Option<Endpoint> {
    hxrt::lookup(SERVICE).map(Endpoint)
}

fn main() -> i32 {
    let Some(ep) = service() else {
        println!("hxvfs-test: no {SERVICE}");
        return 1;
    };
    let root = match vfs::attach(ep) {
        Ok(r) => r,
        Err(e) => {
            println!("hxvfs-test: attach: {e:?}");
            return 1;
        }
    };
    match hxrt::args().nth(1) {
        Some(b"die") => die(&root),
        None => full(root),
        Some(_) => {
            println!("hxvfs-test: unknown mode");
            1
        }
    }
}

fn die(root: &Client) -> i32 {
    let mut kept = Vec::new();
    for _ in 0..DIE_HANDLES - 4 {
        match root.open_path(PATTERN, READ, 0) {
            Ok(h) => kept.push(h),
            Err(e) => {
                println!("hxvfs-test die: open: {e:?}");
                return 1;
            }
        }
    }
    let Ok(file) = root.open_path("/tmp/die", NEW, 0o600) else {
        return 1;
    };
    let chunk = [0x5au8; IO_BYTES];
    let mut written = 0;
    while written < DIE_FILE_BYTES {
        match file.write(data(&chunk)) {
            Ok(n) => written += n as usize,
            Err(_) => return 1,
        }
    }
    if root.remove(path("/tmp/die"), false).is_err() {
        return 1;
    }
    kept.push(file);
    let Ok((reader, writer)) = root.open_pipe() else {
        return 1;
    };
    if writer.write(data(b"left in a pipe")).is_err() {
        return 1;
    }
    kept.push(reader);
    kept.push(writer);
    if root.open_path(READY, NEW, 0o600).and_then(Client::release).is_err() {
        return 1;
    }
    println!("hxvfs-test die: {} handles kept open", kept.len() + 1);
    0
}

fn full(root: Client) -> i32 {
    let steps: [Step; 22] = [
        ("wait", wait_for_die),
        ("sessions", sessions),
        ("initfs", initfs),
        ("windows", windows),
        ("paths", paths),
        ("refusals", refusals),
        ("readdir", readdir),
        ("tmpfs", tmpfs),
        ("descriptions", descriptions),
        ("directories", directories),
        ("symlinks", symlinks),
        ("devices", devices),
        ("ptys", ptys),
        ("pipes", pipes),
        ("blocking pipes", blocking_pipes),
        ("pipe stream", pipe_stream),
        ("socket pairs", socket_pairs),
        ("named sockets", named_sockets),
        ("claim", claim),
        ("credentials", credentials),
        ("quota", quota),
        ("reclaim", reclaim),
    ];
    let mut failed = 0;
    for (name, step) in steps {
        match step(&root) {
            Ok(()) => println!("hxvfs-test: {name} ok"),
            Err(()) => {
                println!("hxvfs-test: {name} FAILED");
                failed += 1;
            }
        }
    }
    if root.release().is_err() {
        println!("hxvfs-test: release of the root failed");
        failed += 1;
    }
    match failed {
        0 => {
            println!("{PASS}");
            0
        }
        _ => {
            println!("{FAIL}");
            1
        }
    }
}

fn wait_for_die(root: &Client) -> Outcome {
    let frequency = hxrt::start_info().map_or(0, |si| si.counter_frequency as u64);
    let deadline = sys::counter() + RECLAIM_SECONDS * frequency;
    loop {
        match root.stat_at(path(READY)) {
            Ok(_) => break,
            Err(Error::NotFound) if sys::counter() < deadline => sys::yield_now(),
            Err(e) => {
                println!("  {READY}: {e:?}");
                return Err(());
            }
        }
    }
    check!(root.remove(path(READY), false).is_ok(), "remove {READY}");
    Ok(())
}

fn sessions(root: &Client) -> Outcome {
    let ep = service().ok_or(())?;
    let raw = Client::connect(ep).map_err(|_| ())?;
    check!(raw.stat() == Err(Error::BadHandle), "stat on the service endpoint");
    check!(
        raw.open(path("/etc"), READ, 0) == Err(Error::BadHandle),
        "open on the service endpoint"
    );
    let other = vfs::attach(ep).map_err(|_| ())?;
    let a = other.stat().map_err(|_| ())?;
    let b = root.stat().map_err(|_| ())?;
    check!(a == b, "two sessions see the same root: {a:?} {b:?}");
    check!(a.kind == KIND_DIRECTORY, "root is a directory");
    let stale = other.endpoint();
    check!(other.release().is_ok(), "release of the second session");
    check!(Client::adopt(stale).stat().is_err(), "closed handle still answers");
    Ok(())
}

fn user(id: u32) -> Credentials {
    Credentials {
        uid: id,
        euid: id,
        suid: id,
        gid: id,
        egid: id,
        sgid: id,
        groups_len: 0,
        groups: [0; MAX_GROUPS],
    }
}

fn root_prepares(root: &Client) -> Outcome {
    let secret = root.open_path(SECRET, NEW, 0o600).map_err(|_| ())?;
    check!(secret.write(data(b"root only")).is_ok(), "write the secret");
    check!(secret.release().is_ok(), "close the secret");
    check!(root.make_dir(path(LOCKED), 0o755).is_ok(), "mkdir {LOCKED}");
    check!(root.make_dir(path(SEARCH), 0o711).is_ok(), "mkdir {SEARCH}");
    let inside = root.open_path(INSIDE, NEW, 0o644).map_err(|_| ())?;
    check!(inside.release().is_ok(), "close {INSIDE}");
    Ok(())
}

fn user_is_refused(user: &Client) -> Outcome {
    check!(
        user.open_path(SECRET, READ, 0).err() == Some(Error::PermissionDenied),
        "a user reads a 0600 root file"
    );
    check!(
        user.make_dir(path("/tmp/cred-locked/sub"), 0o755) == Err(Error::PermissionDenied),
        "mkdir in a 0755 root dir"
    );
    check!(
        user.remove(path(SECRET), false) == Err(Error::NotPermitted),
        "unlink in a sticky directory"
    );
    check!(
        user.change_mode(path(SECRET), 0o644) == Err(Error::NotPermitted),
        "chmod of a foreign file"
    );
    check!(
        user.access(path(SECRET), MAY_READ, false) == Err(Error::PermissionDenied),
        "access R_OK to the secret"
    );
    check!(
        user.access(path(PATTERN), MAY_WRITE, false) == Err(Error::ReadOnly),
        "access W_OK on initfs"
    );
    check!(
        user.access(path(PATTERN), MAY_READ, false).is_ok(),
        "access R_OK on initfs"
    );
    Ok(())
}

fn user_owns(user: &Client) -> Outcome {
    let mine = user.open_path(MINE, NEW, 0o640).map_err(|_| ())?;
    let st = mine.status().map_err(|_| ())?;
    check!(
        st.uid == USER_ID && st.gid == 0 && st.mode == 0o640,
        "a new file belongs to its creator {st:?}"
    );
    check!(mine.change_mode(path(""), 0o600).is_ok(), "fchmod by the owner");
    check!(
        user.change_owner(path(MINE), 0, KEEP_ID) == Err(Error::NotPermitted),
        "giving a file away"
    );
    check!(
        user.change_owner(path(MINE), KEEP_ID, USER_ID).is_ok(),
        "chgrp to an own group"
    );
    let st = mine.status().map_err(|_| ())?;
    check!(st.gid == USER_ID && st.mode == 0o600, "owner after chgrp {st:?}");
    check!(mine.release().is_ok(), "close {MINE}");
    check!(user.remove(path(MINE), false).is_ok(), "the owner removes its file");
    Ok(())
}

fn search_only(root: &Client, user: &Client) -> Outcome {
    check!(
        user.open_path(SEARCH, READ | DIRECTORY, 0).err() == Some(Error::PermissionDenied),
        "listing a 0711 directory"
    );
    check!(
        user.open_path(INSIDE, vfs::SEARCH, 0).err() == Some(Error::NotDirectory),
        "search-only open of a file"
    );
    let dir = user.open_path(SEARCH, vfs::SEARCH | DIRECTORY, 0).map_err(|_| ())?;
    check!(dir.read_dir(0) == Err(Error::NoAccess), "reading a search-only handle");
    check!(
        dir.stat_at(path("inside")).is_ok(),
        "lookup through a search-only handle"
    );
    check!(dir.release().is_ok(), "close the search-only handle");
    check!(root.change_mode(path(SEARCH), 0o700).is_ok(), "chmod 0700 by root");
    check!(
        user.stat_at(path(INSIDE)) == Err(Error::PermissionDenied),
        "lookup without search permission"
    );
    Ok(())
}

fn trust(raw: &Client, user: &Client) -> Outcome {
    let token = Notification::new().map_err(|_| ())?;
    let forged = vfs::attach_as(user, token, Credentials::ROOT);
    let _ = token.destroy();
    check!(forged.err() == Some(Error::NotPermitted), "attach_as through a handle");
    let token = Notification::new().map_err(|_| ())?;
    let taken = user.attach(Cap::Slot(token.0));
    let _ = token.destroy();
    check!(taken.err() == Some(Error::NotPermitted), "attach through a handle");
    check!(
        user.change_root() == Err(Error::NotPermitted),
        "a user changes the root"
    );
    let own = Cap::Slot(user.endpoint().0);
    check!(
        user.inherit_view(own, own, true) == Err(Error::NotPermitted),
        "inherit_view through a handle"
    );
    check!(
        user.set_credentials(own, Credentials::ROOT) == Err(Error::NotPermitted),
        "set_credentials through a handle"
    );
    check!(
        raw.set_credentials(own, Credentials::ROOT).is_ok(),
        "set_credentials from the service endpoint"
    );
    let secret = user.open_path(SECRET, READ, 0).map_err(|_| ())?;
    check!(secret.release().is_ok(), "the promoted session reads the secret");
    check!(
        user.access(path(SECRET), MAY_EXECUTE, false) == Err(Error::PermissionDenied),
        "root needs an x bit to execute"
    );
    Ok(())
}

fn images(raw: &Client, user: &Client) -> Outcome {
    check!(
        user.open_path(PATTERN, vfs::EXECUTE, 0).err() == Some(Error::PermissionDenied),
        "EXECUTE without an x bit"
    );
    check!(
        user.open_path("/tmp", vfs::EXECUTE, 0).err() == Some(Error::PermissionDenied),
        "EXECUTE of a directory"
    );
    check!(
        user.open_path(INSIDE, vfs::EXECUTE | READ, 0).err() == Some(Error::Invalid),
        "EXECUTE mixed with READ"
    );
    let program = user.open_path("/bin/hxvfs-test", vfs::EXECUTE, 0).map_err(|_| ())?;
    check!(
        program.read(4) == Err(Error::NoAccess),
        "an EXECUTE handle cannot be read"
    );
    let own = Cap::Slot(program.endpoint().0);
    check!(
        user.open_image(own).err() == Some(Error::NotPermitted),
        "open_image through a handle"
    );
    let image = vfs::handle(raw.open_image(own).map_err(|_| ())?).map_err(|_| ())?;
    let magic = image.read(4).map_err(|_| ())?;
    check!(magic.as_slice() == b"\x7fELF", "open_image reads the program");
    let shown = program.status().map_err(|_| ())?;
    check!(
        raw.image_status(own) == Ok(shown),
        "image_status on the root file system is the plain status"
    );
    check!(
        user.image_status(own).err() == Some(Error::NotPermitted),
        "image_status through a handle"
    );
    check!(
        image.release().is_ok() && program.release().is_ok(),
        "close the image handles"
    );
    mount_options(raw, user)
}

const SET_ID_PROGRAM: &str = "/tmp/set-id-program";
const SHARED_PROGRAM: &str = "/dev/shm/program";

fn mount_options(raw: &Client, user: &Client) -> Outcome {
    let file = user.open_path(SET_ID_PROGRAM, NEW, 0o755).map_err(|_| ())?;
    check!(file.release().is_ok(), "close {SET_ID_PROGRAM}");
    check!(
        user.change_mode(path(SET_ID_PROGRAM), 0o4755).is_ok(),
        "the owner sets set-ID bits"
    );
    let program = user.open_path(SET_ID_PROGRAM, vfs::EXECUTE, 0).map_err(|_| ())?;
    let own = Cap::Slot(program.endpoint().0);
    let plain = program.status().map_err(|_| ())?;
    check!(plain.mode & 0o7777 == 0o4755, "status keeps the set-ID bits {plain:?}");
    let image = raw.image_status(own).map_err(|_| ())?;
    check!(
        image.mode & 0o7777 == 0o755,
        "nosuid /tmp drops the set-ID bits for programs {image:?}"
    );
    check!(program.release().is_ok(), "close the set-ID program");
    check!(
        user.remove(path(SET_ID_PROGRAM), false).is_ok(),
        "remove {SET_ID_PROGRAM}"
    );
    let shared = user.open_path(SHARED_PROGRAM, NEW, 0o755).map_err(|_| ())?;
    check!(shared.release().is_ok(), "close {SHARED_PROGRAM}");
    check!(
        user.open_path(SHARED_PROGRAM, vfs::EXECUTE, 0).err() == Some(Error::PermissionDenied),
        "noexec /dev/shm refuses EXECUTE"
    );
    check!(
        user.remove(path(SHARED_PROGRAM), false).is_ok(),
        "remove {SHARED_PROGRAM}"
    );
    Ok(())
}

const PLANTED_LINK: &str = "/tmp/planted-link";
const PLANTED_FILE: &str = "/tmp/planted-file";
const ROOT_FILE: &str = "/tmp/root-file";
const PRIVATE_DIRECTORY: &str = "/tmp/own";
const PRIVATE_LINK: &str = "/tmp/own/link";

fn strangers(root: &Client, user: &Client) -> Outcome {
    for (client, name, mode) in [(user, PLANTED_FILE, 0o666), (root, ROOT_FILE, 0o644)] {
        let file = client.open_path(name, NEW, mode).map_err(|_| ())?;
        check!(file.release().is_ok(), "close {name}");
    }
    check!(
        user.symlink(path(ROOT_FILE), path(PLANTED_LINK)).is_ok(),
        "plant a link"
    );
    check!(
        root.open_path(PLANTED_LINK, READ, 0).err() == Some(Error::PermissionDenied),
        "root follows a stranger's link in a sticky directory"
    );
    check!(
        root.open_path(PLANTED_LINK, CREATE | WRITE, 0o600).err() == Some(Error::PermissionDenied),
        "root creates through a stranger's link in a sticky directory"
    );
    check!(
        root.open_path(PLANTED_FILE, CREATE | WRITE, 0o600).err() == Some(Error::PermissionDenied),
        "root reuses a stranger's file as its own new file"
    );
    let direct = root.open_path(PLANTED_FILE, READ, 0).map_err(|_| ())?;
    check!(direct.release().is_ok(), "root opens a stranger's file without CREATE");
    let own = user.open_path(PLANTED_LINK, READ, 0).map_err(|_| ())?;
    check!(own.release().is_ok(), "the owner follows its own link");
    let to = Cap::Slot(user.endpoint().0);
    check!(
        user.link(path(ROOT_FILE), to, path("/tmp/hard")) == Err(Error::NotPermitted),
        "a hard link to a file the caller cannot write"
    );
    check!(
        user.make_dir(path(PRIVATE_DIRECTORY), 0o755).is_ok(),
        "a directory of the user"
    );
    check!(
        user.symlink(path(ROOT_FILE), path(PRIVATE_LINK)).is_ok(),
        "a link outside sticky"
    );
    let through = root.open_path(PRIVATE_LINK, READ, 0).map_err(|_| ())?;
    check!(
        through.mount_options() == Ok(vfs::MountOptions::NO_SET_ID),
        "mount options of /tmp"
    );
    check!(through.release().is_ok(), "links in plain directories still work");
    for (name, directory) in [
        (PRIVATE_LINK, false),
        (PRIVATE_DIRECTORY, true),
        (PLANTED_LINK, false),
        (PLANTED_FILE, false),
        (ROOT_FILE, false),
    ] {
        check!(root.remove(path(name), directory).is_ok(), "remove {name}");
    }
    Ok(())
}

fn fair_share(root: &Client, user: &Client) -> Outcome {
    let mut held = Vec::new();
    let refused = loop {
        match user.open_path("/", READ, 0) {
            Ok(h) => held.push(h),
            Err(e) => break e,
        }
    };
    check!(
        refused == Error::TooManyHandles,
        "a user runs out of handles: {refused:?}"
    );
    check!(held.len() < TOTAL_HANDLES / 2, "a user holds {} handles", held.len());
    let other = root.open_path("/", READ, 0).map_err(|_| ())?;
    check!(other.release().is_ok(), "others still open files");
    for h in held {
        check!(h.release().is_ok(), "release a handle of the user");
    }
    Ok(())
}

fn credentials(root: &Client) -> Outcome {
    let raw = Client::connect(service().ok_or(())?).map_err(|_| ())?;
    let token = Notification::new().map_err(|_| ())?;
    let user = vfs::attach_as(&raw, token, user(USER_ID));
    let outcome = user.map_err(|_| ()).and_then(|user| {
        let steps = root_prepares(root)
            .and_then(|()| user_is_refused(&user))
            .and_then(|()| user_owns(&user))
            .and_then(|()| search_only(root, &user))
            .and_then(|()| images(&raw, &user))
            .and_then(|()| strangers(root, &user))
            .and_then(|()| fair_share(root, &user))
            .and_then(|()| trust(&raw, &user));
        let _ = user.release();
        steps
    });
    let _ = hxrt::space::revoke_and_destroy(token.0);
    for (name, directory) in [(SECRET, false), (INSIDE, false), (SEARCH, true), (LOCKED, true)] {
        let _ = root.remove(path(name), directory);
    }
    outcome
}

fn read_all(file: &Client) -> Result<Vec<u8>, Error> {
    let mut out = Vec::new();
    loop {
        let chunk = file.read(IO_BYTES as u32)?;
        if chunk.as_slice().is_empty() {
            return Ok(out);
        }
        out.extend_from_slice(chunk.as_slice());
    }
}

fn initfs(root: &Client) -> Outcome {
    let st = root.stat_at(path(PATTERN)).map_err(|_| ())?;
    check!(
        st.kind == KIND_FILE && st.size == PATTERN_LEN as u64,
        "pattern stat {st:?}"
    );
    let file = root.open_path(PATTERN, READ, 0).map_err(|_| ())?;
    let content = read_all(&file).map_err(|_| ())?;
    check!(content.len() == PATTERN_LEN, "pattern length {}", content.len());
    check!(
        content.iter().enumerate().all(|(i, &b)| b == pattern(i)),
        "pattern content"
    );
    let tail = file.read_at(4000, IO_BYTES as u32).map_err(|_| ())?;
    check!(tail.as_slice().len() == PATTERN_LEN - 4000, "read_at near the end");
    check!(tail.as_slice()[0] == pattern(4000), "read_at content");
    check!(
        file.read_at(1 << 40, 16).map(|b| b.as_slice().len()) == Ok(0),
        "read past the end"
    );
    check!(file.seek(0, SEEK_END) == Ok(PATTERN_LEN as u64), "seek end");
    check!(file.seek(-1, SEEK_CUR) == Ok(PATTERN_LEN as u64 - 1), "seek back");
    check!(
        file.read(16).map(|b| b.as_slice().to_vec()) == Ok(alloc::vec![pattern(PATTERN_LEN - 1)]),
        "last byte"
    );
    check!(file.seek(-1, SEEK_SET) == Err(Error::Invalid), "negative seek");
    check!(file.seek(0, 9) == Err(Error::Invalid), "unknown whence");
    check!(
        file.write(data(b"x")) == Err(Error::NoAccess),
        "write to a read-only handle"
    );
    check!(file.truncate(0) == Err(Error::NoAccess), "truncate a read-only handle");
    check!(
        root.open(path(PATTERN), RW, 0) == Err(Error::ReadOnly),
        "open for writing on the initrd"
    );
    check!(
        root.open(path("/etc/new"), NEW, 0o644) == Err(Error::ReadOnly),
        "create on the initrd"
    );
    check!(
        root.make_dir(path("/etc/new"), 0o755) == Err(Error::ReadOnly),
        "mkdir on the initrd"
    );
    check!(
        root.remove(path("/etc/hxinit.conf"), false) == Err(Error::ReadOnly),
        "unlink on the initrd"
    );
    let usage = file.fs_stat().map_err(|_| ())?;
    check!(usage.read_only && usage.free == 0, "initrd usage {usage:?}");
    file.release().map_err(|_| ())
}

fn window(file: &Client) -> Result<Bulk, Error> {
    Bulk::receive(|i| {
        file.window_page(i).map(|cap| match cap {
            Cap::Slot(frame) => Some(frame),
            Cap::Badge(_) => None,
        })
    })
}

fn revoked(bulk: &Bulk) -> bool {
    (0..BULK_BYTES / PAGE as usize).all(|i| bulk.page(i as u8).is_some_and(|f| frame_address(f).is_err()))
}

fn window_reads(root: &Client) -> Outcome {
    let file = root.open_path(PATTERN, READ, 0).map_err(|_| ())?;
    check!(
        file.read_window_at(0, 16) == Err(Error::Invalid),
        "read through a window that was never asked for"
    );
    let bulk = window(&file).map_err(|_| ())?;
    check!(
        file.read_window_at(0, u32::MAX) == Ok(PATTERN_LEN as u32),
        "whole pattern through the window"
    );
    check!(
        bulk.bytes()[..PATTERN_LEN]
            .iter()
            .enumerate()
            .all(|(i, &b)| b == pattern(i)),
        "window content"
    );
    check!(file.read_window_at(4000, 64) == Ok(64), "read_window_at in the middle");
    check!(bulk.bytes()[0] == pattern(4000), "window content at an offset");
    check!(
        file.read_window_at(1 << 40, 16) == Ok(0),
        "read through the window past the end"
    );
    file.release().map_err(|_| ())?;
    check!(revoked(&bulk), "closing the handle left the window mapped");
    drop(bulk);
    let again = root.open_path(PATTERN, READ, 0).map_err(|_| ())?;
    let reused = window(&again).map_err(|_| ())?;
    check!(
        reused.bytes().iter().all(|&b| b == 0),
        "a reused window kept another reader's bytes"
    );
    drop(reused);
    again.release().map_err(|_| ())
}

fn window_refusals(root: &Client) -> Outcome {
    check!(
        root.window_page(0) == Err(Error::IsDirectory),
        "a window for a directory"
    );
    let writer = root.open_path("/tmp/window-only", NEW & !READ, 0o600).map_err(|_| ())?;
    let _own = window(&writer).map_err(|_| ())?;
    check!(
        writer.read_window_at(0, 16) == Err(Error::NoAccess),
        "a read through the window of a write-only handle"
    );
    writer.release().map_err(|_| ())?;
    root.remove(path("/tmp/window-only"), false).map_err(|_| ())?;
    let (read, write) = root.open_pipe().map_err(|_| ())?;
    let piped = read.window_page(0);
    let _ = read.release();
    let _ = write.release();
    check!(piped == Err(Error::NotSeekable), "a window for a pipe gave {piped:?}");
    Ok(())
}

fn window_writes(root: &Client) -> Outcome {
    let file = root.open_path("/tmp/window-writes", NEW, 0o600).map_err(|_| ())?;
    check!(
        file.write_window(16) == Err(Error::Invalid),
        "write through a window that was never asked for"
    );
    let mut bulk = Bulk::receive_shared(|i| file.window_page(i)).map_err(|_: Error| ())?;
    for (i, b) in bulk.bytes_mut().iter_mut().enumerate() {
        *b = pattern(i);
    }
    check!(
        file.write_window(u32::MAX) == Ok(BULK_BYTES as u32) && file.write_window(100) == Ok(100),
        "two writes through the window"
    );
    check!(
        file.write_window_at(10, 0) == Ok(0) && file.write_window_at(3, 5) == Ok(5),
        "write_window_at"
    );
    check!(
        file.stat().map(|s| s.size) == Ok(BULK_BYTES as u64 + 100),
        "size after writes through the window"
    );
    let start = file.read_at(0, 16).map_err(|_| ())?;
    let expected: [u8; 16] = core::array::from_fn(|i| pattern(if (3..8).contains(&i) { i - 3 } else { i }));
    check!(start.as_slice() == expected, "content written through the window");
    let end = file.read_at(BULK_BYTES as u64, 768).map_err(|_| ())?;
    check!(
        end.as_slice().len() == 100 && end.as_slice().iter().enumerate().all(|(i, &b)| b == pattern(i)),
        "the second write follows the first"
    );
    file.release().map_err(|_| ())?;
    let reader = root.open_path("/tmp/window-writes", READ, 0).map_err(|_| ())?;
    let _view = window(&reader).map_err(|_| ())?;
    check!(
        reader.write_window(16) == Err(Error::NoAccess) && reader.write_window_at(0, 16) == Err(Error::NoAccess),
        "a write through the window of a read-only handle"
    );
    reader.release().map_err(|_| ())?;
    root.remove(path("/tmp/window-writes"), false).map_err(|_| ())
}

fn window_limit(root: &Client) -> Outcome {
    let mut held = Vec::new();
    let mut refused = None;
    for _ in 0..WINDOW_ATTEMPTS {
        let file = root.open_path(PATTERN, READ, 0).map_err(|_| ())?;
        match window(&file) {
            Ok(bulk) => held.push((file, bulk)),
            Err(e) => {
                refused = Some(e);
                let _ = file.release();
                break;
            }
        }
    }
    let at_limit = held.len();
    let other = service().ok_or(()).and_then(|ep| vfs::attach(ep).map_err(|_| ()))?;
    let elsewhere = other.open_path(PATTERN, READ, 0).map_err(|_| ())?;
    let granted = window(&elsewhere).map(drop);
    let _ = elsewhere.release();
    let _ = other.release();
    let released = held.into_iter().all(|(file, bulk)| {
        let closed = file.release().is_ok();
        drop(bulk);
        closed
    });
    check!(
        refused == Some(Error::Busy) && at_limit == SESSION_WINDOWS,
        "session window limit gave {refused:?} after {at_limit}"
    );
    check!(granted.is_ok(), "another session was refused a window: {granted:?}");
    check!(released, "release of a windowed handle");
    let file = root.open_path(PATTERN, READ, 0).map_err(|_| ())?;
    let back = window(&file).is_ok();
    file.release().map_err(|_| ())?;
    check!(back, "windows did not return to the pool");
    Ok(())
}

fn windows(root: &Client) -> Outcome {
    window_reads(root)?;
    window_writes(root)?;
    window_refusals(root)?;
    window_limit(root)
}

fn paths(root: &Client) -> Outcome {
    let top = root.stat().map_err(|_| ())?;
    for p in ["/", ".", "..", "/..", "/../..", "etc/..", "/etc/../"] {
        check!(root.stat_at(path(p)) == Ok(top), "{p} is the root");
    }
    let pattern = root.stat_at(path(PATTERN)).map_err(|_| ())?;
    for p in [
        "/etc/../etc/./selftest//pattern",
        "etc/selftest/pattern",
        "//etc///selftest/pattern",
    ] {
        check!(root.stat_at(path(p)) == Ok(pattern), "{p}");
    }
    check!(
        root.stat_at(path("/etc/selftest/pattern/")) == Err(Error::NotDirectory),
        "trailing slash on a file"
    );
    check!(
        root.stat_at(path("/etc/selftest/pattern/x")) == Err(Error::NotDirectory),
        "file as a directory"
    );
    check!(root.stat_at(path("/nothing")) == Err(Error::NotFound), "missing file");
    check!(root.stat_at(path("")) == Err(Error::NotFound), "empty path");
    check!(root.stat_at(path("/etc\0x")) == Err(Error::Invalid), "NUL in a path");
    let long = [b'a'; NAME_BYTES + 1];
    let long = Bytes::<PATH_BYTES>::from_slice(&long).ok_or(())?;
    check!(root.stat_at(long) == Err(Error::NameTooLong), "long name");
    let etc = root.open_path("/etc", READ | DIRECTORY, 0).map_err(|_| ())?;
    check!(etc.stat_at(path("selftest/pattern")) == Ok(pattern), "relative to /etc");
    check!(
        etc.stat_at(path("/etc/selftest/pattern")) == Ok(pattern),
        "absolute from /etc"
    );
    check!(etc.stat_at(path("..")) == Ok(top), "parent of /etc");
    let selftest = etc.open_path("selftest", READ, 0).map_err(|_| ())?;
    let opened = selftest.open_path("pattern", READ, 0).map_err(|_| ())?;
    check!(opened.stat() == Ok(pattern), "open relative to a directory handle");
    for h in [opened, selftest, etc] {
        h.release().map_err(|_| ())?;
    }
    Ok(())
}

fn refusals(root: &Client) -> Outcome {
    check!(root.open(path(PATTERN), 0, 0) == Err(Error::Invalid), "no access mode");
    check!(
        root.open(path(PATTERN), READ | 1 << 20, 0) == Err(Error::Invalid),
        "unknown flag"
    );
    check!(
        root.open(path(PATTERN), READ | DIRECTORY, 0) == Err(Error::NotDirectory),
        "DIRECTORY on a file"
    );
    check!(
        root.open(path("/tmp"), RW, 0) == Err(Error::IsDirectory),
        "directory for writing"
    );
    check!(
        root.open(path("/tmp/x"), CREATE | READ | DIRECTORY, 0) == Err(Error::Invalid),
        "CREATE with DIRECTORY"
    );
    check!(
        root.open(path("/tmp/x"), READ | TRUNCATE, 0) == Err(Error::NoAccess),
        "TRUNCATE without WRITE"
    );
    check!(
        root.open(path("/tmp/x/"), NEW, 0) == Err(Error::IsDirectory),
        "create with a trailing slash"
    );
    check!(root.read(16) == Err(Error::IsDirectory), "read a directory");
    check!(root.write(data(b"x")) == Err(Error::IsDirectory), "write a directory");
    let file = root.open_path(PATTERN, READ, 0).map_err(|_| ())?;
    check!(file.read_dir(0) == Err(Error::NotDirectory), "read_dir on a file");
    check!(file.stat_at(path("x")) == Err(Error::NotDirectory), "stat_at on a file");
    check!(
        root.rename(path("/tmp/a"), Cap::Slot(file.endpoint().0), path("b")) == Err(Error::NotDirectory),
        "rename into a file handle"
    );
    file.release().map_err(|_| ())?;
    let ep = service().ok_or(())?;
    check!(
        root.rename(path("/tmp/a"), Cap::Slot(ep.0), path("b")) == Err(Error::BadHandle),
        "rename with a foreign capability"
    );
    Ok(())
}

fn names(dir: &Client) -> Result<Vec<(Vec<u8>, u8)>, Error> {
    let mut out = Vec::new();
    let mut cookie = 0;
    while let Some(entry) = dir.read_dir(cookie)? {
        out.push((entry.name.as_slice().to_vec(), entry.kind));
        cookie = entry.next;
    }
    Ok(out)
}

fn readdir(root: &Client) -> Outcome {
    let listed = names(root).map_err(|_| ())?;
    for (name, kind) in [
        (&b"."[..], KIND_DIRECTORY),
        (b"..", KIND_DIRECTORY),
        (b"bin", KIND_DIRECTORY),
        (b"etc", KIND_DIRECTORY),
        (b"tmp", KIND_DIRECTORY),
        (b"dev", KIND_DIRECTORY),
    ] {
        check!(
            listed.iter().any(|(n, k)| n == name && *k == kind),
            "/ lists {:?}",
            core::str::from_utf8(name)
        );
    }
    let tmp = root.open_path("/tmp", READ | DIRECTORY, 0).map_err(|_| ())?;
    let before = names(&tmp).map_err(|_| ())?;
    check!(before.len() == 2, "fresh /tmp has only . and ..: {}", before.len());
    let created = tmp.open_path("listed", NEW, 0o644).map_err(|_| ())?;
    let after = names(&tmp).map_err(|_| ())?;
    check!(
        after.iter().any(|(n, k)| n == b"listed" && *k == KIND_FILE),
        "new file is listed"
    );
    let top = root.stat().map_err(|_| ())?;
    let mounted = tmp.stat().map_err(|_| ())?;
    check!(mounted.device != top.device, "/tmp is another device");
    check!(tmp.stat_at(path("..")) == Ok(top), ".. of the /tmp mount");
    created.release().map_err(|_| ())?;
    check!(tmp.remove(path("listed"), false).is_ok(), "unlink listed");
    check!(names(&tmp).map(|n| n.len()) == Ok(2), "/tmp is empty again");
    tmp.release().map_err(|_| ())
}

fn tmpfs(root: &Client) -> Outcome {
    let file = root.open_path("/tmp/a", NEW, 0o640).map_err(|_| ())?;
    check!(
        root.open(path("/tmp/a"), NEW, 0o640) == Err(Error::Exists),
        "EXCLUSIVE on an existing file"
    );
    let bytes: Vec<u8> = (0..1000).map(pattern).collect();
    for chunk in bytes.chunks(IO_BYTES) {
        check!(file.write(data(chunk)) == Ok(chunk.len() as u32), "write");
    }
    let st = file.stat().map_err(|_| ())?;
    check!(st.size == 1000 && st.mode == 0o640 && st.links == 1, "stat {st:?}");
    check!(file.seek(0, SEEK_SET) == Ok(0), "rewind");
    check!(read_all(&file).map_err(|_| ())? == bytes, "read back");
    check!(file.write_at(10_000, data(b"end")) == Ok(3), "write past the end");
    check!(file.stat().map(|s| s.size) == Ok(10_003), "size after a hole");
    let hole = file.read_at(5000, 100).map_err(|_| ())?;
    check!(
        hole.as_slice().iter().all(|&b| b == 0) && hole.as_slice().len() == 100,
        "hole reads zeros"
    );
    check!(file.truncate(500).is_ok(), "shrink");
    check!(file.stat().map(|s| s.size) == Ok(500), "size after shrink");
    check!(
        file.read_at(500, 10).map(|b| b.as_slice().len()) == Ok(0),
        "nothing past the new end"
    );
    check!(file.truncate(600).is_ok(), "grow");
    let grown = file.read_at(490, 110).map_err(|_| ())?;
    check!(
        grown.as_slice()[..10] == bytes[490..500] && grown.as_slice()[10..].iter().all(|&b| b == 0),
        "grown tail is zero"
    );
    let appender = root.open_path("/tmp/a", WRITE | APPEND, 0).map_err(|_| ())?;
    check!(appender.seek(0, SEEK_SET) == Ok(0), "seek on an appending handle");
    check!(appender.write(data(b"tail")) == Ok(4), "append");
    check!(file.stat().map(|s| s.size) == Ok(604), "append goes to the end");
    check!(
        file.read_at(600, 4).map(|b| b.as_slice() == b"tail") == Ok(true),
        "appended data"
    );
    appender.release().map_err(|_| ())?;
    let truncating = root.open_path("/tmp/a", WRITE | TRUNCATE, 0).map_err(|_| ())?;
    check!(file.stat().map(|s| s.size) == Ok(0), "TRUNCATE on open");
    truncating.release().map_err(|_| ())?;
    file.release().map_err(|_| ())?;
    check!(root.remove(path("/tmp/a"), false).is_ok(), "unlink");
    check!(
        root.stat_at(path("/tmp/a")) == Err(Error::NotFound),
        "gone after unlink"
    );
    Ok(())
}

fn descriptions(root: &Client) -> Outcome {
    let tmp_before = root.open_path("/tmp", READ, 0).map_err(|_| ())?;
    let initial = tmp_before.fs_stat().map_err(|_| ())?;
    let file = root.open_path("/tmp/shared", NEW, 0o600).map_err(|_| ())?;
    check!(file.write(data(b"0123456789")) == Ok(10), "write");
    check!(file.seek(0, SEEK_SET) == Ok(0), "rewind");
    let copy = file.dup().map_err(|_| ())?;
    check!(
        file.read(4).map(|b| b.as_slice() == b"0123") == Ok(true),
        "read through the original"
    );
    check!(copy.seek(0, SEEK_CUR) == Ok(4), "dup shares the offset");
    check!(
        copy.read(3).map(|b| b.as_slice() == b"456") == Ok(true),
        "read through the copy"
    );
    let other = root.open_path("/tmp/shared", READ, 0).map_err(|_| ())?;
    check!(other.seek(0, SEEK_CUR) == Ok(0), "a new open has its own offset");
    let stale = file.endpoint();
    file.release().map_err(|_| ())?;
    check!(Client::adopt(stale).stat().is_err(), "closed handle still answers");
    check!(
        copy.read(3).map(|b| b.as_slice() == b"789") == Ok(true),
        "copy survives close"
    );
    check!(root.remove(path("/tmp/shared"), false).is_ok(), "unlink while open");
    check!(
        root.stat_at(path("/tmp/shared")) == Err(Error::NotFound),
        "name is gone"
    );
    check!(copy.stat().map(|s| s.links) == Ok(0), "unlinked file has no links");
    check!(
        other.read_at(0, 10).map(|b| b.as_slice() == b"0123456789") == Ok(true),
        "data kept while open"
    );
    check!(
        other.write(data(b"x")) == Err(Error::NoAccess),
        "read-only open of the same file"
    );
    copy.release().map_err(|_| ())?;
    other.release().map_err(|_| ())?;
    let freed = tmp_before.fs_stat().map_err(|_| ())?;
    check!(
        freed.free == initial.free && freed.free_files == initial.free_files,
        "space returned after the last close: {freed:?} vs {initial:?}"
    );
    tmp_before.release().map_err(|_| ())
}

fn initfs_symlink(root: &Client) -> Outcome {
    let followed = root.stat_at(path(PATTERN_SYMLINK)).map_err(|_| ())?;
    check!(
        followed.kind == KIND_FILE && followed.size == PATTERN_LEN as u64,
        "initrd symlink followed {followed:?}"
    );
    let link = root.status_link(path(PATTERN_SYMLINK)).map_err(|_| ())?;
    check!(
        link.kind == KIND_SYMLINK && link.size == 7,
        "initrd symlink itself {link:?}"
    );
    check!(
        root.read_link(path(PATTERN_SYMLINK))
            .map(|t| t.as_slice() == b"pattern")
            == Ok(true),
        "initrd symlink target"
    );
    check!(
        root.read_link(path(PATTERN)) == Err(Error::Invalid),
        "readlink of a regular file"
    );
    Ok(())
}

fn symlink_basics(root: &Client) -> Outcome {
    check!(root.make_dir(path("/tmp/sl"), 0o755).is_ok(), "mkdir");
    check!(
        root.symlink(path("target"), path("/tmp/sl/a")).is_ok(),
        "symlink to a missing file"
    );
    check!(
        root.stat_at(path("/tmp/sl/a")) == Err(Error::NotFound),
        "dangling symlink does not resolve"
    );
    check!(
        root.symlink(path("x"), path("/tmp/sl/a")) == Err(Error::Exists),
        "symlink over an existing name"
    );
    check!(
        root.symlink(path(""), path("/tmp/sl/empty")) == Err(Error::Invalid),
        "empty target"
    );
    check!(
        root.open(path("/tmp/sl/a"), NEW, 0o600) == Err(Error::Exists),
        "O_EXCL on a symlink"
    );
    let file = root.open_path("/tmp/sl/a", CREATE | RW, 0o600).map_err(|_| ())?;
    check!(file.write(data(b"through")) == Ok(7), "write through a symlink");
    file.release().map_err(|_| ())?;
    let target = root.stat_at(path("/tmp/sl/target")).map_err(|_| ())?;
    check!(
        target.kind == KIND_FILE && target.size == 7,
        "created target {target:?}"
    );
    check!(
        root.status_link(path("/tmp/sl/a")).map(|s| (s.kind, s.size)) == Ok((KIND_SYMLINK, 6)),
        "lstat"
    );
    check!(
        root.open(path("/tmp/sl/a"), READ | NOFOLLOW, 0) == Err(Error::Loop),
        "O_NOFOLLOW on a symlink"
    );
    check!(
        root.open_path("/tmp/sl/target", READ | NOFOLLOW, 0)
            .and_then(Client::release)
            .is_ok(),
        "O_NOFOLLOW on a regular file"
    );
    Ok(())
}

fn symlink_directories(root: &Client) -> Outcome {
    check!(
        root.symlink(path("/tmp/sl"), path("/tmp/sl-dir")).is_ok(),
        "absolute symlink to a directory"
    );
    check!(
        root.stat_at(path("/tmp/sl-dir/target")).map(|s| s.size) == Ok(7),
        "path through a directory symlink"
    );
    let tmp = root.stat_at(path("/tmp")).map_err(|_| ())?;
    check!(
        root.stat_at(path("/tmp/sl-dir/..")).map(|s| s.inode) == Ok(tmp.inode),
        "dot-dot after a symlink is physical"
    );
    check!(
        root.status_link(path("/tmp/sl-dir/")).map(|s| s.kind) == Ok(KIND_DIRECTORY),
        "trailing slash follows the last symlink"
    );
    let dir = root.open_path("/tmp/sl-dir", READ | DIRECTORY, 0).map_err(|_| ())?;
    check!(
        dir.stat_at(path("a")).map(|s| s.size) == Ok(7),
        "relative symlink inside an opened directory"
    );
    dir.release().map_err(|_| ())?;
    check!(
        root.make_dir(path("/tmp/sl-dir/sub"), 0o755).is_ok(),
        "mkdir through a directory symlink"
    );
    check!(
        root.stat_at(path("/tmp/sl/sub")).map(|s| s.kind) == Ok(KIND_DIRECTORY),
        "made in the real directory"
    );
    check!(root.remove(path("/tmp/sl/sub"), true).is_ok(), "rmdir sub");
    let listed = root.open_path("/tmp/sl", READ | DIRECTORY, 0).map_err(|_| ())?;
    let names = names(&listed).map_err(|_| ())?;
    listed.release().map_err(|_| ())?;
    check!(
        names.iter().any(|(n, k)| n == b"a" && *k == KIND_SYMLINK),
        "readdir kind {names:?}"
    );
    Ok(())
}

fn symlink_loops(root: &Client) -> Outcome {
    check!(root.symlink(path("loop2"), path("/tmp/sl/loop1")).is_ok(), "loop1");
    check!(root.symlink(path("loop1"), path("/tmp/sl/loop2")).is_ok(), "loop2");
    check!(root.stat_at(path("/tmp/sl/loop1")) == Err(Error::Loop), "loop detected");
    check!(
        root.open(path("/tmp/sl/loop1"), CREATE | RW, 0o600) == Err(Error::Loop),
        "create through a loop"
    );
    check!(
        root.status_link(path("/tmp/sl/loop1")).map(|s| s.kind) == Ok(KIND_SYMLINK),
        "lstat of a loop"
    );
    check!(root.remove(path("/tmp/sl/loop1"), false).is_ok(), "unlink loop1");
    check!(root.remove(path("/tmp/sl/loop2"), false).is_ok(), "unlink loop2");
    Ok(())
}

fn symlink_links(root: &Client) -> Outcome {
    let here = Cap::Slot(root.endpoint().0);
    check!(
        root.link(path("/tmp/sl/a"), here, path("/tmp/sl/hard-link")).is_ok(),
        "hard link to the symlink"
    );
    check!(
        root.status_link(path("/tmp/sl/hard-link")).map(|s| (s.kind, s.links)) == Ok((KIND_SYMLINK, 2)),
        "link() does not follow"
    );
    let here = Cap::Slot(root.endpoint().0);
    check!(
        root.link_resolved(path("/tmp/sl/a"), here, path("/tmp/sl/hard-target"))
            .is_ok(),
        "hard link through the symlink"
    );
    check!(
        root.status_link(path("/tmp/sl/hard-target")).map(|s| (s.kind, s.links)) == Ok((KIND_FILE, 2)),
        "linkat(AT_SYMLINK_FOLLOW) follows"
    );
    check!(
        root.change_owner_link(path("/tmp/sl/a"), USER_ID, KEEP_ID).is_ok(),
        "lchown"
    );
    check!(
        root.status_link(path("/tmp/sl/a")).map(|s| s.uid) == Ok(USER_ID),
        "lchown changes the link"
    );
    check!(
        root.status_at(path("/tmp/sl/a")).map(|s| s.uid) == Ok(0),
        "lchown leaves the target"
    );
    let here = Cap::Slot(root.endpoint().0);
    check!(
        root.rename(path("/tmp/sl/a"), here, path("/tmp/sl/b")).is_ok(),
        "rename a symlink"
    );
    check!(
        root.read_link(path("/tmp/sl/b")).map(|t| t.as_slice() == b"target") == Ok(true),
        "renamed symlink keeps its target"
    );
    for name in [
        "/tmp/sl/b",
        "/tmp/sl/hard-link",
        "/tmp/sl/hard-target",
        "/tmp/sl/target",
        "/tmp/sl-dir",
    ] {
        check!(root.remove(path(name), false).is_ok(), "unlink {name}");
    }
    check!(root.remove(path("/tmp/sl"), true).is_ok(), "rmdir");
    Ok(())
}

fn symlinks(root: &Client) -> Outcome {
    initfs_symlink(root)?;
    symlink_basics(root)?;
    symlink_directories(root)?;
    symlink_loops(root)?;
    symlink_links(root)
}

fn directories(root: &Client) -> Outcome {
    check!(root.make_dir(path("/tmp/d"), 0o755).is_ok(), "mkdir");
    check!(
        root.make_dir(path("/tmp/d"), 0o755) == Err(Error::Exists),
        "mkdir twice"
    );
    check!(root.make_dir(path("/tmp/."), 0o755) == Err(Error::Exists), "mkdir .");
    check!(
        root.make_dir(path("/tmp/nothing/d"), 0o755) == Err(Error::NotFound),
        "mkdir in a missing dir"
    );
    let st = root.stat_at(path("/tmp/d")).map_err(|_| ())?;
    check!(
        st.kind == KIND_DIRECTORY && st.mode == 0o755 && st.links == 2,
        "dir stat {st:?}"
    );
    check!(root.make_dir(path("/tmp/d/sub"), 0o700).is_ok(), "nested mkdir");
    check!(
        root.stat_at(path("/tmp/d")).map(|s| s.links) == Ok(3),
        "subdirectory link count"
    );
    root.open_path("/tmp/d/f", NEW, 0o644)
        .and_then(Client::release)
        .map_err(|_| ())?;
    check!(
        root.remove(path("/tmp/d"), true) == Err(Error::NotEmpty),
        "rmdir non-empty"
    );
    check!(
        root.remove(path("/tmp/d"), false) == Err(Error::IsDirectory),
        "unlink a directory"
    );
    check!(
        root.remove(path("/tmp/d/f"), true) == Err(Error::NotDirectory),
        "rmdir a file"
    );
    check!(
        root.remove(path("/tmp/d/f/"), false) == Err(Error::NotDirectory),
        "unlink file/"
    );
    check!(root.remove(path("/tmp/d/.."), true) == Err(Error::Invalid), "rmdir ..");
    check!(
        root.remove(path("/tmp"), true) == Err(Error::Busy),
        "rmdir a mount point"
    );
    let here = Cap::Slot(root.endpoint().0);
    check!(
        root.rename(path("/tmp/d/f"), here, path("/tmp/g")).is_ok(),
        "rename across directories"
    );
    check!(root.stat_at(path("/tmp/d/f")) == Err(Error::NotFound), "old name gone");
    check!(
        root.stat_at(path("/tmp/g")).map(|s| s.kind) == Ok(KIND_FILE),
        "new name"
    );
    check!(
        root.rename(path("/tmp/d"), here, path("/tmp/d/sub/inside")) == Err(Error::Invalid),
        "directory into itself"
    );
    check!(
        root.rename(path("/tmp/g"), here, path("/etc/g")) == Err(Error::CrossDevice),
        "rename across mounts"
    );
    check!(
        root.rename(path("/tmp"), here, path("/x")) == Err(Error::Busy),
        "rename a mount point"
    );
    check!(
        root.rename(path("/tmp/g"), here, path("/tmp/d")) == Err(Error::IsDirectory),
        "file over a dir"
    );
    check!(
        root.rename(path("/tmp/d"), here, path("/tmp/g")) == Err(Error::NotDirectory),
        "dir over a file"
    );
    check!(
        root.rename(path("/tmp/d/sub"), here, path("/tmp/top")).is_ok(),
        "move a directory up"
    );
    check!(
        root.stat_at(path("/tmp/top/..")).map(|s| s.inode) == root.stat_at(path("/tmp")).map(|s| s.inode),
        "moved dir parent"
    );
    check!(
        root.rename(path("/tmp/top"), here, path("/tmp/d")).is_ok(),
        "replace an empty directory"
    );
    check!(
        root.stat_at(path("/tmp/top")) == Err(Error::NotFound),
        "replaced source gone"
    );
    let tmp = root.open_path("/tmp", READ, 0).map_err(|_| ())?;
    check!(
        tmp.rename(path("g"), Cap::Slot(tmp.endpoint().0), path("h")).is_ok(),
        "rename relative to a handle"
    );
    check!(
        root.rename(path("/tmp/h"), here, path("/tmp/h")).is_ok(),
        "rename onto itself"
    );
    let gone = root.open_path("/tmp/d", READ, 0).map_err(|_| ())?;
    check!(root.remove(path("/tmp/d"), true).is_ok(), "rmdir while open");
    check!(
        gone.open(path("new"), NEW, 0o644) == Err(Error::NotFound),
        "create in a removed directory"
    );
    check!(gone.read_dir(2) == Ok(None), "removed directory is empty");
    gone.release().map_err(|_| ())?;
    check!(root.remove(path("/tmp/h"), false).is_ok(), "cleanup");
    check!(names(&tmp).map(|n| n.len()) == Ok(2), "/tmp is empty again");
    tmp.release().map_err(|_| ())
}

fn quota(root: &Client) -> Outcome {
    let tmp = root.open_path("/tmp", READ, 0).map_err(|_| ())?;
    let initial = tmp.fs_stat().map_err(|_| ())?;
    check!(
        !initial.read_only && initial.block_size as u64 == PAGE,
        "tmp usage {initial:?}"
    );
    let file = root.open_path("/tmp/big", NEW, 0o600).map_err(|_| ())?;
    let mut pages = 0;
    loop {
        match file.write_at(pages * PAGE, data(b"q")) {
            Ok(1) => pages += 1,
            Err(Error::NoSpace) => break,
            other => {
                println!("  unexpected {other:?} at page {pages}");
                return Err(());
            }
        }
        check!(pages <= initial.blocks, "quota not enforced");
    }
    check!(pages == initial.free, "filled {pages} of {} free pages", initial.free);
    check!(tmp.fs_stat().map(|u| u.free) == Ok(0), "no space left");
    check!(
        file.write_at(1 << 41, data(b"q")) == Err(Error::NoSpace),
        "offset past the size limit"
    );
    file.release().map_err(|_| ())?;
    check!(root.remove(path("/tmp/big"), false).is_ok(), "unlink big");
    check!(tmp.fs_stat().map(|u| u.free) == Ok(initial.free), "space returned");
    let mut created = 0;
    let mut name = alloc::string::String::new();
    let outcome = loop {
        name.clear();
        let _ = core::fmt::write(&mut name, format_args!("/tmp/f{created}"));
        match root.open_path(&name, NEW, 0o600) {
            Ok(h) => {
                h.release().map_err(|_| ())?;
                created += 1;
            }
            Err(e) => break e,
        }
        check!(created <= TMP_FILES, "file count not enforced");
    };
    check!(outcome == Error::NoSpace, "file limit gives {outcome:?}");
    check!(
        created as u64 == initial.free_files,
        "created {created} of {} free files",
        initial.free_files
    );
    for i in 0..created {
        name.clear();
        let _ = core::fmt::write(&mut name, format_args!("/tmp/f{i}"));
        check!(root.remove(path(&name), false).is_ok(), "remove {name}");
    }
    check!(tmp.fs_stat() == Ok(initial), "usage back to the start");
    tmp.release().map_err(|_| ())
}

fn devices(root: &Client) -> Outcome {
    let dev = root.open_path("/dev", READ | DIRECTORY, 0).map_err(|_| ())?;
    let listed = names(&dev).map_err(|_| ())?;
    for name in [&b"null"[..], b"zero", b"full"] {
        check!(
            listed.iter().any(|(n, k)| n == name && *k == KIND_CHARACTER),
            "/dev lists {:?}",
            core::str::from_utf8(name)
        );
    }
    check!(
        listed.iter().any(|(n, k)| n == b"shm" && *k == KIND_DIRECTORY),
        "/dev lists the shm directory"
    );
    check!(
        listed.iter().any(|(n, k)| n == b"pts" && *k == KIND_DIRECTORY),
        "/dev lists the pts directory"
    );
    check!(
        listed.len() == 10,
        "/dev has . .. null zero full ptmx pts shm random urandom: {}",
        listed.len()
    );
    let null = root
        .open_path("/dev/null", RW | TRUNCATE | CREATE, 0o644)
        .map_err(|_| ())?;
    check!(null.write(data(b"discarded")) == Ok(9), "write to /dev/null");
    check!(
        null.read(64).map(|b| b.as_slice().is_empty()) == Ok(true),
        "/dev/null reads empty"
    );
    check!(
        null.stat().map(|s| s.kind) == Ok(KIND_CHARACTER),
        "/dev/null is a character device"
    );
    check!(
        null.open_path("x", READ, 0).err() == Some(Error::NotDirectory),
        "/dev/null is no directory"
    );
    null.release().map_err(|_| ())?;
    let full = root.open_path("/dev/full", RW, 0).map_err(|_| ())?;
    check!(
        full.write(data(b"no room")) == Err(Error::NoSpace),
        "/dev/full takes nothing"
    );
    check!(
        full.read(8).map(|b| b.as_slice() == [0u8; 8]) == Ok(true),
        "/dev/full reads zeros"
    );
    full.release().map_err(|_| ())?;
    let zero = root.open_path("/dev/zero", READ, 0).map_err(|_| ())?;
    let got = zero.read(100).map_err(|_| ())?;
    check!(got.as_slice() == [0u8; 100], "/dev/zero gives zeros");
    zero.release().map_err(|_| ())?;
    let random = root.open_path("/dev/random", RW, 0).map_err(|_| ())?;
    let first = random.read(64).map_err(|_| ())?;
    check!(random.write(data(b"mixed in")) == Ok(8), "write to /dev/random");
    let second = random.read(64).map_err(|_| ())?;
    check!(
        first.as_slice().len() == 64 && second.as_slice().len() == 64 && first != second,
        "/dev/random gives fresh bytes"
    );
    check!(first.as_slice().iter().any(|&b| b != 0), "/dev/random is not zeros");
    random.release().map_err(|_| ())?;
    check!(
        root.stat_at(path("/dev/urandom")).map(|s| s.kind) == Ok(KIND_CHARACTER),
        "/dev/urandom exists"
    );
    check!(
        dev.open_path("new", NEW, 0o644).err() == Some(Error::ReadOnly),
        "no new files in /dev"
    );
    check!(
        dev.make_dir(path("d"), 0o755) == Err(Error::ReadOnly),
        "no directories in /dev"
    );
    check!(
        dev.remove(path("null"), false) == Err(Error::ReadOnly),
        "/dev/null cannot be removed"
    );
    check!(
        dev.remove(path("../dev"), true) == Err(Error::Busy),
        "/dev is a mount point"
    );
    dev.release().map_err(|_| ())
}

fn ptys(root: &Client) -> Outcome {
    let master = root.open_path("/dev/ptmx", RW, 0).map_err(|_| ())?;
    let number = master.terminal_number().map_err(|_| ())?;
    let mut name = alloc::string::String::new();
    let _ = core::fmt::write(&mut name, format_args!("/dev/pts/{number}"));
    let slave = root.open_path(&name, RW, 0).map_err(|_| ())?;
    check!(
        root.stat_at(path(&name)).map(|s| s.kind) == Ok(KIND_CHARACTER),
        "{name} is a character device"
    );
    check!(master.write(data(b"ls\n")) == Ok(3), "type into the master");
    check!(
        slave.read(16).map(|b| b.as_slice() == b"ls\n") == Ok(true),
        "the slave reads the line"
    );
    check!(
        master.read(16).map(|b| b.as_slice() == b"ls\r\n") == Ok(true),
        "the master reads the echo"
    );
    check!(slave.write(data(b"a\n")) == Ok(2), "write to the slave");
    check!(
        master.read(16).map(|b| b.as_slice() == b"a\r\n") == Ok(true),
        "output gains a carriage return"
    );
    check!(slave.terminal_resize(40, 120) == Ok(()), "resize");
    check!(master.terminal_size() == Ok((40, 120)), "both sides share the size");
    check!(
        root.open_path("/dev/pts/63", RW, 0).err() == Some(Error::NotFound),
        "no unallocated slave"
    );
    master.release().map_err(|_| ())?;
    check!(
        slave.read(16).map(|b| b.as_slice().is_empty()) == Ok(true),
        "end of file after the master closes"
    );
    check!(slave.write(data(b"x")) == Err(Error::Io), "no output after hangup");
    slave.release().map_err(|_| ())?;
    check!(
        root.stat_at(path(&name)).err() == Some(Error::NotFound),
        "the pair is gone"
    );
    Ok(())
}

fn pipes(root: &Client) -> Outcome {
    let (r, w) = root.open_pipe().map_err(|_| ())?;
    check!(w.write(data(b"hello")) == Ok(5), "write into a pipe");
    let st = r.stat().map_err(|_| ())?;
    check!(st.kind == KIND_FIFO && st.size == 5, "pipe stat: {st:?}");
    check!(w.stat().map(|s| s.inode) == Ok(st.inode), "both ends are one pipe");
    check!(r.read(3).map(|b| b.as_slice() == b"hel") == Ok(true), "partial read");
    check!(
        r.read(0).map(|b| b.as_slice().is_empty()) == Ok(true),
        "zero-length read"
    );
    check!(
        r.read(100).map(|b| b.as_slice() == b"lo") == Ok(true),
        "rest of the data"
    );
    check!(r.seek(0, SEEK_SET) == Err(Error::NotSeekable), "seek on a pipe");
    check!(r.read_at(0, 1).err() == Some(Error::NotSeekable), "pread on a pipe");
    check!(w.write_at(0, data(b"x")) == Err(Error::NotSeekable), "pwrite on a pipe");
    check!(r.write(data(b"x")) == Err(Error::NoAccess), "write to the read end");
    check!(w.read(1).err() == Some(Error::NoAccess), "read from the write end");
    check!(w.truncate(0) == Err(Error::Invalid), "truncate a pipe");
    check!(r.fs_stat().err() == Some(Error::Invalid), "fs_stat of a pipe");
    check!(
        r.open_path("x", READ, 0).err() == Some(Error::NotDirectory),
        "a pipe is no directory"
    );
    let w2 = w.dup().map_err(|_| ())?;
    w.release().map_err(|_| ())?;
    check!(w2.write(data(b"dup")) == Ok(3), "duplicate keeps the write end open");
    w2.release().map_err(|_| ())?;
    check!(
        r.read(100).map(|b| b.as_slice() == b"dup") == Ok(true),
        "data outlives the writer"
    );
    check!(
        r.read(100).map(|b| b.as_slice().is_empty()) == Ok(true),
        "end of file after the last writer"
    );
    r.release().map_err(|_| ())?;
    let (r, w) = root.open_pipe().map_err(|_| ())?;
    r.release().map_err(|_| ())?;
    check!(
        w.write(data(b"lost")) == Err(Error::BrokenPipe),
        "write without readers"
    );
    w.release().map_err(|_| ())
}

fn cap_of(client: &Client) -> Cap {
    Cap::Slot(client.endpoint().0)
}

fn socket_pairs(root: &Client) -> Outcome {
    let (a, b) = root.open_socket_pair().map_err(|_| ())?;
    check!(a.write(data(b"ping")) == Ok(4), "write one way");
    check!(b.read(10).map(|d| d.as_slice() == b"ping") == Ok(true), "read one way");
    check!(b.write(data(b"pong")) == Ok(4), "write back");
    check!(a.read(10).map(|d| d.as_slice() == b"pong") == Ok(true), "read back");
    check!(a.stat().map(|s| s.kind) == Ok(KIND_SOCKET), "a socket is a socket");
    check!(a.seek(0, SEEK_SET) == Err(Error::NotSeekable), "no seek on a socket");
    check!(
        a.poll(READY_READ | READY_WRITE, None) == Ok(READY_WRITE),
        "writable, nothing to read"
    );
    let (r, w) = root.open_pipe().map_err(|_| ())?;
    check!(a.send_right(cap_of(&w)) == Ok(()), "send a descriptor");
    w.release().map_err(|_| ())?;
    let passed = match b.take_right() {
        Ok(Some(cap)) => vfs::handle(cap).map_err(|_| ())?,
        other => {
            println!("hxvfs-test: take_right gave {other:?}");
            return Err(());
        }
    };
    check!(b.take_right() == Ok(None), "one descriptor only");
    check!(passed.write(data(b"via")) == Ok(3), "the passed end writes");
    passed.release().map_err(|_| ())?;
    check!(
        r.read(10).map(|d| d.as_slice() == b"via") == Ok(true),
        "data through the passed pipe"
    );
    check!(
        r.read(10).map(|d| d.as_slice().is_empty()) == Ok(true),
        "the passed end was the last writer"
    );
    r.release().map_err(|_| ())?;
    check!(a.shutdown(SHUT_WRITE) == Ok(()), "shut the write side");
    check!(
        b.read(10).map(|d| d.as_slice().is_empty()) == Ok(true),
        "end of stream after shutdown"
    );
    check!(
        a.write(data(b"x")) == Err(Error::BrokenPipe),
        "no writes after shutdown"
    );
    a.release().map_err(|_| ())?;
    check!(b.write(data(b"x")) == Err(Error::BrokenPipe), "no reader after close");
    check!(
        b.poll(READY_READ, None).map(|r| r & READY_HANGUP != 0) == Ok(true),
        "hangup after close"
    );
    b.release().map_err(|_| ())?;
    Ok(())
}

fn named_sockets(root: &Client) -> Outcome {
    let server = root.open_socket().map_err(|_| ())?;
    check!(server.listen(4) == Err(Error::Invalid), "listen needs an address");
    check!(
        root.bind_socket(cap_of(&server), path("/tmp/s"), 0o600) == Ok(()),
        "bind"
    );
    check!(
        root.stat_at(path("/tmp/s")).map(|s| s.kind) == Ok(KIND_SOCKET),
        "the address is a socket node"
    );
    check!(
        root.open(path("/tmp/s"), READ, 0).err() == Some(Error::Invalid),
        "a socket node does not open"
    );
    let other = root.open_socket().map_err(|_| ())?;
    check!(
        root.bind_socket(cap_of(&other), path("/tmp/s"), 0o600) == Err(Error::AddressInUse),
        "one socket per address"
    );
    check!(
        root.connect_socket(cap_of(&other), path("/tmp/s")) == Err(Error::ConnectionRefused),
        "refused before listen"
    );
    check!(server.listen(4) == Ok(()), "listen");
    check!(
        server.accept(false).err() == Some(Error::WouldBlock),
        "nothing to accept yet"
    );
    check!(server.poll(READY_READ, None) == Ok(0), "no pending connection");
    check!(root.connect_socket(cap_of(&other), path("/tmp/s")) == Ok(()), "connect");
    check!(
        server.poll(READY_READ, None) == Ok(READY_READ),
        "a connection is pending"
    );
    let served = server.accept_connection(true).map_err(|_| ())?;
    check!(other.write(data(b"hi")) == Ok(2), "client writes");
    check!(
        served.read(10).map(|d| d.as_slice() == b"hi") == Ok(true),
        "server reads"
    );
    check!(served.write(data(b"yo")) == Ok(2), "server writes");
    check!(
        other.read(10).map(|d| d.as_slice() == b"yo") == Ok(true),
        "client reads"
    );
    check!(
        root.connect_socket(cap_of(&other), path("/tmp/s")) == Err(Error::AlreadyConnected),
        "connect twice"
    );
    let late = root.open_socket().map_err(|_| ())?;
    let listener = vfs::handle(Cap::Slot(server.endpoint().0)).map_err(|_| ())?;
    let (done, worker) = background(move || listener.accept_connection(true).map(|c| c.release()))?;
    check!(settled_without(&done), "accept waits for a client");
    check!(
        root.connect_socket(cap_of(&late), path("/tmp/s")) == Ok(()),
        "late connect"
    );
    check!(worker.join().map(|r| r.is_ok()) == Ok(true), "waiting accept wakes");
    check!(
        late.read(10).map(|d| d.as_slice().is_empty()) == Ok(true),
        "the accepted end was closed"
    );
    for socket in [served, other, late, server] {
        socket.release().map_err(|_| ())?;
    }
    let stray = root.open_socket().map_err(|_| ())?;
    check!(
        root.connect_socket(cap_of(&stray), path("/tmp/s")) == Err(Error::ConnectionRefused),
        "refused after the listener closes"
    );
    stray.release().map_err(|_| ())?;
    check!(root.remove(path("/tmp/s"), false) == Ok(()), "unlink the address");
    Ok(())
}

fn background<T: Send + 'static>(
    job: impl FnOnce() -> T + Send + 'static,
) -> Result<(Arc<AtomicBool>, thread::JoinHandle<T>), ()> {
    let done = Arc::new(AtomicBool::new(false));
    let flag = done.clone();
    let worker = thread::spawn(move || {
        let out = job();
        flag.store(true, Ordering::Release);
        out
    })
    .map_err(|_| ())?;
    Ok((done, worker))
}

fn settled_without(done: &AtomicBool) -> bool {
    for _ in 0..SETTLE_YIELDS {
        sys::yield_now();
    }
    !done.load(Ordering::Acquire)
}

fn fill(w: &Client) -> Outcome {
    let mut filled = 0;
    while filled < PIPE_BYTES {
        let n = (PIPE_BYTES - filled).min(IO_BYTES);
        let chunk: Vec<u8> = (filled..filled + n).map(pattern).collect();
        check!(w.write(data(&chunk)) == Ok(n as u32), "fill at {filled}");
        filled += n;
    }
    Ok(())
}

fn blocking_pipes(root: &Client) -> Outcome {
    let (r, w) = root.open_pipe().map_err(|_| ())?;
    let reader = vfs::handle(Cap::Slot(r.endpoint().0)).map_err(|_| ())?;
    let (done, worker) = background(move || reader.read(100))?;
    check!(settled_without(&done), "read waits for data");
    check!(w.write(data(b"late")) == Ok(4), "write wakes the reader");
    check!(
        worker.join().map(|b| b.as_slice() == b"late") == Ok(true),
        "reader got the data"
    );
    let reader = vfs::handle(Cap::Slot(r.endpoint().0)).map_err(|_| ())?;
    let (done, worker) = background(move || reader.read(100))?;
    check!(settled_without(&done), "read waits again");
    w.release().map_err(|_| ())?;
    check!(
        worker.join().map(|b| b.as_slice().is_empty()) == Ok(true),
        "closing the writer gives end of file"
    );
    r.release().map_err(|_| ())?;

    let (r, w) = root.open_pipe().map_err(|_| ())?;
    fill(&w)?;
    let writer = vfs::handle(Cap::Slot(w.endpoint().0)).map_err(|_| ())?;
    let (done, worker) = background(move || writer.write(data(&[0xee; 100])))?;
    check!(settled_without(&done), "write waits for room");
    check!(
        r.read(IO_BYTES as u32).map(|b| b.as_slice().len()) == Ok(IO_BYTES),
        "read makes room"
    );
    check!(worker.join() == Ok(100), "blocked writer finished");
    let mut rest = Vec::new();
    while rest.len() < PIPE_BYTES - IO_BYTES + 100 {
        let got = r.read(IO_BYTES as u32).map_err(|_| ())?;
        rest.extend_from_slice(got.as_slice());
    }
    let expected = (IO_BYTES..PIPE_BYTES).map(pattern).chain([0xee; 100]);
    check!(rest.iter().copied().eq(expected), "bytes stay in order");
    fill(&w)?;
    let writer = vfs::handle(Cap::Slot(w.endpoint().0)).map_err(|_| ())?;
    let (done, worker) = background(move || writer.write(data(b"never")))?;
    check!(settled_without(&done), "write waits for room again");
    r.release().map_err(|_| ())?;
    check!(
        worker.join() == Err(Error::BrokenPipe),
        "closing the reader breaks the writer"
    );
    w.release().map_err(|_| ())
}

fn pipe_stream(root: &Client) -> Outcome {
    let (r, w) = root.open_pipe().map_err(|_| ())?;
    let (_, worker) = background(move || {
        let source: Vec<u8> = (0..STREAM_BYTES).map(pattern).collect();
        let sent = w.write_all(&source);
        let closed = w.release();
        sent.and(closed)
    })?;
    let mut got = Vec::new();
    loop {
        match r.read(IO_BYTES as u32) {
            Ok(b) if b.as_slice().is_empty() => break,
            Ok(b) => got.extend_from_slice(b.as_slice()),
            Err(e) => {
                println!("  read gave {e:?}");
                return Err(());
            }
        }
    }
    check!(worker.join() == Ok(()), "writer finished");
    check!(got.len() == STREAM_BYTES, "stream length {}", got.len());
    check!(got.iter().copied().eq((0..STREAM_BYTES).map(pattern)), "stream content");
    r.release().map_err(|_| ())
}

fn claim(root: &Client) -> Outcome {
    let other = service().and_then(|ep| vfs::attach(ep).ok()).ok_or(())?;
    let (r, w) = root.open_pipe().map_err(|_| ())?;
    check!(
        other.claim(Cap::Slot(w.endpoint().0)) == Ok(()),
        "claim into another session"
    );
    check!(
        other.claim(Cap::Slot(w.endpoint().0)) == Ok(()),
        "claim twice is harmless"
    );
    let stranger = hxrt::ipc::Notification::new().map_err(|_| ())?;
    check!(
        root.claim(Cap::Slot(stranger.0)) == Err(Error::BadHandle),
        "a foreign capability cannot be claimed"
    );
    let _ = stranger.destroy();
    check!(root.reap() == Ok(0), "no dead sessions to reap");
    other.release().map_err(|_| ())?;
    check!(
        w.write(data(b"kept")) == Ok(4),
        "claimed handle outlives the other root"
    );
    w.release().map_err(|_| ())?;
    check!(
        r.read(16).map(|b| b.as_slice() == b"kept") == Ok(true),
        "data from the claimed writer"
    );
    check!(
        r.read(16).map(|b| b.as_slice().is_empty()) == Ok(true),
        "end of file once it is closed"
    );
    r.release().map_err(|_| ())
}

fn reclaim(root: &Client) -> Outcome {
    let frequency = hxrt::start_info().map_or(0, |si| si.counter_frequency as u64);
    let deadline = sys::counter() + RECLAIM_SECONDS * frequency;
    let mut held = Vec::new();
    while held.len() < RECLAIM_HANDLES {
        match root.open_path(PATTERN, READ, 0) {
            Ok(h) => held.push(h),
            Err(Error::TooManyHandles) if sys::counter() < deadline => sys::yield_now(),
            Err(e) => {
                println!("  open {} gave {e:?}", held.len());
                return Err(());
            }
        }
    }
    for h in held {
        h.release().map_err(|_| ())?;
    }
    let tmp = root.open_path("/tmp", READ, 0).map_err(|_| ())?;
    let usage = tmp.fs_stat().map_err(|_| ())?;
    check!(
        usage.free == usage.blocks,
        "unlinked file of the dead client freed: {usage:?}"
    );
    check!(
        usage.free_files == usage.files - 1,
        "only the root node left: {usage:?}"
    );
    tmp.release().map_err(|_| ())
}
