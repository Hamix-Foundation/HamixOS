use hxlibc_link as _;
use std::cell::Cell;
use std::collections::HashMap;
use std::io::{ErrorKind, Read, Seek, SeekFrom, Write};
use std::os::unix::process::CommandExt;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Barrier, Condvar, Mutex, OnceLock, RwLock, mpsc};
use std::time::{Duration, Instant, SystemTime};

const WORKERS: u64 = 4;
const ROUNDS: u64 = 1000;
const NAP: Duration = Duration::from_millis(20);
const DIR: &str = "/tmp/hxstd";
const CHILD_NAPS: [&str; 2] = ["2", "1"];
const CHILDREN_BUDGET: Duration = Duration::from_secs(10);
const HELPER: &str = "/bin/hxlibc-test";
const LIMIT_REACHED: i32 = 35;
const SELF: &str = "/bin/hxstd-test";

static DROPPED: AtomicUsize = AtomicUsize::new(0);

struct Tracked(Cell<u32>);

impl Drop for Tracked {
    fn drop(&mut self) {
        DROPPED.fetch_add(1, Ordering::SeqCst);
    }
}

thread_local! {
    static TRACKED: Tracked = const { Tracked(Cell::new(0)) };
    static SEEDED: Cell<u64> = const { Cell::new(SEED) };
}

const SEED: u64 = 0x5eed_0f71;

type Check = Result<(), String>;
type Named = (&'static str, fn() -> Check);

fn ensure(ok: bool, what: &str) -> Check {
    if ok { Ok(()) } else { Err(what.to_string()) }
}

fn io<T>(r: std::io::Result<T>, what: &str) -> Result<T, String> {
    r.map_err(|e| format!("{what}: {e}"))
}

fn threads() -> Check {
    let total = Arc::new(Mutex::new(0u64));
    let workers: Vec<_> = (0..WORKERS)
        .map(|i| {
            let total = total.clone();
            std::thread::spawn(move || {
                for _ in 0..ROUNDS {
                    *total.lock().unwrap() += i;
                }
                i
            })
        })
        .collect();
    let joined: u64 = workers.into_iter().map(|w| w.join().unwrap()).sum();
    let expected: u64 = (0..WORKERS).sum();
    ensure(joined == expected, "join values")?;
    ensure(*total.lock().unwrap() == expected * ROUNDS, "mutex total")?;
    let barrier = Barrier::new(WORKERS as usize);
    let shared = RwLock::new(0u64);
    std::thread::scope(|s| {
        for _ in 0..WORKERS {
            s.spawn(|| {
                barrier.wait();
                *shared.write().unwrap() += 1;
            });
        }
    });
    ensure(
        *shared.read().unwrap() == WORKERS,
        "scoped threads with barrier and rwlock",
    )?;
    println!("hxstd-test: threads ok");
    Ok(())
}

fn channels() -> Check {
    let (tx, rx) = mpsc::channel();
    for i in 0..WORKERS {
        let tx = tx.clone();
        std::thread::spawn(move || tx.send(i).unwrap());
    }
    drop(tx);
    let sum: u64 = rx.iter().sum();
    ensure(sum == (0..WORKERS).sum(), "mpsc sum")?;
    let once = OnceLock::new();
    std::thread::scope(|s| {
        for i in 0..WORKERS {
            let once = &once;
            s.spawn(move || {
                once.get_or_init(|| i);
            });
        }
    });
    ensure(once.get().is_some_and(|&v| v < WORKERS), "once lock")?;
    println!("hxstd-test: channels ok");
    Ok(())
}

fn waiting() -> Check {
    let pair = Arc::new((Mutex::new(false), Condvar::new()));
    let start = Instant::now();
    let (lock, cv) = &*pair;
    let (guard, timeout) = cv.wait_timeout(lock.lock().unwrap(), NAP).unwrap();
    drop(guard);
    ensure(timeout.timed_out() && start.elapsed() >= NAP, "condvar timeout")?;
    let signaller = pair.clone();
    let waker = std::thread::spawn(move || {
        std::thread::sleep(NAP);
        let (lock, cv) = &*signaller;
        *lock.lock().unwrap() = true;
        cv.notify_all();
    });
    let ready = cv.wait_while(lock.lock().unwrap(), |ready| !*ready).unwrap();
    ensure(*ready, "condvar notify")?;
    drop(ready);
    waker.join().unwrap();
    let parked = std::thread::current();
    let unparker = std::thread::spawn(move || parked.unpark());
    std::thread::park_timeout(Duration::from_secs(5));
    unparker.join().unwrap();
    let start = Instant::now();
    std::thread::sleep(NAP);
    ensure(start.elapsed() >= NAP, "sleep length")?;
    let since_epoch = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH);
    ensure(since_epoch.is_ok_and(|d| d.as_secs() > 0), "system time")?;
    println!("hxstd-test: waiting ok");
    Ok(())
}

fn waiting_for_children() -> Check {
    let naps: Vec<_> = CHILD_NAPS
        .iter()
        .map(|nap| {
            let waiter = std::thread::spawn(move || Command::new("/bin/sleep").arg(nap).status());
            std::thread::sleep(NAP);
            waiter
        })
        .collect();
    let started = Instant::now();
    while naps.iter().any(|n| !n.is_finished()) {
        ensure(
            started.elapsed() < CHILDREN_BUDGET,
            "each thread hears about its own child",
        )?;
        std::thread::sleep(NAP);
    }
    println!("hxstd-test: threads waiting for children ok");
    Ok(())
}

fn thread_locals() -> Check {
    let seen = std::thread::spawn(|| SEEDED.get()).join().unwrap();
    ensure(seen == SEED && SEEDED.get() == SEED, "thread local initial value")?;
    let before = DROPPED.load(Ordering::SeqCst);
    std::thread::spawn(|| TRACKED.with(|t| t.0.set(1))).join().unwrap();
    ensure(DROPPED.load(Ordering::SeqCst) == before + 1, "thread local destructor")?;
    println!("hxstd-test: thread locals ok");
    Ok(())
}

fn files() -> Check {
    let _ = std::fs::remove_dir_all(DIR);
    io(std::fs::create_dir_all(format!("{DIR}/inner")), "create_dir_all")?;
    let path = format!("{DIR}/note.txt");
    let mut file = io(std::fs::File::create(&path), "create")?;
    io(file.write_all("Привіт, std!\n".as_bytes()), "write")?;
    io(file.write_all(b"second line\n"), "write")?;
    drop(file);
    let text = io(std::fs::read_to_string(&path), "read_to_string")?;
    ensure(text == "Привіт, std!\nsecond line\n", "file contents")?;
    let meta = io(std::fs::metadata(&path), "metadata")?;
    ensure(meta.is_file() && meta.len() == text.len() as u64, "metadata")?;
    let mut file = io(std::fs::File::open(&path), "open")?;
    io(file.seek(SeekFrom::Start(text.find("second").unwrap() as u64)), "seek")?;
    let mut tail = String::new();
    io(file.read_to_string(&mut tail), "read tail")?;
    ensure(tail == "second line\n", "seek and read")?;
    let moved = format!("{DIR}/inner/moved.txt");
    io(std::fs::rename(&path, &moved), "rename")?;
    let mut names: Vec<_> = io(std::fs::read_dir(DIR), "read_dir")?
        .filter_map(|e| e.ok())
        .map(|e| e.file_name().into_string().unwrap())
        .collect();
    names.sort();
    ensure(names == ["inner"], "directory listing")?;
    ensure(std::fs::metadata(&path).is_err(), "renamed file gone")?;
    let canonical = io(
        std::fs::canonicalize(format!("{DIR}/inner/../inner/moved.txt")),
        "canonicalize",
    )?;
    ensure(canonical.to_str() == Some(moved.as_str()), "canonical path")?;
    io(std::fs::remove_dir_all(DIR), "remove_dir_all")?;
    ensure(std::fs::metadata(DIR).is_err(), "directory removed")?;
    println!("hxstd-test: files ok");
    Ok(())
}

fn forked_processes() -> Check {
    ensure(
        io(std::env::current_exe(), "current_exe")?.to_str() == Some(SELF),
        "path of this program",
    )?;
    let mut limited = Command::new("id");
    let shown = io(
        limited.arg("-u").uid(1001).gid(1001).output(),
        "a child with another user",
    )?;
    ensure(shown.stdout == b"1001\n", "user of a child")?;
    let mut refusing = Command::new(HELPER);
    unsafe { refusing.pre_exec(|| Err(std::io::Error::from_raw_os_error(LIMIT_REACHED))) };
    ensure(
        refusing
            .status()
            .is_err_and(|e| e.raw_os_error() == Some(LIMIT_REACHED)),
        "an error before exec",
    )?;
    let mut missing = Command::new("/bin/nosuch");
    unsafe { missing.pre_exec(|| Ok(())) };
    ensure(
        missing.status().is_err_and(|e| e.kind() == ErrorKind::NotFound),
        "a missing program after fork",
    )?;
    let mut elsewhere = Command::new("/bin/pwd");
    unsafe { elsewhere.pre_exec(|| std::env::set_current_dir("/etc")) };
    ensure(
        io(elsewhere.output(), "pwd after fork")?.stdout == b"/etc\n",
        "work before exec",
    )
}

fn processes() -> Check {
    let status = io(Command::new(HELPER).args(["exit", "7"]).status(), "status")?;
    ensure(status.code() == Some(7), "exit code")?;
    let printed = io(Command::new(HELPER).args(["print", "з", "std"]).output(), "output")?;
    ensure(
        printed.status.success() && printed.stdout == "з std\n".as_bytes(),
        "captured stdout",
    )?;
    let shown = io(
        Command::new(HELPER)
            .args(["env", "HXSTD_CHILD"])
            .env("HXSTD_CHILD", "передано")
            .output(),
        "env",
    )?;
    ensure(shown.stdout == "передано\n".as_bytes(), "child environment")?;
    let mut upper = io(
        Command::new(HELPER)
            .arg("upper")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn(),
        "spawn with pipes",
    )?;
    let mut input = upper.stdin.take().ok_or("no stdin pipe")?;
    io(input.write_all(b"pipe to child"), "write to child")?;
    drop(input);
    let shouted = io(upper.wait_with_output(), "wait_with_output")?;
    ensure(
        shouted.status.success() && shouted.stdout == b"PIPE TO CHILD",
        "child filter",
    )?;
    let quiet = io(
        Command::new(HELPER).args(["print", "x"]).stdout(Stdio::null()).status(),
        "null stdout",
    )?;
    ensure(quiet.success(), "null stdout status")?;
    let missing = Command::new("/bin/nosuch").status();
    ensure(
        missing.is_err_and(|e| e.kind() == ErrorKind::NotFound),
        "missing program",
    )?;
    let elsewhere = io(
        Command::new(HELPER).arg("pwd").current_dir("/tmp").output(),
        "current_dir",
    )?;
    ensure(elsewhere.stdout == b"/tmp\n", "child runs in current_dir")?;
    let failed = Command::new("/bin/nosuch").exec();
    ensure(
        failed.kind() == ErrorKind::NotFound,
        "exec of a missing program returns",
    )?;
    let replaced = io(Command::new(SELF).arg("exec").status(), "spawn an exec")?;
    ensure(replaced.code() == Some(9), "CommandExt::exec runs the new image")?;
    println!("hxstd-test: processes ok");
    Ok(())
}

fn environment() -> Check {
    let args: Vec<String> = std::env::args().collect();
    ensure(args.first().is_some_and(|a| a.ends_with("hxstd-test")), "argv[0]")?;
    unsafe { std::env::set_var("HXSTD", "так") };
    ensure(std::env::var("HXSTD").as_deref() == Ok("так"), "env var")?;
    let cwd = io(std::env::current_dir(), "current_dir")?;
    ensure(cwd.is_absolute(), "absolute cwd")?;
    let mut counts = HashMap::new();
    for word in "a b a c b a".split(' ') {
        *counts.entry(word).or_insert(0) += 1;
    }
    ensure(counts["a"] == 3 && counts.len() == 3, "hash map")?;
    let parallel = io(std::thread::available_parallelism(), "available_parallelism")?;
    println!("hxstd-test: environment ok, {parallel} cpus");
    Ok(())
}

fn mathematics() -> Check {
    let x = std::hint::black_box(1.0f64);
    let results = [
        (x.sin(), 0.841_470_984_807_896_5),
        (x.exp(), std::f64::consts::E),
        ((2.0 * x).powf(0.5), std::f64::consts::SQRT_2),
        ((-8.0 * x).cbrt(), -2.0),
        (x.atan2(-x), 3.0 * std::f64::consts::FRAC_PI_4),
        ((x as f32).ln() as f64, 0.0),
    ];
    let wrong = results
        .iter()
        .position(|&(got, expected)| (got - expected).abs() > 1e-15);
    ensure(wrong.is_none(), &format!("math result {wrong:?}"))
}

fn replace_self() -> ! {
    let e = Command::new(HELPER).args(["exit", "9"]).exec();
    println!("hxstd-test: exec failed: {e}");
    std::process::exit(3);
}

fn main() {
    if std::env::args().nth(1).as_deref() == Some("exec") {
        replace_self();
    }
    let checks: [Named; 10] = [
        ("environment", environment),
        ("threads", threads),
        ("channels", channels),
        ("waiting", waiting),
        ("waiting for children", waiting_for_children),
        ("thread locals", thread_locals),
        ("files", files),
        ("processes", processes),
        ("forked processes", forked_processes),
        ("mathematics", mathematics),
    ];
    for (name, check) in checks {
        if let Err(e) = check() {
            println!("HXSTD-TEST: FAIL {name}: {e}");
            std::process::exit(1);
        }
    }
    println!("HXSTD-TEST: PASS");
}
