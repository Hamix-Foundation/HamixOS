#![no_std]
#![no_main]

extern crate alloc;

use alloc::format;
use alloc::vec::Vec;

use hxproto::proc::signal::{SIGCONT, SIGSTOP, SIGTERM};
use hxproto::proc::{
    ANY_CHILD, ARGS_BYTES, CONTINUED, Client, EXITED, Error, Exit, FAULTED, KILLED, PATH_BYTES, REPORT_CONTINUED,
    REPORT_STOPPED, SIGNALED, STDERR, STDIN, STDOUT, STOPPED,
};
use hxproto::vfs;
use hxproto::{Bytes, Cap};
use hxrt::ipc::{Endpoint, Notification};
use hxrt::println;

hxrt::main!(main);

const PASS: &str = "HXPROC-TEST: PASS";
const FAIL: &str = "HXPROC-TEST: FAIL";
const SERVICE: &str = "/svc/proc";
const PROGRAM: &str = "bin/hxproc-test";
const CRASH_ADDRESS: usize = 0x10;
const FAILED: i32 = 1;
const INIT_PID: u64 = 1;
const ABANDONED_CODE: i32 = 5;
const NO_STDOUT: i32 = 3;
const WRITE_FAILED: i32 = 4;
const GROWN_MIB: u64 = 20;
const OVER_QUOTA_MIB: u64 = 48;
const REFUSED: i32 = 2;
const MIB: usize = 1 << 20;
const PAGE: usize = 4096;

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

fn main() -> i32 {
    let args: Vec<&[u8]> = hxrt::args().skip(1).collect();
    let outcome = match args.as_slice() {
        [] => tester(),
        [b"exit", code] => return number(code).map_or(FAILED, |c| c as i32),
        [b"crash"] => {
            unsafe { (CRASH_ADDRESS as *mut usize).write_volatile(0) };
            Err(())
        }
        [b"sleep"] => sleep(),
        [b"spin"] => loop {
            core::hint::spin_loop();
        },
        [b"grow", mib] => return number(mib).map_or(FAILED, grow),
        [b"family"] => family(),
        [b"child", ppid] => number(ppid).ok_or(()).and_then(child),
        [b"orphan"] => orphan(),
        [b"abandoned", ppid] => return number(ppid).map_or(FAILED, abandoned),
        [b"fdcheck"] => match (hxrt::lookup(STDIN), hxrt::lookup(STDOUT), hxrt::lookup(STDERR)) {
            (None, Some(_), None) if hxrt::lookup("/svc/initrd").is_none() => Ok(()),
            _ => Err(()),
        },
        [b"print", words @ ..] => return print(words),
        [b"readline"] => return readline(),
        [b"upper"] => return upper(),
        [b"initcheck"] => parent().and_then(|c| match c.getppid() {
            Ok(INIT_PID) => Ok(()),
            _ => Err(()),
        }),
        _ => Err(()),
    };
    if outcome.is_ok() { 0 } else { FAILED }
}

fn print(words: &[&[u8]]) -> i32 {
    let Some(out) = vfs::stream(STDOUT) else {
        return NO_STDOUT;
    };
    let mut line = words.join(&b' ');
    line.push(b'\n');
    match out.write_all(&line) {
        Ok(()) => 0,
        Err(_) => WRITE_FAILED,
    }
}

fn readline() -> i32 {
    let (Some(input), Some(out)) = (vfs::stream(STDIN), vfs::stream(STDOUT)) else {
        return NO_STDOUT;
    };
    let mut line = Vec::new();
    while !line.ends_with(b"\n") {
        match input.read(vfs::IO_BYTES as u32) {
            Ok(chunk) if chunk.as_slice().is_empty() => break,
            Ok(chunk) => line.extend_from_slice(chunk.as_slice()),
            Err(_) => return WRITE_FAILED,
        }
    }
    let text = core::str::from_utf8(&line).unwrap_or("?").trim_end();
    match out.write_all(format!("child read {text}\n").as_bytes()) {
        Ok(()) => 0,
        Err(_) => WRITE_FAILED,
    }
}

fn upper() -> i32 {
    let (Some(input), Some(out)) = (vfs::stream(STDIN), vfs::stream(STDOUT)) else {
        return NO_STDOUT;
    };
    loop {
        match input.read(vfs::IO_BYTES as u32) {
            Ok(chunk) if chunk.as_slice().is_empty() => return 0,
            Ok(chunk) => {
                if out.write_all(&chunk.as_slice().to_ascii_uppercase()).is_err() {
                    return WRITE_FAILED;
                }
            }
            Err(_) => return WRITE_FAILED,
        }
    }
}

fn number(bytes: &[u8]) -> Option<u64> {
    core::str::from_utf8(bytes).ok()?.parse().ok()
}

fn parent() -> Result<Client, ()> {
    let si = hxrt::start_info().ok_or(())?;
    Client::connect(Endpoint(si.parent)).map_err(|_| ())
}

fn spawn(c: &Client, args: &[&str]) -> Result<u64, Error> {
    let path = Bytes::<PATH_BYTES>::from_slice(PROGRAM.as_bytes()).ok_or(Error::BadArguments)?;
    let joined = args.join("\0");
    let args = Bytes::<ARGS_BYTES>::from_slice(joined.as_bytes()).ok_or(Error::BadArguments)?;
    c.spawn(path, args)
}

struct Watch(Notification);

impl Watch {
    fn new(c: &Client) -> Result<Self, ()> {
        let n = Notification::new().map_err(|_| ())?;
        c.notify(Cap::Slot(n.mint(1).map_err(|_| ())?.0)).map_err(|_| ())?;
        Ok(Self(n))
    }

    fn event(&self, c: &Client, pid: u64, report: u8) -> Result<Exit, Error> {
        loop {
            match c.wait_event(pid, false, report)? {
                Some(exit) => return Ok(exit),
                None => {
                    self.0.wait();
                }
            }
        }
    }

    fn wait(&self, c: &Client, pid: u64) -> Result<Exit, Error> {
        loop {
            match c.wait(pid)? {
                Some(exit) => return Ok(exit),
                None => {
                    self.0.wait();
                }
            }
        }
    }
}

fn sleep() -> Outcome {
    let n = Notification::new().map_err(|_| ())?;
    loop {
        n.wait();
    }
}

fn family() -> Outcome {
    let c = parent()?;
    let me = c.getpid().map_err(|_| ())?;
    let parent_pid = c.getppid();
    check!(
        parent_pid.is_ok_and(|p| p == 0 || p == INIT_PID),
        "parent of a family: {parent_pid:?}"
    );
    let watch = Watch::new(&c)?;
    let kid = spawn(&c, &["child", &format!("{me}")]).map_err(|_| ())?;
    check!(kid != me, "child got the parent's pid");
    let done = watch.wait(&c, kid);
    check!(
        done == Ok(Exit {
            pid: kid,
            how: EXITED,
            code: 0
        }),
        "grandchild: {done:?}"
    );
    let three = spawn(&c, &["exit", "3"]).map_err(|_| ())?;
    let done = watch.wait(&c, ANY_CHILD);
    check!(
        done == Ok(Exit {
            pid: three,
            how: EXITED,
            code: 3
        }),
        "exit 3: {done:?}"
    );
    check!(c.wait(ANY_CHILD) == Err(Error::NoChild), "family has more children");
    Ok(())
}

fn child(expected: u64) -> Outcome {
    let c = parent()?;
    let me = c.getpid().map_err(|_| ())?;
    check!(c.getppid() == Ok(expected) && me != expected, "getppid");
    Ok(())
}

fn orphan() -> Outcome {
    let c = parent()?;
    let me = c.getpid().map_err(|_| ())?;
    spawn(&c, &["abandoned", &format!("{me}")]).map(|_| ()).map_err(|_| ())
}

fn abandoned(original: u64) -> i32 {
    let Ok(c) = parent() else { return FAILED };
    while c.getppid() == Ok(original) {
        hxrt::sys::yield_now();
    }
    ABANDONED_CODE
}

fn tester() -> Outcome {
    let Some(ep) = hxrt::lookup(SERVICE) else {
        println!("hxproc-test: no {SERVICE}");
        return Err(());
    };
    let Ok(c) = Client::connect(Endpoint(ep)) else {
        println!("hxproc-test: cannot connect");
        return Err(());
    };
    let steps: [Step; 8] = [
        ("refusals", refusals),
        ("exit codes", exit_codes),
        ("kill", kill),
        ("stops without a signal runtime", stops),
        ("families", families),
        ("several children", several),
        ("standard streams", streams),
        ("memory growth", growth),
    ];
    for (name, step) in steps {
        println!("hxproc-test: {name}");
        if step(&c).is_err() {
            println!("{FAIL}");
            return Err(());
        }
    }
    println!("{PASS}");
    Ok(())
}

fn streams(c: &Client) -> Outcome {
    let watch = Watch::new(c)?;
    let path = Bytes::<PATH_BYTES>::from_slice(PROGRAM.as_bytes()).ok_or(())?;
    let own = Cap::Slot(c.endpoint().0);
    check!(
        c.spawn_io(path, Bytes::new(), [None, Some(own), None]) == Err(Error::BadArguments),
        "hxproc's own endpoint as a stream"
    );
    let token = Notification::new().map_err(|_| ())?;
    let args = Bytes::<ARGS_BYTES>::from_slice(b"fdcheck").ok_or(())?;
    let pid = c
        .spawn_io(path, args, [None, Some(Cap::Slot(token.0)), None])
        .map_err(|e| println!("  spawn_io: {e:?}"))?;
    let done = watch.wait(c, pid);
    check!(
        done == Ok(Exit {
            pid,
            how: EXITED,
            code: 0
        }),
        "fdcheck child: {done:?}"
    );
    let args = Bytes::<ARGS_BYTES>::from_slice(b"print\0nothing").ok_or(())?;
    let pid = c.spawn(path, args).map_err(|_| ())?;
    let done = watch.wait(c, pid);
    check!(
        done.map(|e| e.code) == Ok(NO_STDOUT as i64),
        "print without a stream: {done:?}"
    );
    token.destroy().map_err(|_| ())
}

fn refusals(c: &Client) -> Outcome {
    check!(c.getpid() == Err(Error::NotAProcess), "an outside client has a pid");
    check!(c.getppid() == Err(Error::NotAProcess), "an outside client has a parent");
    check!(c.wait(ANY_CHILD) == Err(Error::NoChild), "wait without children");
    check!(c.kill(99) == Err(Error::NoChild), "kill of a stranger");
    let missing = Bytes::<PATH_BYTES>::from_slice(b"bin/missing").ok_or(())?;
    check!(
        c.spawn(missing, Bytes::new()) == Err(Error::NotFound),
        "spawn of a missing program"
    );
    Ok(())
}

fn exit_codes(c: &Client) -> Outcome {
    let watch = Watch::new(c)?;
    let pid = spawn(c, &["exit", "7"]).map_err(|e| println!("  spawn: {e:?}"))?;
    let done = watch.wait(c, pid);
    check!(
        done == Ok(Exit {
            pid,
            how: EXITED,
            code: 7
        }),
        "exit 7: {done:?}"
    );
    check!(c.wait(pid) == Err(Error::NoChild), "reaped twice");
    let pid = spawn(c, &["crash"]).map_err(|_| ())?;
    let done = watch.wait(c, pid);
    check!(
        done == Ok(Exit {
            pid,
            how: FAULTED,
            code: hxproto::proc::signal::SIGSEGV.into()
        }),
        "crash: {done:?}"
    );
    Ok(())
}

fn kill(c: &Client) -> Outcome {
    let watch = Watch::new(c)?;
    let pid = spawn(c, &["sleep"]).map_err(|_| ())?;
    check!(c.wait(pid) == Ok(None), "a sleeping child finished");
    check!(c.kill(pid) == Ok(()), "kill");
    check!(c.kill(pid) == Err(Error::NoChild), "killed twice");
    let done = watch.wait(c, pid);
    check!(
        done == Ok(Exit {
            pid,
            how: KILLED,
            code: 0
        }),
        "killed: {done:?}"
    );
    Ok(())
}

fn stopped(c: &Client, watch: &Watch, pid: u64) -> Outcome {
    check!(c.signal(pid, SIGSTOP) == Ok(()), "SIGSTOP");
    let stopped = watch.event(c, pid, REPORT_STOPPED);
    let expected = Exit {
        pid,
        how: STOPPED,
        code: i64::from(SIGSTOP),
    };
    check!(stopped == Ok(expected), "stopped: {stopped:?}");
    Ok(())
}

fn stops(c: &Client) -> Outcome {
    let watch = Watch::new(c)?;
    for role in ["sleep", "spin"] {
        let pid = spawn(c, &[role]).map_err(|_| ())?;
        stopped(c, &watch, pid)?;
        check!(c.signal(pid, SIGCONT) == Ok(()), "SIGCONT to {role}");
        let continued = watch.event(c, pid, REPORT_CONTINUED);
        let expected = Exit {
            pid,
            how: CONTINUED,
            code: 0,
        };
        check!(continued == Ok(expected), "{role} continued: {continued:?}");
        stopped(c, &watch, pid)?;
        check!(c.signal(pid, SIGTERM) == Ok(()), "SIGTERM to a stopped {role}");
        check!(c.wait(pid) == Ok(None), "a stopped {role} holds SIGTERM");
        check!(c.signal(pid, SIGCONT) == Ok(()), "SIGCONT with SIGTERM held");
        let ended = watch.wait(c, pid);
        let expected = Exit {
            pid,
            how: SIGNALED,
            code: i64::from(SIGTERM),
        };
        check!(ended == Ok(expected), "held SIGTERM ends {role}: {ended:?}");
    }
    Ok(())
}

fn families(c: &Client) -> Outcome {
    let watch = Watch::new(c)?;
    for role in ["family", "orphan"] {
        let pid = spawn(c, &[role]).map_err(|_| ())?;
        let done = watch.wait(c, pid);
        check!(
            done == Ok(Exit {
                pid,
                how: EXITED,
                code: 0
            }),
            "{role}: {done:?}"
        );
    }
    Ok(())
}

fn grow(mib: u64) -> i32 {
    hxproto::proc::grow_from_parent();
    let bytes = mib as usize * MIB;
    let mut block: Vec<u8> = Vec::new();
    if block.try_reserve_exact(bytes).is_err() {
        return REFUSED;
    }
    block.resize(bytes, 0);
    for page in block.chunks_mut(PAGE) {
        page[0] = 1;
    }
    let touched = block.iter().step_by(PAGE).filter(|&&b| b == 1).count();
    if touched == bytes / PAGE { 0 } else { FAILED }
}

fn growth(c: &Client) -> Outcome {
    check!(
        c.memory(20) == Err(Error::NotAProcess),
        "a stranger asks for memory: {:?}",
        c.memory(20)
    );
    let watch = Watch::new(c)?;
    for (mib, code) in [(GROWN_MIB, 0), (OVER_QUOTA_MIB, REFUSED)] {
        let words = format!("{mib}");
        let pid = spawn(c, &["grow", &words]).map_err(|_| ())?;
        let done = watch.wait(c, pid);
        let expected = Exit {
            pid,
            how: EXITED,
            code: i64::from(code),
        };
        check!(done == Ok(expected), "grow {mib} MiB: {done:?}");
    }
    Ok(())
}

fn several(c: &Client) -> Outcome {
    let watch = Watch::new(c)?;
    let mut pids = Vec::new();
    for code in 1..=3 {
        pids.push((spawn(c, &["exit", &format!("{code}")]).map_err(|_| ())?, code));
    }
    for _ in 0..pids.len() {
        let done = watch.wait(c, ANY_CHILD).map_err(|e| println!("  wait: {e:?}"))?;
        let expected = pids.iter().position(|&(p, code)| p == done.pid && code == done.code);
        check!(done.how == EXITED && expected.is_some(), "unexpected exit {done:?}");
        pids.retain(|&(p, _)| p != done.pid);
    }
    check!(c.wait(ANY_CHILD) == Err(Error::NoChild), "children left");
    Ok(())
}
