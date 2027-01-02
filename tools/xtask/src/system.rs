use std::io::{Read, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Stdio};
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::time::{Duration, Instant};

use microhx_boot::panic_screen::Colour;

use crate::board::Board;
use crate::builder::{self, Account, Plan, Product};
use crate::screen::{self, Image};
use crate::{
    Arch, Boot, Firmware, IsoStart, Medium, NetCard, Options, UsbBus, build, qemu_command, radio, release, userland,
};

pub const MENU_TIMEOUT: u32 = 30;
const MENU_COUNTDOWN: &str = "Booting the selected entry in";
const BOOT_BUDGET: Duration = Duration::from_secs(300);
const STEP_BUDGET: Duration = Duration::from_secs(90);
const DOWNLOAD_BUDGET: Duration = Duration::from_secs(900);
const SWAP_BUDGET: Duration = Duration::from_secs(600);
const SWAP_HELD: &str = "hxlibc-test: swap held";
const VULKAN_BUDGET: Duration = Duration::from_secs(300);
const MONITOR_BUDGET: Duration = Duration::from_secs(60);
const SILENCE_BUDGETS_PER_STEP: u32 = 4;
const SNAPSHOT_SETTLE: Duration = Duration::from_millis(700);
const SNAPSHOTS_VARIABLE: &str = "HX_SNAPSHOTS";
const POLL: Duration = Duration::from_millis(100);
const ECHO_POLL: Duration = Duration::from_millis(5);
const NTP_BYTES: usize = 48;
const NTP_REQUEST: u8 = 0x23;
const NTP_ANSWER: u8 = 0x24;
const NTP_EPOCH: u64 = 2_208_988_800;
const NTP_LEAD: u64 = 1000;
const KEYS_PER_BATCH: usize = 8;
const KEYS_PER_PS2_BATCH: usize = 2;
const BANNER: &str = "Type 'help' for the shell's commands.";
const PROMPT: &str = "hx# ";
const USER_PROMPT: &str = "hx$ ";
const LOGIN_PROMPT: &str = "login: ";
const PASSWORD_PROMPT: &str = "Password:";
const SECRET_PAUSE: Duration = Duration::from_millis(200);
const ROOT_PASSWORD: &str = "root-secret";
const USER_PASSWORD: &str = "user-secret";
const EXPIRED_PASSWORD: &str = "stale-secret";
const BACKGROUND: Colour = Colour(0, 0, 0);
const SCREEN_LINE: &str = "echo screen check";
const SCREEN_ANSWER: &str = "screen check";
const UKRAINIAN: &str = "Привіт, HamixOS! Ґанок, їжак, Є.";
const VERSION: &str = env!("CARGO_PKG_VERSION");

struct Machine {
    child: Child,
    output: Receiver<Vec<u8>>,
    log: String,
    partial: Vec<u8>,
    seen: usize,
    monitor: UnixStream,
    socket: PathBuf,
    snapshots: Option<PathBuf>,
    keys_per_batch: usize,
    serial: Option<ChildStdin>,
}

fn key_name(c: char) -> Option<String> {
    let shifted = |base: &str| Some(format!("shift-{base}"));
    match c {
        'a'..='z' | '0'..='9' => Some(c.to_string()),
        'A'..='Z' => shifted(&c.to_ascii_lowercase().to_string()),
        ' ' => Some("spc".into()),
        '-' => Some("minus".into()),
        '_' => shifted("minus"),
        '.' => Some("dot".into()),
        '>' => shifted("dot"),
        ',' => Some("comma".into()),
        '<' => shifted("comma"),
        '/' => Some("slash".into()),
        '?' => shifted("slash"),
        '=' => Some("equal".into()),
        '+' => shifted("equal"),
        '|' => shifted("backslash"),
        '\\' => Some("backslash".into()),
        ';' => Some("semicolon".into()),
        ':' => shifted("semicolon"),
        '\'' => Some("apostrophe".into()),
        '"' => shifted("apostrophe"),
        '`' => Some("grave_accent".into()),
        '~' => shifted("grave_accent"),
        '[' => Some("bracket_left".into()),
        '{' => shifted("bracket_left"),
        ']' => Some("bracket_right".into()),
        '}' => shifted("bracket_right"),
        '!' => shifted("1"),
        '@' => shifted("2"),
        '#' => shifted("3"),
        '$' => shifted("4"),
        '%' => shifted("5"),
        '^' => shifted("6"),
        '&' => shifted("7"),
        '*' => shifted("8"),
        '(' => shifted("9"),
        ')' => shifted("0"),
        _ => None,
    }
}

fn key_event(key: &str, down: bool) -> String {
    format!("{{\"type\":\"key\",\"data\":{{\"down\":{down},\"key\":{{\"type\":\"qcode\",\"data\":\"{key}\"}}}}}}")
}

fn key_events(combo: &str) -> Vec<String> {
    let keys: Vec<&str> = combo.split('-').collect();
    let downs = keys.iter().map(|k| key_event(k, true));
    let ups = keys.iter().rev().map(|k| key_event(k, false));
    downs.chain(ups).collect()
}

impl Machine {
    fn pump(&mut self) -> Result<(), String> {
        let received = self.output.recv_timeout(POLL);
        self.take(received)
    }

    fn take(&mut self, received: Result<Vec<u8>, RecvTimeoutError>) -> Result<(), String> {
        match received {
            Ok(chunk) => {
                self.partial.extend_from_slice(&chunk);
                let complete = match std::str::from_utf8(&self.partial) {
                    Ok(_) => self.partial.len(),
                    Err(e) if e.error_len().is_none() => e.valid_up_to(),
                    Err(_) => self.partial.len(),
                };
                let text = String::from_utf8_lossy(&self.partial[..complete]).into_owned();
                self.partial.drain(..complete);
                print!("{text}");
                self.log.push_str(&text);
                Ok(())
            }
            Err(RecvTimeoutError::Timeout) => Ok(()),
            Err(RecvTimeoutError::Disconnected) => Err("qemu exited".into()),
        }
    }

    fn expect(&mut self, needle: &str, silence: Duration) -> Result<(), String> {
        let started = Instant::now();
        let mut quiet_since = started;
        let mut logged = self.log.len();
        loop {
            if let Some(at) = self.log[self.seen..].find(needle) {
                self.seen += at + needle.len();
                return Ok(());
            }
            if self.log[self.seen..].contains(SUITE_FAILED) {
                return Err(format!("a test suite failed while waiting for {needle:?}"));
            }
            self.pump().map_err(|e| format!("{e} while waiting for {needle:?}"))?;
            if self.log.len() != logged {
                logged = self.log.len();
                quiet_since = Instant::now();
            }
            if quiet_since.elapsed() > silence || started.elapsed() > silence * SILENCE_BUDGETS_PER_STEP {
                return Err(format!(
                    "no {needle:?} within {}s of silence ({}s in all)",
                    silence.as_secs(),
                    started.elapsed().as_secs()
                ));
            }
        }
    }

    fn snapshot(&mut self, name: &str) -> Result<(), String> {
        let Some(directory) = self.snapshots.clone() else {
            return Ok(());
        };
        std::thread::sleep(SNAPSHOT_SETTLE);
        let file = directory.join(format!("{name}.ppm"));
        self.qmp(&format!(
            "{{\"execute\":\"screendump\",\"arguments\":{{\"filename\":\"{}\"}}}}",
            file.display()
        ))
    }

    fn qmp(&mut self, command: &str) -> Result<(), String> {
        self.monitor
            .write_all(format!("{command}\n").as_bytes())
            .map_err(|e| format!("qemu qmp: {e}"))?;
        let deadline = Instant::now() + MONITOR_BUDGET;
        let mut reply = Vec::new();
        while Instant::now() < deadline {
            let mut buf = [0u8; 512];
            if let Ok(n) = self.monitor.read(&mut buf) {
                reply.extend_from_slice(&buf[..n]);
            }
            let text = String::from_utf8_lossy(&reply);
            for line in text.lines().filter(|l| !l.contains("\"event\"")) {
                if line.contains("\"return\"") {
                    return Ok(());
                }
                if line.contains("\"error\"") {
                    return Err(format!("qemu qmp refused {command}: {line}"));
                }
            }
        }
        Err(format!("qemu qmp did not answer {command}"))
    }

    fn keys(&mut self, combos: &[String]) -> Result<(), String> {
        let events: Vec<String> = combos.iter().flat_map(|combo| key_events(combo)).collect();
        self.qmp(&format!(
            "{{\"execute\":\"input-send-event\",\"arguments\":{{\"events\":[{}]}}}}",
            events.join(",")
        ))
    }

    fn press(&mut self, combo: &str) -> Result<(), String> {
        self.keys(&[combo.to_string()])
    }

    fn hold(&mut self, key: &str, time: Duration) -> Result<(), String> {
        send_input(self, &[key_event(key, true)])?;
        std::thread::sleep(time);
        send_input(self, &[key_event(key, false)])
    }

    fn hold_until(&mut self, key: &str, from: usize, mark: &str, count: usize) -> Result<(), String> {
        send_input(self, &[key_event(key, true)])?;
        let deadline = Instant::now() + STEP_BUDGET;
        while self.log[from..].matches(mark).count() < count {
            let received = self.output.recv_timeout(ECHO_POLL);
            self.take(received)?;
            if Instant::now() > deadline {
                return Err(format!("{key} did not repeat {count} times"));
            }
        }
        send_input(self, &[key_event(key, false)])
    }

    fn await_echo(&mut self, from: usize, typed: &str) -> Result<(), String> {
        let deadline = Instant::now() + STEP_BUDGET;
        while !self.log[from..].contains(typed) {
            let received = self.output.recv_timeout(ECHO_POLL);
            self.take(received)?;
            if Instant::now() > deadline {
                return Err(format!("no echo of {typed:?}"));
            }
        }
        Ok(())
    }

    fn type_over_serial(&mut self, line: &str) -> Option<Result<(), String>> {
        let serial = self.serial.as_mut()?;
        let sent = line.as_bytes().chunks(SERIAL_BATCH).try_for_each(|part| {
            serial.write_all(part)?;
            serial.flush()?;
            std::thread::sleep(SERIAL_PAUSE);
            Ok(())
        });
        let ended = sent
            .and_then(|()| serial.write_all(b"\r"))
            .and_then(|()| serial.flush());
        Some(ended.map_err(|e: std::io::Error| format!("qemu serial port: {e}")))
    }

    fn type_line(&mut self, line: &str) -> Result<(), String> {
        if let Some(typed) = self.type_over_serial(line) {
            return typed;
        }
        let combos = line
            .chars()
            .map(|c| key_name(c).ok_or_else(|| format!("no key for {c:?}")))
            .collect::<Result<Vec<_>, _>>()?;
        let from = self.log.len();
        let mut typed = 0;
        for batch in combos.chunks(self.keys_per_batch) {
            if typed > 0 {
                self.await_echo(from, &line[..typed])?;
            }
            self.keys(batch)?;
            typed += batch.len();
        }
        self.press("ret")
    }

    fn type_secret(&mut self, secret: &str) -> Result<(), String> {
        match self.type_over_serial(secret) {
            Some(typed) => typed,
            None => self.press_secret(secret),
        }
    }

    fn press_secret(&mut self, secret: &str) -> Result<(), String> {
        let combos = secret
            .chars()
            .map(|c| key_name(c).ok_or_else(|| format!("no key for {c:?}")))
            .collect::<Result<Vec<_>, _>>()?;
        for batch in combos.chunks(self.keys_per_batch) {
            self.keys(batch)?;
            std::thread::sleep(SECRET_PAUSE);
        }
        self.press("ret")
    }

    fn answer_secret(&mut self, question: &str, secret: &str) -> Result<(), String> {
        self.expect(question, STEP_BUDGET)?;
        self.type_secret(secret)
    }

    fn run(&mut self, line: &str, answer: &str) -> Result<(), String> {
        self.run_at(PROMPT, line, answer)
    }

    fn run_within(&mut self, line: &str, answer: &str, silence: Duration) -> Result<(), String> {
        self.expect(PROMPT, STEP_BUDGET)?;
        self.type_line(line)?;
        self.expect(answer, silence)
    }

    fn run_at(&mut self, prompt: &str, line: &str, answer: &str) -> Result<(), String> {
        self.expect(prompt, STEP_BUDGET)?;
        self.type_line(line)?;
        self.expect(answer, STEP_BUDGET)
    }

    fn answer(&mut self, question: &str, line: &str) -> Result<(), String> {
        self.expect(question, STEP_BUDGET)?;
        self.type_line(line)
    }

    fn log_in(&mut self, name: &str, password: Option<&str>) -> Result<(), String> {
        self.answer(LOGIN_PROMPT, name)?;
        if let Some(password) = password {
            self.answer_secret(PASSWORD_PROMPT, password)?;
        }
        self.expect(BANNER, STEP_BUDGET)
    }

    fn set_password(&mut self, prompt: &str, command: &str, password: &str) -> Result<(), String> {
        self.run_at(prompt, command, "Changing password for")?;
        self.answer_new_password(password)
    }

    fn answer_new_password(&mut self, password: &str) -> Result<(), String> {
        self.answer_secret("New Password:", password)?;
        self.answer_secret("Retype New Password:", password)
    }

    fn stopped(&mut self, budget: Duration) -> bool {
        let deadline = Instant::now() + budget;
        while Instant::now() < deadline {
            if let Ok(Some(_)) = self.child.try_wait() {
                return true;
            }
            let _ = self.pump();
        }
        false
    }
}

impl Drop for Machine {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = std::fs::remove_file(&self.socket);
    }
}

fn start(opts: &Options, scratch: &Path) -> Result<Machine, String> {
    let images = build(opts, true)?;
    std::fs::create_dir_all(scratch).map_err(|e| format!("{}: {e}", scratch.display()))?;
    let socket = scratch.join(format!("monitor-{}.sock", opts.arch.name()));
    let _ = std::fs::remove_file(&socket);
    let mut monitor = std::ffi::OsString::from("unix:");
    monitor.push(&socket);
    monitor.push(",server=on,wait=off");
    let mut child = qemu_command(opts, &images)?
        .arg("-qmp")
        .arg(monitor)
        .stdin(match opts.serial_only || matches!(opts.boot, Boot::Installed(_)) {
            true => Stdio::piped(),
            false => Stdio::null(),
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn()
        .map_err(|e| format!("qemu: {e}"))?;
    let serial = child.stdin.take();
    let mut stdout = child.stdout.take().ok_or("qemu: no stdout")?;
    let (tx, output) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut buf = [0u8; 4096];
        while let Ok(n) = stdout.read(&mut buf) {
            if n == 0 || tx.send(buf[..n].to_vec()).is_err() {
                break;
            }
        }
    });
    let deadline = Instant::now() + MONITOR_BUDGET;
    let monitor = loop {
        match UnixStream::connect(&socket) {
            Ok(s) => break s,
            Err(e) if Instant::now() > deadline => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!("qemu monitor: {e}"));
            }
            Err(_) => std::thread::sleep(POLL),
        }
    };
    monitor.set_read_timeout(Some(POLL)).ok();
    let mut machine = Machine {
        child,
        output,
        log: String::new(),
        partial: Vec::new(),
        seen: 0,
        monitor,
        socket,
        snapshots: std::env::var_os(SNAPSHOTS_VARIABLE).map(PathBuf::from),
        keys_per_batch: match opts.ps2_only {
            true => KEYS_PER_PS2_BATCH,
            false => KEYS_PER_BATCH,
        },
        serial,
    };
    machine.qmp("{\"execute\":\"qmp_capabilities\"}")?;
    if opts.encrypted {
        open_disk(
            &mut machine,
            !opts.serial_only,
            opts.disk_secret.as_deref().unwrap_or(DISK_PASSWORD),
        )?;
    }
    Ok(machine)
}

fn open_disk(machine: &mut Machine, has_screen: bool, secret: &str) -> Result<(), String> {
    machine.expect(DISK_PROMPT, BOOT_BUDGET)?;
    machine.type_secret("wrong")?;
    machine.expect("Wrong password", STEP_BUDGET)?;
    if has_screen {
        machine.snapshot("disk-password")?;
    }
    machine.answer_secret(DISK_PROMPT, secret)?;
    machine.expect("The disk is open", STEP_BUDGET)
}

fn dump_screen(machine: &mut Machine, dump: &Path, device: Option<&str>) -> Result<Image, String> {
    let _ = std::fs::remove_file(dump);
    let target = dump.display().to_string().replace('\\', "\\\\").replace('"', "\\\"");
    let device = device.map_or(String::new(), |d| format!(",\"device\":\"{d}\""));
    machine.qmp(&format!(
        "{{\"execute\":\"screendump\",\"arguments\":{{\"filename\":\"{target}\"{device}}}}}"
    ))?;
    let deadline = Instant::now() + MONITOR_BUDGET;
    loop {
        let parsed = std::fs::read(dump)
            .map_err(|e| format!("{}: {e}", dump.display()))
            .and_then(|bytes| Image::parse(&bytes));
        match parsed {
            Ok(image) => return Ok(image),
            Err(e) if Instant::now() > deadline => return Err(e),
            Err(_) => std::thread::sleep(POLL),
        }
    }
}

const SECOND_OUTPUT: &str = "vgpu";
const PROBE_PATTERN: Colour = Colour(0xff, 0x00, 0xff);

fn check_second_output(machine: &mut Machine, dump: &Path) -> Result<(), String> {
    started(machine, "hxgpu-probe: second output shows the pattern")?;
    let image = dump_screen(machine, dump, Some(SECOND_OUTPUT))?;
    let centre = image.at(image.width() / 2, image.height() / 2);
    match centre == PROBE_PATTERN {
        true => Ok(()),
        false => Err(format!("virtio-gpu shows {centre:?} instead of the probe pattern")),
    }
}

const WINDOW_RED: Colour = Colour(0xff, 0x00, 0x00);
const INSIDE_FIRST: (usize, usize) = (60, 60);
const OVERLAP: (usize, usize) = (150, 130);
const INSIDE_SECOND: (usize, usize) = (260, 200);
const QEMU_ABSOLUTE_MAX: usize = 0x7fff;

fn absolute(pixel: usize, extent: usize) -> i32 {
    (pixel * 2 * QEMU_ABSOLUTE_MAX).div_ceil(2 * (extent - 1)) as i32
}

const GUEST_SLEEP: Duration = Duration::from_secs(10);
const SUITE_FAILED: &str = "-TEST: FAIL";
const CLOCK_TOLERANCE: Duration = Duration::from_secs(3);

fn guest_elapsed(output: &str) -> Option<Duration> {
    let mut stamps = output.lines().filter_map(|line| line.trim().parse::<u64>().ok());
    let (before, after) = (stamps.next()?, stamps.next()?);
    after.checked_sub(before).map(Duration::from_secs)
}

fn clock_rate(machine: &mut Machine) -> Result<(), String> {
    machine.expect(PROMPT, STEP_BUDGET)?;
    let from = machine.log.len();
    machine.type_line(&format!(
        "echo \"clock\" started; date +%s; sleep {}; date +%s; echo \"slept for\" ten",
        GUEST_SLEEP.as_secs()
    ))?;
    let typed = Instant::now();
    machine.expect("\nclock started", STEP_BUDGET)?;
    let started = Instant::now();
    machine.expect("\nslept for ten", STEP_BUDGET)?;
    let on_host = started.elapsed();
    println!(
        "== clock: {on_host:?} on the host, the command line took {:?} to start ==",
        started - typed
    );
    let on_guest = guest_elapsed(&machine.log[from..]).ok_or("the guest printed no time around its sleep")?;
    match on_guest >= GUEST_SLEEP && on_host.abs_diff(on_guest) < CLOCK_TOLERANCE {
        true => Ok(()),
        false => Err(format!(
            "sleep {} took {on_host:?} on the host and {on_guest:?} on the guest clock",
            GUEST_SLEEP.as_secs()
        )),
    }
}

fn near(value: u8, expected: u8) -> bool {
    value.abs_diff(expected) <= 2
}

fn windows(machine: &mut Machine, dump: &Path) -> Result<(), String> {
    machine.run("/bin/hxdisplay-test", "hxdisplay-test: ready 1 2")?;
    started(machine, "hxdisplay: took the screen")?;
    let image = dump_screen(machine, dump, None)?;
    let (first, overlap, second) = (
        image.at(INSIDE_FIRST.0, INSIDE_FIRST.1),
        image.at(OVERLAP.0, OVERLAP.1),
        image.at(INSIDE_SECOND.0, INSIDE_SECOND.1),
    );
    if first != WINDOW_RED {
        return Err(format!("the first window shows {first:?}"));
    }
    if !(near(overlap.0, 0x7f) && overlap.1 == 0 && near(overlap.2, 0x80)) {
        return Err(format!(
            "the half-transparent window over the first one shows {overlap:?}"
        ));
    }
    if second.2 < 0x80 || second.0 > 0x80 {
        return Err(format!("the second window shows {second:?}"));
    }
    let (width, height) = (image.width(), image.height());
    send_input(
        machine,
        &[
            axis("abs", "x", absolute(INSIDE_FIRST.0, width)),
            axis("abs", "y", absolute(INSIDE_FIRST.1, height)),
        ],
    )?;
    std::thread::sleep(MOVE_SETTLE);
    send_input(machine, &[button("left", true)])?;
    machine.expect("hxdisplay-test: focus 1", STEP_BUDGET)?;
    machine.expect("hxdisplay-test: buttons 1 on 1 at 20,20", STEP_BUDGET)?;
    send_input(machine, &[button("left", false)])?;
    machine.expect("hxdisplay-test: buttons 0 on 1", STEP_BUDGET)?;
    let raised = dump_screen(machine, dump, None)?.at(OVERLAP.0, OVERLAP.1);
    if raised != WINDOW_RED {
        return Err(format!("the clicked window is not on top: {raised:?}"));
    }
    machine.press("q")?;
    machine.expect("hxdisplay-test: key 16 on 1", STEP_BUDGET)?;
    machine.expect("hxdisplay: gave the screen back", STEP_BUDGET)?;
    machine.expect("hxdisplay-test: done", STEP_BUDGET)?;
    machine.run("echo console is back", "\nconsole is back")
}

const NOOK_PANEL: Colour = Colour(0x46, 0x3a, 0x30);
const NOOK_READY: &str = "nook-welcome: ready, try at ";
const BELOW_CARDS: usize = 84;
const WALLPAPER_SKY: (usize, usize) = (4, 4);
const SKY_BRIGHTEST: u8 = 0x60;

const NOOK_START: &str = ", start at ";
const NOOK_MENU: &str = "nook: menu open, ";

fn reported(machine: &Machine, prefix: &str) -> Result<(usize, usize), String> {
    let at = machine
        .log
        .rfind(prefix)
        .ok_or_else(|| format!("no report of {prefix:?}"))?;
    let rest = &machine.log[at + prefix.len()..];
    let (x, y) = rest
        .lines()
        .next()
        .and_then(|l| l.trim().split_once(','))
        .ok_or("bad button report")?;
    match (x.parse(), y.parse()) {
        (Ok(x), Ok(y)) => Ok((x, y)),
        _ => Err(format!("bad button position {x},{y}")),
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Part {
    Settings,
    Desktops,
    Taskbar,
    Tray,
    Notepad,
    Files,
    Pictures,
    Browser,
    Terminal,
    Sound,
    Power,
}

impl Part {
    pub fn parse(name: &str) -> Option<Self> {
        Some(match name {
            "settings" => Self::Settings,
            "desktops" => Self::Desktops,
            "taskbar" => Self::Taskbar,
            "tray" => Self::Tray,
            "notepad" => Self::Notepad,
            "files" => Self::Files,
            "pictures" => Self::Pictures,
            "browser" => Self::Browser,
            "terminal" => Self::Terminal,
            "sound" => Self::Sound,
            "power" => Self::Power,
            _ => return None,
        })
    }
}

fn nook(machine: &mut Machine, opts: &Options, dump: &Path, ports: Ports, recording: &Path) -> Result<(), String> {
    let has = |part: Part| opts.parts.is_empty() || opts.parts.contains(&part);
    let silent_until = std::fs::metadata(recording).map_or(0, |m| m.len() as usize);
    machine.run(
        "/bin/login -f live /bin/nook & /bin/login -f live /bin/nook-welcome",
        NOOK_READY,
    )?;
    machine.expect("hxdisplay: took the screen", STEP_BUDGET)?;
    started(machine, "nook: waiting for Wayland clients on /var/run/user/1001/")?;
    started(machine, "nook: desktop ready")?;
    started(machine, "nook: startup sound playing")?;
    let (x, y) = reported(machine, NOOK_READY)?;
    let image = dump_screen(machine, dump, None)?;
    let panel = image.at(x, y + BELOW_CARDS);
    if panel != NOOK_PANEL {
        return Err(format!("the welcome window shows {panel:?} instead of the theme panel"));
    }
    let sky = image.at(WALLPAPER_SKY.0, WALLPAPER_SKY.1);
    if sky.0 > SKY_BRIGHTEST || sky.2 > SKY_BRIGHTEST {
        return Err(format!("the wallpaper sky shows {sky:?}"));
    }
    let (width, height) = (image.width(), image.height());
    click(machine, (x, y), width, height)?;
    machine.expect("nook-welcome: try", STEP_BUDGET)?;
    machine.expect(PROMPT, STEP_BUDGET)?;
    if opts.parts.is_empty() {
        desktop_menu(machine, width, height, &dump.with_extension("menu.ppm"))?;
        loud_since(recording, silent_until)?;
    }
    if has(Part::Settings) {
        settings(machine, width, height, &dump.with_extension("drag.ppm"))?;
    }
    if has(Part::Desktops) {
        desktops(machine, width, height)?;
    }
    if has(Part::Taskbar) {
        taskbar(machine, (width, height))?;
    }
    if has(Part::Tray) {
        tray(machine, width, height)?;
    }
    if has(Part::Notepad) {
        notepad(machine, width, height)?;
    }
    if has(Part::Files) {
        files(machine, width, height)?;
    }
    if has(Part::Pictures) {
        pictures(machine, width, height)?;
    }
    if has(Part::Browser) && has_browser() {
        browser(machine, opts.arch, (width, height), &dump.with_extension("browser.ppm"))?;
    }
    if has(Part::Terminal) {
        terminal(machine, width, height, ports, &dump.with_extension("resize.ppm"))?;
    }
    if opts.parts.contains(&Part::Power) {
        power(machine, width, height)?;
    }
    if !opts.parts.is_empty() {
        return Ok(());
    }
    machine.press("ctrl-alt-backspace")?;
    machine.expect("nook: leaving the session", STEP_BUDGET)?;
    machine.expect("hxdisplay: gave the screen back", STEP_BUDGET)?;
    machine.type_line("echo console is back")?;
    machine.expect("\nconsole is back", STEP_BUDGET)?;
    wayland_report(machine)?;
    let reopened: Vec<&str> = [(ports.vulkan, "vulkan"), (ports.doom, "doom")]
        .into_iter()
        .filter_map(|(on, tag)| on.then_some(tag))
        .collect();
    reopen_report(machine, &reopened)?;
    match ports.doom {
        true => doom_report(machine),
        false => Ok(()),
    }
}

fn wayland_report(machine: &mut Machine) -> Result<(), String> {
    machine.run(
        "cat /tmp/hxwayland-test.log",
        "\nhxwayland-test: decorations server side",
    )?;
    for line in [
        "hxwayland-test: frame shown",
        "hxwayland-test: clipboard round trip",
        "hxwayland-test: popup at 11,11",
        "hxwayland-test: maximized to ",
        "hxwayland-test: restored to 200x120",
        "hxwayland-test: full screen at 1",
        "hxwayland-test: left full screen at 200x120",
        "hxwayland-test: PASS",
    ] {
        machine.expect(line, STEP_BUDGET)?;
    }
    machine.run("cat /tmp/dialog-out", "\n/tmp/picked.txt")?;
    machine.run("cat /tmp/menu-out", "\n0")?;
    machine.run("cat /tmp/top-nook", "PROGRAM")?;
    machine.run("cat /tmp/top-busy", "PROGRAM")
}

fn click(machine: &mut Machine, at: (usize, usize), width: usize, height: usize) -> Result<(), String> {
    click_with(machine, at, (width, height), "left")
}

fn click_with(
    machine: &mut Machine,
    (x, y): (usize, usize),
    screen: (usize, usize),
    which: &str,
) -> Result<(), String> {
    send_input(
        machine,
        &[
            axis("abs", "x", absolute(x, screen.0)),
            axis("abs", "y", absolute(y, screen.1)),
        ],
    )?;
    std::thread::sleep(MOVE_SETTLE);
    send_input(machine, &[button(which, true)])?;
    send_input(machine, &[button(which, false)])
}

fn desktop_menu(machine: &mut Machine, width: usize, height: usize, dump: &Path) -> Result<(), String> {
    const MENU_AT: &str = "nook: context menu at ";
    let first = (width / 2, height / 2);
    std::thread::sleep(HOVER_SETTLE * 2);
    let probe = (first.0 + MENU_PROBE.0, first.1 + MENU_PROBE.1);
    let wallpaper = dump_screen(machine, dump, None)?.at(probe.0, probe.1);
    click_with(machine, first, (width, height), "right")?;
    machine.expect(MENU_AT, STEP_BUDGET)?;
    click_with(machine, (width * 3 / 4, height / 3), (width, height), "right")?;
    machine.expect(MENU_AT, STEP_BUDGET)?;
    machine.expect("\n", STEP_BUDGET)?;
    let (x, y) = reported(machine, MENU_AT)?;
    machine.snapshot("desktop-menu")?;
    std::thread::sleep(HOVER_SETTLE);
    let left = dump_screen(machine, dump, None)?.at(probe.0, probe.1);
    if left != wallpaper {
        return Err(format!("the first menu left {left:?} over the wallpaper {wallpaper:?}"));
    }
    let probe = (x + MENU_PROBE.0, y + MENU_PROBE.1);
    let before = dump_screen(machine, dump, None)?.at(probe.0, probe.1);
    send_input(
        machine,
        &[
            axis("abs", "x", absolute(x + MENU_POINTER.0, width)),
            axis("abs", "y", absolute(y + MENU_POINTER.1, height)),
        ],
    )?;
    std::thread::sleep(HOVER_SETTLE);
    machine.snapshot("desktop-menu-hover")?;
    let after = dump_screen(machine, dump, None)?.at(probe.0, probe.1);
    let brightest = |c: microhx_boot::panic_screen::Colour| c.0.max(c.1).max(c.2);
    if brightest(before) >= HOVER_BRIGHTNESS || brightest(after) < HOVER_BRIGHTNESS {
        return Err(format!(
            "the hovered menu item went from {before:?} to {after:?} instead of a clear highlight"
        ));
    }
    click(machine, (x + 100, y + 22), width, height)?;
    machine.expect("nook: created /home/live/Desktop/New Folder", STEP_BUDGET)?;
    machine.expect("nook: 4 items on the desktop", STEP_BUDGET)?;
    for letter in ["w", "o", "r", "k", "ret"] {
        machine.press(letter)?;
    }
    machine.expect("nook: renamed New Folder to work", STEP_BUDGET)?;
    machine.expect("nook: 4 items on the desktop", STEP_BUDGET)
}

const SETTINGS_FRAME: (usize, usize) = (780, 590);
const TITLE_BAR_MIDDLE: usize = 14;
const LARGE_TASKBAR: usize = 48;
const DRAG_STEPS: usize = 40;
const DRAG_BY: (usize, usize) = (60, 40);
const DRAG_PATCH: (usize, usize) = (90, 30);
const DRAG_SEARCH: usize = 12;
const NUDGES: usize = 3;

fn drag_window(machine: &mut Machine, screen: (usize, usize), dump: &Path) -> Result<(), String> {
    let title = (
        screen.0 / 2,
        (screen.1 - TASKBAR_HEIGHT - SETTINGS_FRAME.1) / 2 + TITLE_BAR_MIDDLE,
    );
    let (x, y) = reported(machine, "nook-settings: theme Nook at ")?;
    pointer_at(machine, title, screen)?;
    std::thread::sleep(HOVER_SETTLE);
    let patch = |image: &Image, left: usize, top: usize| -> Vec<Colour> {
        (0..DRAG_PATCH.0)
            .flat_map(|dx| (0..DRAG_PATCH.1).map(move |dy| (left + dx, top + dy)))
            .map(|(x, y)| image.at(x, y))
            .collect()
    };
    let mut before = patch(&dump_screen(machine, dump, None)?, x, y);
    let mut unchanged = 0;
    for _ in 0..PICTURE_STEPS {
        std::thread::sleep(HOVER_SETTLE);
        let again = patch(&dump_screen(machine, dump, None)?, x, y);
        unchanged = if again == before { unchanged + 1 } else { 0 };
        before = again;
        if unchanged == UNCHANGED_PICTURES {
            break;
        }
    }
    send_input(machine, &[button("left", true)])?;
    for step in 1..=DRAG_STEPS {
        let at = (
            title.0 + DRAG_BY.0 * step / DRAG_STEPS,
            title.1 + DRAG_BY.1 * step / DRAG_STEPS,
        );
        pointer_at(machine, at, screen)?;
    }
    std::thread::sleep(HOVER_SETTLE);
    let end = (title.0 + DRAG_BY.0, title.1 + DRAG_BY.1);
    pointer_at(machine, (end.0 - 1, end.1), screen)?;
    pointer_at(machine, end, screen)?;
    let differs = |image: &Image, left: usize, top: usize| {
        let there = patch(image, left, top);
        before.iter().zip(&there).filter(|(was, is)| was != is).count()
    };
    let arrived = |machine: &mut Machine| -> Result<Image, String> {
        let mut image = dump_screen(machine, dump, None)?;
        for _ in 0..PICTURE_STEPS / NUDGES {
            if differs(&image, x + DRAG_BY.0, y + DRAG_BY.1) == 0 {
                break;
            }
            std::thread::sleep(HOVER_SETTLE);
            image = dump_screen(machine, dump, None)?;
        }
        Ok(image)
    };
    for _ in 0..NUDGES {
        if differs(&arrived(machine)?, x + DRAG_BY.0, y + DRAG_BY.1) == 0 {
            break;
        }
        pointer_at(machine, (end.0 - 1, end.1), screen)?;
        pointer_at(machine, end, screen)?;
    }
    send_input(machine, &[button("left", false)])?;
    std::thread::sleep(HOVER_SETTLE);
    let after = arrived(machine)?;
    machine.snapshot("settings-dragged")?;
    let differing = differs(&after, x + DRAG_BY.0, y + DRAG_BY.1);
    if differing == 0 {
        return Ok(());
    }
    let (closest, left, top) = (x - DRAG_SEARCH..=x + DRAG_BY.0 + DRAG_SEARCH)
        .flat_map(|left| (y - DRAG_SEARCH..=y + DRAG_BY.1 + DRAG_SEARCH).map(move |top| (left, top)))
        .map(|(left, top)| (differs(&after, left, top), left, top))
        .min()
        .unwrap_or((differing, x, y));
    Err(format!(
        "the dragged window is not where the pointer left it ({differing} pixels differ; \
         closest to the old picture at {left},{top} with {closest}, it was at {x},{y})"
    ))
}

fn settings_page(machine: &mut Machine, page: &str, screen: (usize, usize)) -> Result<(), String> {
    let side = reported(machine, &format!("nook-settings: side {page} at "))?;
    click(machine, side, screen.0, screen.1)?;
    machine.expect(&format!("nook-settings: page {page}"), STEP_BUDGET)
}

fn time_zone(machine: &mut Machine, screen: (usize, usize)) -> Result<(), String> {
    settings_page(machine, "clock", screen)?;
    machine.expect("nook-settings: time zone at ", STEP_BUDGET)?;
    machine.expect("\n", STEP_BUDGET)?;
    let list = reported(machine, "nook-settings: time zone at ")?;
    click(machine, list, screen.0, screen.1)?;
    machine.expect("nook-settings: page zones", STEP_BUDGET)?;
    machine.expect("nook-settings: zone auckland at ", STEP_BUDGET)?;
    machine.snapshot("settings-clock")?;
    let zone = reported(machine, "nook-settings: zone honolulu at ")?;
    click(machine, zone, screen.0, screen.1)?;
    machine.expect("nook-settings: timezone = honolulu", STEP_BUDGET)
}

fn new_pages(machine: &mut Machine, screen: (usize, usize)) -> Result<(), String> {
    settings_page(machine, "mouse", screen)?;
    machine.expect("nook-settings: scroll speed at ", STEP_BUDGET)?;
    machine.expect("\n", STEP_BUDGET)?;
    std::thread::sleep(HOVER_SETTLE);
    machine.snapshot("settings-mouse")?;
    let speed = reported(machine, "nook-settings: scroll speed at ")?;
    click(machine, speed, screen.0, screen.1)?;
    machine.expect("nook-settings: mouse and touchpad saved", STEP_BUDGET)?;
    settings_page(machine, "desktop", screen)?;
    machine.expect("nook-settings: desktops 5 at ", STEP_BUDGET)?;
    machine.expect("\n", STEP_BUDGET)?;
    machine.snapshot("settings-desktops")?;
    let count = reported(machine, "nook-settings: desktops 5 at ")?;
    click(machine, count, screen.0, screen.1)?;
    machine.expect("nook-settings: 5 desktops", STEP_BUDGET)?;
    settings_page(machine, "motion", screen)?;
    machine.expect("nook-settings: motion trial at ", STEP_BUDGET)?;
    machine.expect("\n", STEP_BUDGET)?;
    for style in ["zoom", "unfold", "none", "glide"] {
        let card = reported(machine, &format!("nook-settings: motion {style} at "))?;
        click(machine, card, screen.0, screen.1)?;
        machine.expect(&format!("nook-settings: motion {style}"), STEP_BUDGET)?;
    }
    machine.snapshot("settings-motion")
}

fn desktops(machine: &mut Machine, width: usize, height: usize) -> Result<(), String> {
    machine.press("meta_l-2")?;
    machine.expect("nook: desktop 2", STEP_BUDGET)?;
    let start = reported(machine, NOOK_START)?;
    click(machine, start, width, height)?;
    machine.expect(NOOK_MENU, STEP_BUDGET)?;
    type_text(machine, "notepad\n")?;
    machine.expect("nook: 1 windows on the taskbar", STEP_BUDGET)?;
    machine.press("meta_l-1")?;
    machine.expect("nook: desktop 1", STEP_BUDGET)?;
    machine.expect("nook: 0 windows on the taskbar", STEP_BUDGET)?;
    machine.press("meta_l-tab")?;
    machine.expect("nook: overview marks desktop 1", STEP_BUDGET)?;
    machine.press("esc")?;
    machine.expect("nook: overview closed", STEP_BUDGET)?;
    swipe_the_overview(machine)?;
    std::thread::sleep(HOVER_SETTLE);
    let overview = reported(machine, "nook: desktops button at ")?;
    click(machine, overview, width, height)?;
    machine.expect("nook: overview marks desktop 1", STEP_BUDGET)?;
    for (turn, marked) in [("wheel-down", 2), ("wheel-up", 1), ("wheel-down", 2)] {
        send_input(machine, &[button(turn, true), button(turn, false)])?;
        machine.expect(&format!("nook: overview marks desktop {marked}"), STEP_BUDGET)?;
    }
    std::thread::sleep(HOVER_SETTLE);
    machine.snapshot("overview")?;
    carry_in_overview(machine, (width, height))?;
    machine.press("ret")?;
    machine.expect("nook: desktop 2", STEP_BUDGET)?;
    machine.expect("nook: overview closed", STEP_BUDGET)?;
    std::thread::sleep(HOVER_SETTLE);
    machine.press("f11")?;
    machine.expect(&format!("nook-ui: window is {width}x{height}"), STEP_BUDGET)?;
    std::thread::sleep(HOVER_SETTLE);
    machine.snapshot("full-screen")?;
    machine.press("f11")?;
    machine.expect("nook-ui: window is ", STEP_BUDGET)?;
    machine.press("meta_l-shift-1")?;
    machine.expect("nook: desktop 1", STEP_BUDGET)?;
    std::thread::sleep(HOVER_SETTLE);
    machine.snapshot("carried")?;
    let start = reported(machine, NOOK_START)?;
    click(machine, start, width, height)?;
    machine.expect(NOOK_MENU, STEP_BUDGET)?;
    type_text(machine, "files\n")?;
    machine.expect("nook: 2 windows on the taskbar", STEP_BUDGET)?;
    send_input(machine, &[key("alt", true), key("tab", true), key("tab", false)])?;
    machine.expect("nook: switcher marks ", STEP_BUDGET)?;
    std::thread::sleep(HOVER_SETTLE);
    machine.snapshot("switcher")?;
    send_input(machine, &[key("alt", false)])?;
    machine.expect("nook: switcher closed", STEP_BUDGET)?;
    machine.press("meta_l-left")?;
    machine.expect("nook-ui: window sits Left", STEP_BUDGET)?;
    machine.press("ctrl-q")?;
    machine.expect(" exited with 0", STEP_BUDGET)?;
    machine.press("meta_l-right")?;
    machine.expect("nook-ui: window sits Right", STEP_BUDGET)?;
    std::thread::sleep(HOVER_SETTLE);
    machine.snapshot("snapped")?;
    close_in_overview(machine, (width, height))?;
    machine.expect(" exited with 0", STEP_BUDGET)?;
    machine.press("esc")?;
    machine.expect("nook: overview closed", STEP_BUDGET)?;
    close_unsaved(machine, (width, height))
}

fn press_keys(machine: &mut Machine, keys: &[&str]) -> Result<(), String> {
    for key in keys {
        machine.press(key)?;
        std::thread::sleep(MOVE_SETTLE);
    }
    Ok(())
}

fn carry_icon(
    machine: &mut Machine,
    from: (usize, usize),
    to: (usize, usize),
    screen: (usize, usize),
    picture: &str,
) -> Result<(), String> {
    move_pointer(machine, from, screen)?;
    send_input(machine, &[button("left", true)])?;
    move_pointer(machine, (from.0 + 20, from.1 + 10), screen)?;
    move_pointer(machine, to, screen)?;
    std::thread::sleep(HOVER_SETTLE);
    machine.snapshot(picture)?;
    send_input(machine, &[button("left", false)])
}

fn desktop_icons(machine: &mut Machine, screen: (usize, usize)) -> Result<(), String> {
    let icon = reported(machine, "nook: terminal icon at ")?;
    let aside = (icon.0 + 4 * ICON_PITCH.0, icon.1 + ICON_PITCH.1);
    carry_icon(machine, icon, aside, screen, "icon-carried")?;
    machine.expect("nook: Terminal.desktop moved to column 4, row 3", STEP_BUDGET)?;
    std::thread::sleep(HOVER_SETTLE);
    machine.snapshot("icon-moved")?;
    let empty = (icon.0 + 2 * ICON_PITCH.0, icon.1);
    let above = (icon.0 - 20, icon.1 - 2 * ICON_PITCH.1);
    carry_icon(machine, empty, above, screen, "icons-banded")?;
    machine.expect("nook: 2 icons chosen", STEP_BUDGET)?;
    carry_icon(
        machine,
        aside,
        (screen.0 / 2, screen.1 - 10),
        screen,
        "icon-over-taskbar",
    )?;
    machine.expect("nook: pinned nook-terminal.desktop at ", STEP_BUDGET)?;
    machine.expect("nook: taskbar has 10 items", STEP_BUDGET)?;
    carry_icon(machine, aside, icon, screen, "icon-carried-back")?;
    machine.expect("nook: Terminal.desktop moved to column 0, row 2", STEP_BUDGET)
}

fn pin_from_menu(machine: &mut Machine, screen: (usize, usize)) -> Result<(), String> {
    let start = reported(machine, NOOK_START)?;
    click(machine, start, screen.0, screen.1)?;
    machine.expect(NOOK_MENU, STEP_BUDGET)?;
    machine.expect("\n", STEP_BUDGET)?;
    type_text(machine, "notepad")?;
    std::thread::sleep(HOVER_SETTLE);
    let menu = machine.log.rfind(NOOK_MENU).ok_or("the menu did not open")?;
    let line = machine.log[menu..].lines().next().unwrap_or_default();
    let prefix = line.rfind(" at ").map(|at| &line[..at + 4]).unwrap_or(NOOK_MENU);
    let first = reported(machine, &String::from(prefix))?;
    click_with(machine, first, screen, "right")?;
    machine.expect("nook: program menu of Notepad at ", STEP_BUDGET)?;
    press_keys(machine, &["down", "down", "right"])?;
    std::thread::sleep(HOVER_SETTLE);
    machine.snapshot("pin-menu")?;
    press_keys(machine, &["down", "ret"])?;
    machine.expect("nook: pinned nook-notepad.desktop at 1", STEP_BUDGET)?;
    machine.expect("nook: taskbar item Notepad at ", STEP_BUDGET)?;
    machine.expect("nook: taskbar item Clock at ", STEP_BUDGET)?;
    machine.expect("\n", STEP_BUDGET)?;
    let pinned = reported(machine, "nook: taskbar item Notepad at ")?;
    click(machine, pinned, screen.0, screen.1)?;
    machine.expect("nook: started /bin/nook-notepad", STEP_BUDGET)?;
    machine.expect("nook: 1 windows on the taskbar", STEP_BUDGET)?;
    std::thread::sleep(HOVER_SETTLE);
    machine.snapshot("pinned")?;
    machine.press("ctrl-q")?;
    machine.expect("nook: 0 windows on the taskbar", STEP_BUDGET)
}

fn edit_taskbar(machine: &mut Machine, screen: (usize, usize)) -> Result<(), String> {
    let clock = reported(machine, "nook: taskbar item Clock at ")?;
    click_with(machine, clock, screen, "right")?;
    machine.expect("nook: taskbar menu open", STEP_BUDGET)?;
    std::thread::sleep(HOVER_SETTLE);
    machine.snapshot("taskbar-menu")?;
    press_keys(machine, &["up", "ret"])?;
    machine.expect("nook-settings: page panel", STEP_BUDGET)?;
    machine.expect("nook-settings: item Clock at ", STEP_BUDGET)?;
    machine.expect("nook-settings: ready", STEP_BUDGET)?;
    std::thread::sleep(HOVER_SETTLE);
    machine.snapshot("settings-taskbar")?;
    for offer in ["Separator", "Desktop Numbers", "Show Desktop", "Session"] {
        let add = reported(machine, "nook-settings: taskbar add at ")?;
        click(machine, add, screen.0, screen.1)?;
        machine.expect("nook-settings: page panel-items", STEP_BUDGET)?;
        machine.expect(&format!("nook-settings: offer {offer} at "), STEP_BUDGET)?;
        machine.expect("\n", STEP_BUDGET)?;
        std::thread::sleep(HOVER_SETTLE);
        if offer == "Separator" {
            machine.snapshot("settings-taskbar-items")?;
        }
        let row = reported(machine, &format!("nook-settings: offer {offer} at "))?;
        click(machine, row, screen.0, screen.1)?;
        machine.expect("nook-settings: page panel\r", STEP_BUDGET)?;
        machine.expect(&format!("nook: taskbar item {offer} at "), STEP_BUDGET)?;
        machine.expect("\n", STEP_BUDGET)?;
    }
    for choice in ["large", "top"] {
        let spot = reported(machine, &format!("nook-settings: taskbar {choice} at "))?;
        click(machine, spot, screen.0, screen.1)?;
        machine.expect("nook: taskbar moved", STEP_BUDGET)?;
        machine.expect("nook: taskbar item Session at ", STEP_BUDGET)?;
        machine.expect("\n", STEP_BUDGET)?;
        std::thread::sleep(HOVER_SETTLE);
        machine.snapshot(&format!("taskbar-{choice}"))?;
    }
    let title = (
        screen.0 / 2,
        (screen.1 - TASKBAR_HEIGHT - SETTINGS_FRAME.1) / 2 + TITLE_BAR_MIDDLE,
    );
    move_pointer(machine, title, screen)?;
    send_input(machine, &[button("left", true)])?;
    move_pointer(machine, (title.0, title.1 - 20), screen)?;
    move_pointer(machine, (title.0, LARGE_TASKBAR + 1), screen)?;
    machine.snapshot("maximize-under-taskbar")?;
    send_input(machine, &[button("left", false)])?;
    machine.expect(
        &format!("nook-ui: window is {}x{}", screen.0, screen.1 - LARGE_TASKBAR),
        STEP_BUDGET,
    )?;
    machine.press("meta_l-down")?;
    machine.expect("nook-ui: window is ", STEP_BUDGET)?;
    machine.press("meta_l-left")?;
    machine.expect("nook-ui: window sits Left", STEP_BUDGET)?;
    std::thread::sleep(HOVER_SETTLE);
    machine.snapshot("settings-taskbar-half")?;
    machine.press("meta_l-down")?;
    machine.expect("nook-ui: window is ", STEP_BUDGET)?;
    machine.expect("nook-settings: taskbar reset at ", STEP_BUDGET)?;
    machine.expect("\n", STEP_BUDGET)?;
    let show = reported(machine, "nook: taskbar item Show Desktop at ")?;
    click(machine, show, screen.0, screen.1)?;
    machine.expect("nook: the desktop is shown", STEP_BUDGET)?;
    std::thread::sleep(HOVER_SETTLE);
    machine.snapshot("desktop-shown")?;
    click(machine, show, screen.0, screen.1)?;
    machine.expect("nook: windows are back", STEP_BUDGET)?;
    std::thread::sleep(HOVER_SETTLE);
    for choice in ["bottom", "normal", "reset"] {
        let spot = reported(machine, &format!("nook-settings: taskbar {choice} at "))?;
        click(machine, spot, screen.0, screen.1)?;
        let answer = if choice == "reset" {
            "nook: taskbar has 9 items"
        } else {
            "nook: taskbar moved"
        };
        machine.expect(answer, STEP_BUDGET)?;
        machine.expect("nook: taskbar item Clock at ", STEP_BUDGET)?;
    }
    taskbar_at_the_sides(machine, screen)?;
    hiding_taskbar(machine, screen)?;
    machine.press("ctrl-q")?;
    machine.expect("nook: 0 windows on the taskbar", STEP_BUDGET)
}

fn choose_for_taskbar(machine: &mut Machine, choice: &str, screen: (usize, usize)) -> Result<(), String> {
    let spot = reported(machine, &format!("nook-settings: taskbar {choice} at "))?;
    click(machine, spot, screen.0, screen.1)?;
    machine.expect("nook: taskbar moved", STEP_BUDGET)?;
    machine.expect("nook: taskbar item Clock at ", STEP_BUDGET)?;
    machine.expect("\n", STEP_BUDGET)?;
    std::thread::sleep(HOVER_SETTLE);
    Ok(())
}

fn taskbar_at_the_sides(machine: &mut Machine, screen: (usize, usize)) -> Result<(), String> {
    for side in ["left", "right"] {
        choose_for_taskbar(machine, side, screen)?;
        machine.snapshot(&format!("taskbar-{side}"))?;
        let start = reported(machine, "nook: taskbar item Applications at ")?;
        click(machine, start, screen.0, screen.1)?;
        machine.expect(NOOK_MENU, STEP_BUDGET)?;
        std::thread::sleep(HOVER_SETTLE);
        machine.snapshot(&format!("taskbar-{side}-menu"))?;
        machine.press("esc")?;
        let network = reported(machine, "nook: tray Network at ")?;
        click(machine, network, screen.0, screen.1)?;
        machine.expect("nook: network popover open", STEP_BUDGET)?;
        std::thread::sleep(HOVER_SETTLE);
        machine.snapshot(&format!("taskbar-{side}-network"))?;
        click(machine, network, screen.0, screen.1)?;
        let clock = reported(machine, "nook: taskbar item Clock at ")?;
        click_with(machine, clock, screen, "right")?;
        machine.expect("nook: taskbar menu open", STEP_BUDGET)?;
        std::thread::sleep(HOVER_SETTLE);
        machine.snapshot(&format!("taskbar-{side}-context"))?;
        machine.press("esc")?;
    }
    Ok(())
}

fn hiding_taskbar(machine: &mut Machine, screen: (usize, usize)) -> Result<(), String> {
    choose_for_taskbar(machine, "bottom", screen)?;
    choose_for_taskbar(machine, "hiding", screen)?;
    machine.expect("nook: taskbar hidden", STEP_BUDGET)?;
    std::thread::sleep(HOVER_SETTLE);
    machine.snapshot("taskbar-hidden")?;
    move_pointer(machine, (screen.0 / 2, screen.1 - 1), screen)?;
    machine.expect("nook: taskbar shown", STEP_BUDGET)?;
    std::thread::sleep(HOVER_SETTLE);
    machine.snapshot("taskbar-revealed")?;
    move_pointer(machine, (screen.0 / 2, screen.1 / 2), screen)?;
    machine.expect("nook: taskbar hidden", STEP_BUDGET)?;
    choose_for_taskbar(machine, "hiding", screen)
}

fn taskbar(machine: &mut Machine, screen: (usize, usize)) -> Result<(), String> {
    desktop_icons(machine, screen)?;
    pin_from_menu(machine, screen)?;
    edit_taskbar(machine, screen)
}

fn swipe_the_overview(machine: &mut Machine) -> Result<(), String> {
    machine.press("meta_l-4")?;
    machine.expect("hxinput-probe: swiping up", STEP_BUDGET)?;
    machine.expect("nook: overview marks desktop 4", STEP_BUDGET)?;
    std::thread::sleep(HOVER_SETTLE);
    machine.snapshot("overview-swiped")?;
    machine.expect("hxinput-probe: swiping down", STEP_BUDGET)?;
    machine.expect("nook: overview closed", STEP_BUDGET)?;
    machine.press("meta_l-1")?;
    machine.expect("nook: desktop 1", STEP_BUDGET)
}

fn close_in_overview(machine: &mut Machine, screen: (usize, usize)) -> Result<(), String> {
    machine.press("meta_l-tab")?;
    machine.expect("nook: overview marks desktop 1", STEP_BUDGET)?;
    std::thread::sleep(HOVER_SETTLE);
    move_pointer(machine, (4, 4), screen)?;
    move_pointer(machine, (screen.0 / 2, screen.1 * 9 / 20), screen)?;
    machine.expect("nook: overview points at ", STEP_BUDGET)?;
    std::thread::sleep(HOVER_SETTLE);
    machine.snapshot("overview-cross")?;
    let cross = reported(machine, "nook: overview cross at ")?;
    click(machine, cross, screen.0, screen.1)
}

fn close_unsaved(machine: &mut Machine, screen: (usize, usize)) -> Result<(), String> {
    let start = reported(machine, NOOK_START)?;
    click(machine, start, screen.0, screen.1)?;
    machine.expect(NOOK_MENU, STEP_BUDGET)?;
    type_text(machine, "notepad\n")?;
    machine.expect("nook: 1 windows on the taskbar", STEP_BUDGET)?;
    std::thread::sleep(HOVER_SETTLE);
    type_text(machine, "draft")?;
    close_in_overview(machine, screen)?;
    machine.expect("nook-notepad: asking to save", STEP_BUDGET)?;
    machine.expect("nook: overview closed", STEP_BUDGET)?;
    std::thread::sleep(HOVER_SETTLE);
    machine.snapshot("overview-unsaved")?;
    for key in ["tab", "tab", "ret"] {
        machine.press(key)?;
    }
    machine.expect("nook-notepad: closed", STEP_BUDGET)
}

fn move_pointer(machine: &mut Machine, (x, y): (usize, usize), screen: (usize, usize)) -> Result<(), String> {
    let axes = [
        axis("abs", "x", absolute(x, screen.0)),
        axis("abs", "y", absolute(y, screen.1)),
    ];
    send_input(machine, &axes)?;
    std::thread::sleep(MOVE_SETTLE);
    Ok(())
}

fn carry_in_overview(machine: &mut Machine, screen: (usize, usize)) -> Result<(), String> {
    let middle = (screen.0 / 2, screen.1 * 9 / 20);
    let move_to = |machine: &mut Machine, place| move_pointer(machine, place, screen);
    move_to(machine, (4, 4))?;
    move_to(machine, middle)?;
    machine.expect("nook: overview points at ", STEP_BUDGET)?;
    std::thread::sleep(HOVER_SETTLE);
    machine.snapshot("overview-pointed")?;
    for (edge, desktop) in [(screen.0 - 2, 3), (2, 2)] {
        move_to(machine, middle)?;
        send_input(machine, &[button("left", true)])?;
        move_to(machine, (screen.0 / 2 + 40, middle.1))?;
        machine.snapshot("overview-carried")?;
        move_to(machine, (edge, middle.1))?;
        machine.expect(&format!("nook: overview marks desktop {desktop}"), STEP_BUDGET)?;
        send_input(machine, &[button("left", false)])?;
        machine.expect(&format!("hxdisplay: window goes to desktop {desktop}"), STEP_BUDGET)?;
        std::thread::sleep(HOVER_SETTLE);
    }
    machine.snapshot("overview-dropped")?;
    move_to(machine, middle)?;
    send_input(machine, &[button("left", true)])?;
    move_to(machine, (screen.0 / 2 + 40, middle.1))?;
    move_to(machine, (screen.0 - 2, 2))?;
    std::thread::sleep(CORNER_WAIT);
    machine.snapshot("overview-corner")?;
    send_input(machine, &[button("left", false)])?;
    machine.expect("hxdisplay: window goes to desktop 3", STEP_BUDGET)?;
    machine.press("right")?;
    machine.expect("nook: overview marks desktop 3", STEP_BUDGET)?;
    std::thread::sleep(HOVER_SETTLE);
    move_to(machine, middle)?;
    send_input(machine, &[button("left", true)])?;
    move_to(machine, (screen.0 / 2 - 40, middle.1))?;
    move_to(machine, (2, screen.1 - 2))?;
    std::thread::sleep(CORNER_WAIT);
    send_input(machine, &[button("left", false)])?;
    machine.expect("hxdisplay: window goes to desktop 2", STEP_BUDGET)?;
    machine.press("left")?;
    machine.expect("nook: overview marks desktop 2", STEP_BUDGET)
}

fn login_mode_dialog(machine: &mut Machine, screen: (usize, usize)) -> Result<(), String> {
    settings_page(machine, "login", screen)?;
    machine.expect("nook-settings: login text at ", STEP_BUDGET)?;
    machine.expect("\n", STEP_BUDGET)?;
    let mode = reported(machine, "nook-settings: login text at ")?;
    click(machine, mode, screen.0, screen.1)?;
    machine.expect("nook-settings: login change at ", STEP_BUDGET)?;
    machine.snapshot("settings-login-password")?;
    machine.press_secret("wrong")?;
    machine.expect("nook-settings: login mode changer ended with 1", STEP_BUDGET)?;
    std::thread::sleep(HOVER_SETTLE);
    machine.snapshot("settings-login")
}

fn layouts(machine: &mut Machine, screen: (usize, usize)) -> Result<(), String> {
    settings_page(machine, "keyboard", screen)?;
    machine.expect("nook-settings: switch none at ", STEP_BUDGET)?;
    machine.expect("\n", STEP_BUDGET)?;
    let list = reported(machine, "nook-settings: layout list at ")?;
    click(machine, list, screen.0, screen.1)?;
    machine.expect("nook-settings: page layouts", STEP_BUDGET)?;
    machine.expect("nook-settings: layout fr at ", STEP_BUDGET)?;
    machine.expect("\n", STEP_BUDGET)?;
    let ukrainian = reported(machine, "nook-settings: layout ua at ")?;
    click(machine, ukrainian, screen.0, screen.1)?;
    machine.expect("nook-settings: layouts us ua", STEP_BUDGET)?;
    machine.expect("nook: 2 layouts to switch between", STEP_BUDGET)?;
    settings_page(machine, "keyboard", screen)?;
    machine.expect("nook-settings: switch none at ", STEP_BUDGET)?;
    machine.expect("\n", STEP_BUDGET)?;
    let trial = reported(machine, "nook-settings: keyboard trial at ")?;
    click(machine, trial, screen.0, screen.1)?;
    machine.press("q")?;
    machine.expect("nook-settings: tried q", STEP_BUDGET)?;
    machine.press("alt-shift")?;
    machine.expect("nook: layout ua", STEP_BUDGET)?;
    machine.press("q")?;
    machine.expect("nook-settings: tried qй", STEP_BUDGET)?;
    machine.snapshot("settings-keyboard")?;
    let button = reported(machine, "nook: tray Layout at ")?;
    click(machine, button, screen.0, screen.1)?;
    machine.expect("nook: layout menu open", STEP_BUDGET)?;
    std::thread::sleep(HOVER_SETTLE);
    machine.snapshot("layout-menu")?;
    for key in ["down", "ret"] {
        machine.press(key)?;
    }
    machine.expect("nook: layout us", STEP_BUDGET)
}

fn settings(machine: &mut Machine, width: usize, height: usize, dump: &Path) -> Result<(), String> {
    let start = reported(machine, NOOK_START)?;
    click(machine, start, width, height)?;
    machine.expect(NOOK_MENU, STEP_BUDGET)?;
    for letter in ["s", "e", "t", "t", "ret"] {
        machine.press(letter)?;
    }
    machine.expect("nook-settings: page theme", STEP_BUDGET)?;
    machine.expect("nook-settings: ready", STEP_BUDGET)?;
    machine.snapshot("settings")?;
    for theme in [
        "Nook",
        "Nook-Walnut-Light",
        "Nook-Paper",
        "Nook-Slate",
        "Nook-Dark",
        "Nook-Walnut",
    ] {
        let at = reported(machine, &format!("nook-settings: theme {theme} at "))?;
        click(machine, at, width, height)?;
        machine.expect(&format!("nook-settings: theme {theme}"), STEP_BUDGET)?;
        machine.expect("nook: wallpaper ", STEP_BUDGET)?;
        machine.snapshot(&format!("settings-{}", theme.to_lowercase()))?;
    }
    login_mode_dialog(machine, (width, height))?;
    time_zone(machine, (width, height))?;
    layouts(machine, (width, height))?;
    new_pages(machine, (width, height))?;
    resolutions(machine, (width, height))?;
    settings_page(machine, "theme", (width, height))?;
    machine.expect("nook-settings: theme Nook-Walnut at ", STEP_BUDGET)?;
    machine.expect("\n", STEP_BUDGET)?;
    drag_window(machine, (width, height), dump)?;
    machine.press("ctrl-q")?;
    machine.expect("nook: process ", STEP_BUDGET)?;
    machine.expect(" exited with 0", STEP_BUDGET)
}

fn power(machine: &mut Machine, width: usize, height: usize) -> Result<(), String> {
    for log in [crate::battery::REPORTED, crate::battery::SHOWN] {
        if !machine.log.contains(log) {
            return Err(format!("the log has no {log:?}"));
        }
    }
    let battery = reported(machine, "nook: tray Battery at ")?;
    click(machine, battery, width, height)?;
    machine.expect("nook: power popover settings at ", STEP_BUDGET)?;
    machine.expect("\n", STEP_BUDGET)?;
    machine.snapshot("battery-popover")?;
    let settings = reported(machine, "nook: power popover settings at ")?;
    click(machine, settings, width, height)?;
    machine.expect("nook-settings: page power", STEP_BUDGET)?;
    machine.expect("nook-settings: ready", STEP_BUDGET)?;
    machine.snapshot("settings-power")?;
    for (choice, outcome) in [
        ("battery hidden", "nook: tray battery is not shown"),
        ("battery percent", crate::battery::SHOWN),
        ("power-button leave", "nook-settings: power-button = leave"),
    ] {
        let at = reported(machine, &format!("nook-settings: {choice} at "))?;
        click(machine, at, width, height)?;
        machine.expect(outcome, STEP_BUDGET)?;
    }
    let page = reported(machine, "nook-settings: side display at ")?;
    click(machine, page, width, height)?;
    machine.expect("nook-settings: page display", STEP_BUDGET)?;
    machine.snapshot("settings-display")?;
    machine.press("ctrl-q")?;
    machine.expect(" exited with 0", STEP_BUDGET)?;
    for (key, outcome) in [
        ("volumeup", "nook: gauge audio-volume-"),
        ("volumedown", "nook: gauge audio-volume-"),
        ("audiomute", "nook: gauge audio-volume-muted 0%"),
        ("audiomute", "nook: gauge audio-volume-"),
    ] {
        machine.press(key)?;
        machine.expect(outcome, STEP_BUDGET)?;
    }
    machine.snapshot("volume-gauge")?;
    machine.qmp("{\"execute\":\"system_powerdown\"}")?;
    machine.expect("hxacpi: the power button is pressed", STEP_BUDGET)?;
    machine.expect("nook: power button: leave", STEP_BUDGET)?;
    machine.expect("nook: leaving the session", STEP_BUDGET)?;
    machine.expect("hxdisplay: gave the screen back", STEP_BUDGET)?;
    machine.type_line("poweroff")?;
    machine.expect("hxacpi: power off requested", STEP_BUDGET)?;
    stops(machine)
}

struct ScreenTrial {
    screen: (usize, usize),
    shown: (usize, usize),
    is_stretched: bool,
}

impl ScreenTrial {
    fn click(&self, machine: &mut Machine, spot: &str) -> Result<(), String> {
        let (x, y) = reported(machine, &format!("nook-settings: {spot} at "))?;
        match self.is_stretched {
            true => {
                let (beside, above) = (self.screen.0 - self.shown.0, self.screen.1 - self.shown.1);
                click(machine, (x + beside / 2, y + above / 2), self.screen.0, self.screen.1)
            }
            false => click(machine, (x, y), self.shown.0, self.shown.1),
        }
    }

    fn choose(&mut self, machine: &mut Machine, rows_down: usize, chosen: (usize, usize)) -> Result<(), String> {
        self.click(machine, "resolution")?;
        std::thread::sleep(HOVER_SETTLE);
        machine.snapshot("settings-resolutions")?;
        press_keys(machine, &vec!["down"; rows_down])?;
        machine.press("ret")?;
        let size = format!("{}x{}", chosen.0, chosen.1);
        machine.expect(&format!("hxdisplay: the screen is {size}"), STEP_BUDGET)?;
        machine.expect(&format!("nook-settings: trying {size}"), STEP_BUDGET)?;
        machine.expect(&format!("nook: desktop is {size}"), STEP_BUDGET)?;
        machine.expect("nook: taskbar item Clock at ", STEP_BUDGET)?;
        self.shown = chosen;
        std::thread::sleep(HOVER_SETTLE);
        machine.snapshot(&format!("resolution-{size}"))
    }
}

fn watch_screen_from_wayland(machine: &mut Machine, screen: (usize, usize)) -> Result<(), String> {
    let start = reported(machine, NOOK_START)?;
    click(machine, start, screen.0, screen.1)?;
    machine.expect(NOOK_MENU, STEP_BUDGET)?;
    type_text(machine, "terminal\n")?;
    machine.expect("nook-terminal: the program answered", STEP_BUDGET)?;
    type_text(machine, "hxwayland-test screen & exit\n")?;
    machine.expect("hxwayland: client 1 shows \"hello\"", STEP_BUDGET)?;
    std::thread::sleep(HOVER_SETTLE);
    let settings = reported(machine, "nook: taskbar button 1 at ")?;
    click(machine, settings, screen.0, screen.1)?;
    machine.expect("nook: activated ", STEP_BUDGET)?;
    std::thread::sleep(HOVER_SETTLE);
    machine.snapshot("settings-beside-wayland")
}

fn resolutions(machine: &mut Machine, screen: (usize, usize)) -> Result<(), String> {
    if screen != (1280, 800) {
        return Err(format!("expected a 1280x800 screen, not {}x{}", screen.0, screen.1));
    }
    settings_page(machine, "display", screen)?;
    machine.expect("nook-settings: resolution at ", STEP_BUDGET)?;
    machine.expect("\n", STEP_BUDGET)?;
    let is_stretched = machine.log.contains("hxgpu: output 0: framebuffer");
    let (row, other) = match is_stretched {
        true => (2, (1280, 720)),
        false => (2, (2560, 1600)),
    };
    let mut trial = ScreenTrial {
        screen,
        shown: screen,
        is_stretched,
    };
    watch_screen_from_wayland(machine, screen)?;
    trial.choose(machine, row, other)?;
    let seen = format!("hxwayland: client 1 sees {}x{}", other.0, other.1);
    if !machine.log.contains(&seen) {
        return Err(format!("no \"{seen}\""));
    }
    machine.expect("nook-settings: back to 1280x800", STEP_BUDGET)?;
    machine.expect("nook: desktop is 1280x800", STEP_BUDGET)?;
    trial.shown = screen;
    std::thread::sleep(HOVER_SETTLE);
    trial.choose(machine, row, other)?;
    trial.click(machine, "revert")?;
    machine.expect("nook-settings: back to 1280x800", STEP_BUDGET)?;
    machine.expect("nook: desktop is 1280x800", STEP_BUDGET)?;
    trial.shown = screen;
    std::thread::sleep(HOVER_SETTLE);
    machine.snapshot("resolution-reverted")?;
    trial.choose(machine, row, other)?;
    machine.press("ret")?;
    let kept = format!("nook-settings: resolution {}x{}", other.0, other.1);
    machine.expect(&kept, STEP_BUDGET)?;
    std::thread::sleep(HOVER_SETTLE);
    trial.choose(machine, 1, screen)?;
    machine.press("ret")?;
    machine.expect("nook-settings: resolution 1280x800", STEP_BUDGET)?;
    std::thread::sleep(HOVER_SETTLE);
    Ok(())
}

fn stops(machine: &mut Machine) -> Result<(), String> {
    match machine.stopped(STEP_BUDGET) {
        true => Ok(()),
        false => Err("poweroff did not stop the machine".into()),
    }
}

fn tray(machine: &mut Machine, width: usize, height: usize) -> Result<(), String> {
    let sound = reported(machine, "nook: tray Sound at ")?;
    click(machine, sound, width, height)?;
    machine.expect("nook: sound popover open", STEP_BUDGET)?;
    machine.expect("nook: sound popover settings at ", STEP_BUDGET)?;
    machine.expect("\n", STEP_BUDGET)?;
    machine.snapshot("sound-popover")?;
    let slider = reported(machine, "nook: sound popover slider at ")?;
    click(machine, slider, width, height)?;
    machine.expect("nook: volume ", STEP_BUDGET)?;
    machine.expect("nook: tray sound Volume ", STEP_BUDGET)?;
    let settings = reported(machine, "nook: sound popover settings at ")?;
    click(machine, settings, width, height)?;
    machine.expect("nook-settings: page sound", STEP_BUDGET)?;
    machine.expect("nook-settings: ready", STEP_BUDGET)?;
    machine.snapshot("settings-sound")?;
    machine.press("ctrl-q")?;
    machine.expect(" exited with 0", STEP_BUDGET)?;
    let network = reported(machine, "nook: tray Network at ")?;
    click(machine, network, width, height)?;
    machine.expect("nook: network popover open", STEP_BUDGET)?;
    machine.expect("nook: network popover settings at ", STEP_BUDGET)?;
    machine.expect("\n", STEP_BUDGET)?;
    let settings = reported(machine, "nook: network popover settings at ")?;
    click(machine, settings, width, height)?;
    machine.expect("nook-settings: page network", STEP_BUDGET)?;
    machine.expect("nook-settings: mode Off at ", STEP_BUDGET)?;
    machine.expect("nook-settings: ready", STEP_BUDGET)?;
    machine.snapshot("settings-network")?;
    for (mode, outcome) in [
        ("Off", "hxnet: net0 disabled"),
        ("Wireless", "nook-settings: wi-fi search found 0 networks"),
        ("Wired", "hxnet: net0 enabled"),
    ] {
        let at = reported(machine, &format!("nook-settings: mode {mode} at "))?;
        let from = machine.log.len();
        click(machine, at, width, height)?;
        machine.expect(&format!("nook-settings: network mode {mode} set"), STEP_BUDGET)?;
        if !machine.log[from..].contains(outcome) {
            machine.expect(outcome, STEP_BUDGET)?;
        }
        if mode == "Wireless" {
            machine.snapshot("settings-wifi")?;
        }
    }
    machine.press("ctrl-q")?;
    machine.expect(" exited with 0", STEP_BUDGET)
}

const PAGE_BUDGET: Duration = Duration::from_secs(60);

fn has_browser() -> bool {
    let is_here = crate::nook_browser::is_here();
    if !is_here {
        println!("xtask: Nook Browser is not checked, it is not in browser/");
    }
    is_here
}

fn start_browser(machine: &mut Machine, width: usize, height: usize) -> Result<(), String> {
    let start = reported(machine, NOOK_START)?;
    click(machine, start, width, height)?;
    machine.expect(NOOK_MENU, STEP_BUDGET)?;
    type_text(machine, "browser\n")?;
    machine.expect("nook: started /bin/nook-browser", STEP_BUDGET)?;
    machine.expect("nook-browser: loaded about:start", STEP_BUDGET)
}

fn open_page(machine: &mut Machine, url: &str) -> Result<(), String> {
    machine.press("ctrl-l")?;
    type_text(machine, &format!("{url}\n"))?;
    machine.expect("nook-browser: loaded ", PAGE_BUDGET)
}

fn new_tab(machine: &mut Machine) -> Result<(), String> {
    machine.press("ctrl-t")?;
    machine.expect("nook-browser: loaded about:start", STEP_BUDGET)
}

const MANY_TABS: usize = 12;

fn many_tabs(machine: &mut Machine, site: &str) -> Result<(), String> {
    for _ in 0..MANY_TABS {
        new_tab(machine)?;
        open_page(machine, site)?;
    }
    for _ in 0..MANY_TABS {
        machine.press("ctrl-w")?;
    }
    new_tab(machine)?;
    machine.press("ctrl-w")
}

const STEADY_STEPS: usize = 12;
const STEADY_FRAMES: usize = 5;

fn browse(machine: &mut Machine, pages: &[String], dump: &Path) -> Result<(), String> {
    machine.run("/bin/login -f live /bin/nook &", "nook: desktop ready")?;
    started(machine, "nook: startup sound playing")?;
    let image = dump_screen(machine, dump, None)?;
    start_browser(machine, image.width(), image.height())?;
    machine.snapshot("browse-start")?;
    for (index, page) in pages.iter().enumerate() {
        if index > 0 {
            new_tab(machine)?;
        }
        let started = Instant::now();
        open_page(machine, page)?;
        println!("xtask: {page} loaded in {:?}", started.elapsed());
        machine.snapshot(&format!("browse-{index}"))?;
        machine.press("pgdn")?;
        std::thread::sleep(SETTLE);
        machine.snapshot(&format!("browse-{index}-scrolled"))?;
    }
    new_tab(machine)?;
    machine.snapshot("browse-tabs")?;
    machine.press("ctrl-w")?;
    machine.snapshot("browse-closed-tab")?;
    machine.press("ctrl-q")?;
    machine.expect("nook-browser: closed", STEP_BUDGET)
}

fn page_stays_painted(machine: &mut Machine, dump: &Path) -> Result<(), String> {
    let (r, g, b) = crate::test_site::PAGE_COLOR;
    for step in 0..STEADY_STEPS {
        machine.press(["ctrl-l", "esc", "ctrl-r"][step % 3])?;
        for _ in 0..STEADY_FRAMES {
            let image = dump_screen(machine, dump, None)?;
            let centre = image.at(image.width() / 2, image.height() / 2);
            if centre != Colour(r, g, b) {
                return Err(format!("the page blinks with {centre:?} after step {step}"));
            }
        }
    }
    Ok(())
}

const HIGHLIGHT: Colour = Colour(0xb3, 0xd4, 0xfc);
const HIGHLIGHT_PIXELS: usize = 200;

fn text_is_selected_and_copied(machine: &mut Machine, dump: &Path) -> Result<(), String> {
    machine.press("ctrl-a")?;
    appears(machine, dump, HIGHLIGHT, HIGHLIGHT_PIXELS, "the selection")?;
    machine.press("ctrl-c")?;
    machine.expect("nook-browser: copied 8 characters", STEP_BUDGET)
}

const PICTURE_STEP: Duration = Duration::from_millis(500);
const PICTURE_STEPS: usize = 120;
const UNCHANGED_PICTURES: u32 = 3;

fn appears(machine: &mut Machine, dump: &Path, colour: Colour, least: usize, what: &str) -> Result<(), String> {
    let mut shown = 0;
    for _ in 0..PICTURE_STEPS {
        let image = dump_screen(machine, dump, None)?;
        let all = (0..image.height()).flat_map(|y| (0..image.width()).map(move |x| (x, y)));
        shown = all.filter(|(x, y)| image.at(*x, *y) == colour).count();
        if shown >= least {
            return Ok(());
        }
        std::thread::sleep(PICTURE_STEP);
    }
    Err(format!("the browser shows {shown} pixels of {what}"))
}

fn picture_appears(machine: &mut Machine, dump: &Path) -> Result<(), String> {
    let (r, g, b) = crate::test_site::PICTURE_COLOR;
    appears(machine, dump, Colour(r, g, b), 64 * 64, "the picture")
}

const PLAYER_FILE: &str = "usr/libexec/hxweb-media";

fn film_plays(machine: &mut Machine, arch: Arch, site: &str, visits: &crate::test_site::Visits) -> Result<(), String> {
    if !crate::ports::installed(arch)
        .iter()
        .any(|(path, _)| path == PLAYER_FILE)
    {
        println!("xtask: video playback is not checked, the hxweb-media port is not built");
        return Ok(());
    }
    open_page(machine, &format!("{site}film"))?;
    for _ in 0..PICTURE_STEPS {
        if visits.contains("/played") {
            return Ok(());
        }
        std::thread::sleep(PICTURE_STEP);
    }
    Err("the film did not play".into())
}

const ZOOMED_PICTURE: usize = 75 * 75;

fn page_fills_the_screen(machine: &mut Machine, dump: &Path, wanted: bool) -> Result<(), String> {
    let (r, g, b) = crate::test_site::PAGE_COLOR;
    let started = Instant::now();
    while started.elapsed() < STEP_BUDGET {
        let image = dump_screen(machine, dump, None)?;
        let is_page = image.at(1, image.height() - 2) == Colour(r, g, b);
        if is_page == wanted {
            return Ok(());
        }
        std::thread::sleep(PICTURE_STEP);
    }
    Err(format!("the page fills the screen: {}, wanted {wanted}", !wanted))
}

fn window_tools(machine: &mut Machine, dump: &Path) -> Result<(), String> {
    machine.press("ctrl-d")?;
    for _ in 0..2 {
        machine.press("ctrl-equal")?;
    }
    let (r, g, b) = crate::test_site::PICTURE_COLOR;
    appears(machine, dump, Colour(r, g, b), ZOOMED_PICTURE, "the larger picture")?;
    machine.press("ctrl-f")?;
    type_text(machine, "ham")?;
    std::thread::sleep(SETTLE);
    machine.snapshot("browser-find")?;
    machine.press("esc")?;
    machine.press("ctrl-0")?;
    machine.press("f11")?;
    page_fills_the_screen(machine, dump, true)?;
    machine.snapshot("browser-fullscreen")?;
    machine.press("f11")?;
    page_fills_the_screen(machine, dump, false)?;
    machine.press("ctrl-l")?;
    type_text(machine, "10")?;
    std::thread::sleep(SETTLE);
    machine.snapshot("browser-offers")?;
    machine.press("esc")?;
    machine.press("esc")?;
    machine.press("f10")?;
    std::thread::sleep(SETTLE);
    machine.snapshot("browser-menu")?;
    machine.press("esc")
}

fn browser(machine: &mut Machine, arch: Arch, (width, height): (usize, usize), dump: &Path) -> Result<(), String> {
    let (port, visits) = crate::test_site::start()?;
    let site = format!("http://10.0.2.2:{port}/");
    start_browser(machine, width, height)?;
    open_page(machine, &site)?;
    picture_appears(machine, dump)?;
    machine.snapshot("browser")?;
    window_tools(machine, dump)?;
    page_stays_painted(machine, dump)?;
    many_tabs(machine, &site)?;
    open_page(machine, &site)?;
    type_text(machine, "hx\n")?;
    machine.expect(&format!("nook-browser: loaded {site}found?q=hx (Found)"), PAGE_BUDGET)?;
    text_is_selected_and_copied(machine, dump)?;
    for wanted in ["/style.css", "/script.js", "/data.json", "/picture.svg", "/found?q=hx"] {
        if !visits.contains(wanted) {
            return Err(format!("the browser never asked for {wanted}"));
        }
    }
    machine.press("alt-left")?;
    machine.expect(&format!("nook-browser: loaded {site} (Test site)"), PAGE_BUDGET)?;
    film_plays(machine, arch, &site, &visits)?;
    machine.press("ctrl-q")?;
    machine.expect("nook-browser: closed", STEP_BUDGET)
}

fn notepad(machine: &mut Machine, width: usize, height: usize) -> Result<(), String> {
    let start = reported(machine, NOOK_START)?;
    click(machine, start, width, height)?;
    machine.expect(NOOK_MENU, STEP_BUDGET)?;
    for letter in ["n", "o", "t", "e", "ret"] {
        machine.press(letter)?;
    }
    machine.expect("nook: started /bin/nook-notepad", STEP_BUDGET)?;
    machine.expect("nook-notepad: editing", STEP_BUDGET)?;
    for letter in ["h", "i"] {
        machine.press(letter)?;
    }
    machine.press("ctrl-s")?;
    machine.expect("nook-notepad: saved 2 bytes to /", STEP_BUDGET)?;
    machine.press("meta_l-up")?;
    machine.expect("nook-ui: window is ", STEP_BUDGET)?;
    machine.press("meta_l-down")?;
    machine.expect("nook-ui: window is ", STEP_BUDGET)?;
    machine.press("meta_l-down")?;
    machine.expect("nook: minimized ", STEP_BUDGET)?;
    let task = reported(machine, "nook: taskbar button 1 at ")?;
    click(machine, task, width, height)?;
    machine.expect("nook: activated ", STEP_BUDGET)?;
    machine.expect("nook: restored ", STEP_BUDGET)?;
    for key in ["ctrl-a", "ctrl-c", "end", "ctrl-v", "ctrl-q"] {
        machine.press(key)?;
    }
    machine.expect("nook-notepad: asking to save", STEP_BUDGET)?;
    machine.snapshot("notepad-dialog")?;
    machine.press("ret")?;
    machine.expect("nook-notepad: saved 4 bytes to /", STEP_BUDGET)?;
    machine.expect("nook-notepad: closed", STEP_BUDGET)
}

fn files(machine: &mut Machine, width: usize, height: usize) -> Result<(), String> {
    const ITEM: &str = "nook-files: item work at ";
    let start = reported(machine, NOOK_START)?;
    click(machine, start, width, height)?;
    machine.expect(NOOK_MENU, STEP_BUDGET)?;
    for letter in ["f", "i", "l", "e", "s", "ret"] {
        machine.press(letter)?;
    }
    machine.expect("nook: started /bin/nook-files", STEP_BUDGET)?;
    machine.expect("nook-files: background at ", STEP_BUDGET)?;
    machine.press("ctrl-n")?;
    machine.expect("nook-files: showing ", STEP_BUDGET)?;
    for key in ["ctrl-a", "w", "o", "r", "k", "ret"] {
        machine.press(key)?;
    }
    machine.expect("nook-files: renamed New Folder to work", STEP_BUDGET)?;
    machine.expect(ITEM, STEP_BUDGET)?;
    machine.expect("\n", STEP_BUDGET)?;
    let item = reported(machine, ITEM)?;
    let background = reported(machine, "nook-files: background at ")?;
    click_with(machine, background, (width, height), "right")?;
    machine.expect("nook-files: context menu for folder", STEP_BUDGET)?;
    std::thread::sleep(SETTLE);
    machine.snapshot("files-menu")?;
    click(machine, item, width, height)?;
    click_with(machine, item, (width, height), "right")?;
    machine.expect("nook-files: context menu for work", STEP_BUDGET)?;
    std::thread::sleep(SETTLE);
    machine.snapshot("files-item-menu")?;
    click(machine, (item.0 + 100, item.1 + 22), width, height)?;
    machine.expect("/work (0 items)", STEP_BUDGET)?;
    machine.press("ctrl-u")?;
    machine.expect("nook-files: showing ", STEP_BUDGET)?;
    machine.expect("nook-files: background at ", STEP_BUDGET)?;
    machine.expect("\n", STEP_BUDGET)?;
    carry_between_windows(machine, (width, height))?;
    let empty = reported(machine, "nook-files: background at ")?;
    click(machine, empty, width, height)?;
    machine.press("esc")?;
    machine.press("ctrl-u")?;
    machine.expect("nook-files: showing /home (", STEP_BUDGET)?;
    machine.press("alt-f4")?;
    machine.expect("nook-files: closed", STEP_BUDGET)
}

fn carry_between_windows(machine: &mut Machine, screen: (usize, usize)) -> Result<(), String> {
    let item = reported(machine, "nook-files: item work at ")?;
    let background = reported(machine, "nook-files: background at ")?;
    let column = screen.0 / ICON_PITCH.0 - 1;
    let cell = (
        column * ICON_PITCH.0 + ICON_PITCH.0 / 2,
        4 * ICON_PITCH.1 + ICON_PITCH.1 / 2,
    );
    carry_icon(machine, item, cell, screen, "file-over-desktop")?;
    machine.expect("nook-files: carrying work", STEP_BUDGET)?;
    machine.expect("/Desktop as work", STEP_BUDGET)?;
    machine.expect("nook-files: showing ", STEP_BUDGET)?;
    std::thread::sleep(HOVER_SETTLE);
    machine.snapshot("file-on-desktop")?;
    carry_icon(machine, cell, background, screen, "icon-over-files")?;
    machine.expect("/Desktop/work came into ", STEP_BUDGET)?;
    machine.expect("nook-files: item work at ", STEP_BUDGET)?;
    std::thread::sleep(HOVER_SETTLE);
    machine.snapshot("icon-in-files")
}

fn pictures(machine: &mut Machine, width: usize, height: usize) -> Result<(), String> {
    let start = reported(machine, NOOK_START)?;
    click(machine, start, width, height)?;
    machine.expect(NOOK_MENU, STEP_BUDGET)?;
    type_text(machine, "term\n")?;
    machine.expect("nook-terminal: the program answered", STEP_BUDGET)?;
    type_text(machine, "mkdir /tmp/shots\n")?;
    type_text(machine, "cp /usr/share/nook/wallpapers/s*.jpg /tmp/shots\n")?;
    type_text(machine, "nook-files /tmp/shots\n")?;
    machine.expect("/shots (4 items)", STEP_BUDGET)?;
    std::thread::sleep(SETTLE);
    for key in ["down", "ret"] {
        machine.press(key)?;
    }
    machine.expect("nook-files: started /bin/nook-pictures", STEP_BUDGET)?;
    machine.expect("nook-pictures: showing s", STEP_BUDGET)?;
    machine.expect("nook-pictures: stage at ", STEP_BUDGET)?;
    std::thread::sleep(SETTLE);
    machine.snapshot("pictures")?;
    for _ in 0..2 {
        machine.press("right")?;
        machine.expect("nook-pictures: showing s", STEP_BUDGET)?;
    }
    for key in ["ctrl-1", "left", "up"] {
        machine.press(key)?;
    }
    std::thread::sleep(SETTLE);
    machine.snapshot("pictures-zoomed")?;
    machine.press("ctrl-q")?;
    machine.expect("nook-pictures: closed", STEP_BUDGET)?;
    std::thread::sleep(HOVER_SETTLE);
    machine.press("ctrl-q")?;
    machine.expect("nook-files: closed", STEP_BUDGET)?;
    std::thread::sleep(HOVER_SETTLE);
    type_text(machine, "exit\n")?;
    machine.expect("nook: 0 windows on the taskbar", STEP_BUDGET)
}

fn pointer_workout(machine: &mut Machine, width: usize, height: usize) -> Result<(), String> {
    const STEPS: usize = 120;
    const PAUSE: Duration = Duration::from_millis(25);
    type_text(machine, "hxtop -b -d 3 > /tmp/top-busy &\n")?;
    std::thread::sleep(Duration::from_millis(300));
    for step in 0..STEPS {
        let phase = step % 40;
        let x = 30 + (phase * width / 2) / 40;
        let y = 40 + (step * 7) % (height / 2);
        send_input(
            machine,
            &[
                axis("abs", "x", absolute(x, width)),
                axis("abs", "y", absolute(y, height)),
            ],
        )?;
        std::thread::sleep(PAUSE);
    }
    std::thread::sleep(Duration::from_secs(2));
    Ok(())
}

fn dialogs(machine: &mut Machine, width: usize, height: usize) -> Result<(), String> {
    type_text(
        machine,
        "nook-dialog save --dir /tmp --name picked.txt > /tmp/dialog-out\n",
    )?;
    if let Err(e) = machine.expect("nook-dialog: file chooser in /tmp", STEP_BUDGET) {
        machine.snapshot("file-dialog-failed")?;
        return Err(e);
    }
    std::thread::sleep(SETTLE);
    machine.snapshot("file-dialog")?;
    machine.press("ret")?;
    machine.expect("nook-dialog: file chooser answered", STEP_BUDGET)?;
    type_text(
        machine,
        "nook-dialog menu --at 300,300 --index Alpha - Beta > /tmp/menu-out\n",
    )?;
    machine.expect("nook-dialog: menu at 300,300", STEP_BUDGET)?;
    std::thread::sleep(SETTLE);
    click(machine, (400, 322), width, height)?;
    machine.expect("nook-dialog: menu answered", STEP_BUDGET)?;
    std::thread::sleep(SETTLE);
    Ok(())
}

fn terminal(machine: &mut Machine, width: usize, height: usize, ports: Ports, dump: &Path) -> Result<(), String> {
    let start = reported(machine, NOOK_START)?;
    click(machine, start, width, height)?;
    machine.expect(NOOK_MENU, STEP_BUDGET)?;
    std::thread::sleep(HOVER_SETTLE);
    machine.snapshot("start-menu")?;
    for letter in ["t", "e", "r", "m", "ret"] {
        machine.press(letter)?;
    }
    const STARTED: &str = "nook: started /bin/nook-terminal as ";
    machine.expect(STARTED, STEP_BUDGET)?;
    machine.expect("\n", STEP_BUDGET)?;
    let pid = machine
        .log
        .rfind(STARTED)
        .and_then(|at| machine.log[at + STARTED.len()..].lines().next())
        .map(|l| l.trim().to_string())
        .ok_or("no terminal process id")?;
    machine.expect("nook-terminal: running /bin/hxsh on /dev/pts/", STEP_BUDGET)?;
    machine.expect("nook-terminal: the program answered", STEP_BUDGET)?;
    terminal_looks(machine, (width, height))?;
    if ports.doom
        && let Err(e) = doom(machine, &dump.with_extension("doom.ppm"))
    {
        type_text(machine, "clear; cat /tmp/doom-sdl.log /tmp/doom-wgpu.log\n")?;
        std::thread::sleep(SETTLE);
        machine.snapshot("doom-failed")?;
        return Err(e);
    }
    wayland_client(machine)?;
    resize_outline(machine, width, height, dump)?;
    packaged_apps(machine, ports.light)?;
    if has_browser() {
        wayland_browser(machine, dump)?;
    }
    if ports.light {
        havoc(machine)?;
        type_text(machine, "fastfetch\n")?;
        std::thread::sleep(SETTLE);
        machine.snapshot("fastfetch-nook")?;
    }
    if ports.vulkan {
        vulkan(machine)?;
    }
    if ports.vulkan {
        reopen(machine, "vulkan", "hello-vulkan", (width, height))?;
    }
    if ports.doom {
        reopen(machine, "doom", "doom-rust-edition --renderer sdl", (width, height))?;
    }
    dialogs(machine, width, height)?;
    type_text(machine, "sleep 2; hxtop -b -d 2 > /tmp/top-nook\n")?;
    std::thread::sleep(Duration::from_secs(6));
    pointer_workout(machine, width, height)?;
    for key in ["e", "x", "i", "t", "spc", "7", "ret"] {
        machine.press(key)?;
    }
    machine.expect("nook-terminal: /bin/hxsh exited with 7", STEP_BUDGET)?;
    machine.expect(&format!("nook: process {pid} exited with 0"), STEP_BUDGET)
}

fn choose_in_terminal(machine: &mut Machine, screen: (usize, usize), steps: usize) -> Result<(), String> {
    let (x, y) = reported(machine, "nook-terminal: text at ")?;
    click_with(machine, (x + 200, y + 100), screen, "right")?;
    std::thread::sleep(HOVER_SETTLE);
    for _ in 0..steps {
        machine.press("down")?;
    }
    machine.press("ret")
}

fn terminal_looks(machine: &mut Machine, screen: (usize, usize)) -> Result<(), String> {
    const COPY: usize = 1;
    const SELECT_ALL: usize = 3;
    const SETTINGS: usize = 5;
    type_text(machine, "ls /usr/share\n")?;
    std::thread::sleep(SETTLE * 2);
    choose_in_terminal(machine, screen, SELECT_ALL - 1)?;
    std::thread::sleep(HOVER_SETTLE);
    machine.snapshot("terminal-selected")?;
    choose_in_terminal(machine, screen, COPY)?;
    machine.expect("nook-terminal: copied ", STEP_BUDGET)?;
    choose_in_terminal(machine, screen, SETTINGS)?;
    machine.expect("nook-terminal: size at ", STEP_BUDGET)?;
    machine.expect("\n", STEP_BUDGET)?;
    std::thread::sleep(SETTLE);
    machine.snapshot("terminal-settings")?;
    let own = reported(machine, "nook-terminal: Background colour at ")?;
    click(machine, own, screen.0, screen.1)?;
    machine.expect("nook-terminal: swatch 002b36 at ", STEP_BUDGET)?;
    machine.expect("\n", STEP_BUDGET)?;
    let swatch = reported(machine, "nook-terminal: swatch 002b36 at ")?;
    click(machine, swatch, screen.0, screen.1)?;
    std::thread::sleep(SETTLE);
    machine.snapshot("terminal-color")?;
    machine.press("ret")?;
    machine.expect("nook-terminal: saved Noto Sans Mono 14", STEP_BUDGET)?;
    std::thread::sleep(SETTLE);
    machine.snapshot("terminal-own-color")?;
    let size = reported(machine, "nook-terminal: size at ")?;
    click(machine, (size.0 + 40, size.1), screen.0, screen.1)?;
    machine.expect("nook-terminal: saved Noto Sans Mono 15", STEP_BUDGET)?;
    let defaults = reported(machine, "nook-terminal: defaults at ")?;
    click(machine, defaults, screen.0, screen.1)?;
    machine.expect("nook-terminal: saved Noto Sans Mono 14", STEP_BUDGET)?;
    machine.press("esc")
}

const CLICKER_STRIKES: u32 = 3;

#[derive(Clone, Copy)]
struct Ports {
    light: bool,
    vulkan: bool,
    doom: bool,
}

const DOOM: &str = "usr/local/bin/doom-rust-edition";
const DOOM_RENDERERS: [&str; 2] = ["sdl", "wgpu"];
const DOOM_SECONDS: u32 = 40;
const DOOM_PLAYING: Duration = Duration::from_secs(20);
const DOOM_MIN_CHANGED: usize = 100_000;
const DOOM_TURN: Duration = Duration::from_millis(700);
const DOOM_MIN_MOVING: usize = 20_000;

fn changed_pixels(before: &Image, after: &Image) -> usize {
    (0..after.height())
        .flat_map(|y| (0..after.width()).map(move |x| (x, y)))
        .filter(|&(x, y)| before.at(x, y) != after.at(x, y))
        .count()
}

fn doom(machine: &mut Machine, dump: &Path) -> Result<(), String> {
    for renderer in DOOM_RENDERERS {
        let before = dump_screen(machine, dump, None)?;
        type_text(
            machine,
            &format!(
                "doom-rust-edition --renderer {renderer} -warp 1 1 > /tmp/doom-{renderer}.log 2>&1 & \
                 sleep {DOOM_SECONDS}; kill $!; sleep 5; kill -0 $! 2>/dev/null && \
                 echo ignored > /tmp/doom-{renderer}.term && kill -KILL $!\n"
            ),
        )?;
        machine.expect(" shows \"DOOM HX Edition\" at ", VULKAN_BUDGET)?;
        std::thread::sleep(DOOM_PLAYING);
        let during = dump_screen(machine, dump, None)?;
        machine.snapshot(&format!("doom-{renderer}"))?;
        let changed = changed_pixels(&before, &during);
        if changed < DOOM_MIN_CHANGED {
            return Err(format!(
                "doom with the {renderer} renderer changed only {changed} pixels"
            ));
        }
        machine.hold("left", DOOM_TURN)?;
        std::thread::sleep(SETTLE);
        let later = dump_screen(machine, dump, None)?;
        machine.snapshot(&format!("doom-{renderer}-turned"))?;
        let moving = changed_pixels(&during, &later);
        if moving < DOOM_MIN_MOVING {
            return Err(format!(
                "turning in doom with the {renderer} renderer changed only {moving} pixels"
            ));
        }
        let quitting = machine.seen;
        machine.expect(" disconnected", VULKAN_BUDGET)?;
        if !machine.log[quitting..].contains("nook: 1 windows on the taskbar") {
            machine.expect("nook: 1 windows on the taskbar", STEP_BUDGET)?;
        }
    }
    Ok(())
}

const REOPENINGS: usize = 2;
const REOPEN_KEPT_KIB: i64 = 20480;
const CLOSE_AT: &str = " close button at ";

const HXPROC_RSS: &str = "$(ps -A -o rss,comm | grep '[h]xproc')";

fn reopen(machine: &mut Machine, tag: &str, command: &str, screen: (usize, usize)) -> Result<(), String> {
    type_text(machine, &format!("set -- {HXPROC_RSS}; before=$1\n"))?;
    for _ in 0..REOPENINGS {
        type_text(machine, &format!("{command} > /dev/null 2>&1\n"))?;
        machine.expect(CLOSE_AT, VULKAN_BUDGET)?;
        machine.expect("\n", STEP_BUDGET)?;
        std::thread::sleep(SETTLE);
        let close = reported(machine, CLOSE_AT)?;
        click(machine, close, screen.0, screen.1)?;
        machine.expect(" disconnected", VULKAN_BUDGET)?;
        std::thread::sleep(SETTLE);
    }
    type_text(
        machine,
        &format!("set -- {HXPROC_RSS}; echo {tag} kept $(($1 - before)) KiB > /tmp/reopen-{tag}\n"),
    )
}

fn reopen_report(machine: &mut Machine, tags: &[&str]) -> Result<(), String> {
    for tag in tags {
        machine.run(&format!("cat /tmp/reopen-{tag}"), &format!("{tag} kept "))?;
        machine.expect("\n", STEP_BUDGET)?;
        let at = machine.log.rfind(&format!("{tag} kept ")).unwrap_or(0) + tag.len() + 6;
        let kept: i64 = machine.log[at..]
            .split_whitespace()
            .next()
            .and_then(|n| n.parse().ok())
            .ok_or_else(|| format!("no memory report after reopening {tag}"))?;
        if kept > REOPEN_KEPT_KIB {
            return Err(format!("hxproc kept {kept} KiB after closing {tag} windows"));
        }
    }
    Ok(())
}

fn doom_report(machine: &mut Machine) -> Result<(), String> {
    machine.run(
        "cat /tmp/doom-sdl.log /tmp/doom-wgpu.log",
        "WGPU renderer ready: llvmpipe",
    )?;
    machine.run(
        "cat /tmp/doom-sdl.log /tmp/doom-wgpu.log | grep -q -e panicked -e unavailable -e failed || echo \"doom logs\" clean",
        "doom logs clean",
    )?;
    machine.run(
        "cat /tmp/doom-*.term 2>/dev/null || echo \"doom ended on\" SIGTERM",
        "doom ended on SIGTERM",
    )
}

const CXX_TEST: &str = "usr/local/bin/cxx-test";
const VULKAN_DEMO: &str = "usr/local/bin/hello-vulkan";
const VULKAN_FRAMES: u32 = 3000;
const PROCESS_MEMORY_RETURNED: &str = "set -- $(ps -A -o rss,comm | grep '[h]xproc'); before=$1; \
    hello-vulkan; set -- $(ps -A -o rss,comm | grep '[h]xproc'); echo hxproc $before KiB, kept $(($1 - before)) KiB; \
    [ $before -gt 0 ] && [ $(($1 - before)) -le 20480 ] && echo \"hxproc returned\" memory";

fn vulkan(machine: &mut Machine) -> Result<(), String> {
    type_text(machine, &format!("hello-vulkan --frames {VULKAN_FRAMES}\n"))?;
    machine.expect("hello-vulkan: drawing with llvmpipe", VULKAN_BUDGET)?;
    machine.expect(" frames, ", VULKAN_BUDGET)?;
    machine.snapshot("hello-vulkan")?;
    machine.expect(
        &format!("hello-vulkan: done after {VULKAN_FRAMES} frames"),
        VULKAN_BUDGET,
    )?;
    machine.expect("nook: 1 windows on the taskbar", STEP_BUDGET)
}

fn packaged_apps(machine: &mut Machine, ports: bool) -> Result<(), String> {
    type_text(machine, "clicker &\n")?;
    machine.expect("clicker: ready", STEP_BUDGET)?;
    std::thread::sleep(SETTLE);
    for _ in 0..CLICKER_STRIKES {
        machine.press("ret")?;
    }
    std::thread::sleep(SETTLE);
    machine.snapshot("pantry-clicker")?;
    machine.press("ctrl-q")?;
    machine.expect(
        &format!("clicker: closed after {CLICKER_STRIKES} clicks with {CLICKER_STRIKES} sparks"),
        STEP_BUDGET,
    )?;
    machine.expect("nook: 1 windows on the taskbar", STEP_BUDGET)?;
    if ports {
        type_text(machine, "hello-wayland & sleep 6; kill $!\n")?;
        machine.expect("hxwayland: client 2 connected", STEP_BUDGET)?;
        machine.expect("hxwayland: client 2 shows ", STEP_BUDGET)?;
        std::thread::sleep(SETTLE);
        machine.snapshot("pantry-hello-wayland")?;
        machine.expect("hxwayland: client 2 disconnected", STEP_BUDGET)?;
        machine.expect("nook: 1 windows on the taskbar", STEP_BUDGET)?;
        std::thread::sleep(SETTLE);
    }
    Ok(())
}

const OLIVE: Colour = Colour(0xa3, 0xb0, 0x5a);
const LOOK_CHANGE: [&str; 5] = [
    "cd; mkdir -p .config; cd .config; touch nook.conf; cp nook.conf /tmp/look\n",
    "echo accent = Olive > new\n",
    "cat nook.conf >> new\n",
    "sleep 20 && mv new nook.conf &\n",
    "nook-browser --wayland\n",
];
const LOOK_RETURN: &str = "cp /tmp/look nook.conf; cd /\n";

fn screen_has(machine: &mut Machine, dump: &Path, colour: Colour) -> Result<bool, String> {
    let image = dump_screen(machine, dump, None)?;
    Ok((0..image.height()).any(|y| (0..image.width()).any(|x| image.at(x, y) == colour)))
}

fn wayland_browser(machine: &mut Machine, dump: &Path) -> Result<(), String> {
    for line in LOOK_CHANGE {
        type_text(machine, line)?;
        std::thread::sleep(HOVER_SETTLE);
    }
    if let Err(e) = machine.expect("Nook Browser\" at ", PAGE_BUDGET) {
        machine.snapshot("wayland-browser-failed")?;
        return Err(e);
    }
    std::thread::sleep(SETTLE);
    machine.snapshot("wayland-browser")?;
    let started = Instant::now();
    while !screen_has(machine, dump, OLIVE)? {
        if started.elapsed() > STEP_BUDGET {
            return Err("the browser does not follow the accent of the system".into());
        }
        std::thread::sleep(HOVER_SETTLE);
    }
    machine.snapshot("wayland-browser-olive")?;
    type_text(machine, "typed")?;
    std::thread::sleep(SETTLE);
    machine.snapshot("wayland-browser-typed")?;
    machine.press("ctrl-q")?;
    if let Err(e) = machine.expect(" disconnected", STEP_BUDGET) {
        machine.snapshot("wayland-browser-failed")?;
        return Err(e);
    }
    machine.expect("nook: 1 windows on the taskbar", STEP_BUDGET)?;
    type_text(machine, LOOK_RETURN)
}

fn type_text(machine: &mut Machine, text: &str) -> Result<(), String> {
    for c in text.chars() {
        let key = match c {
            '-' => String::from("minus"),
            ' ' => String::from("spc"),
            '\n' => String::from("ret"),
            '/' => String::from("slash"),
            ';' => String::from("semicolon"),
            '>' => String::from("shift-dot"),
            '.' => String::from("dot"),
            '&' => String::from("shift-7"),
            '$' => String::from("shift-4"),
            ':' => String::from("shift-semicolon"),
            '?' => String::from("shift-slash"),
            '=' => String::from("equal"),
            '_' => String::from("shift-minus"),
            '!' => String::from("shift-1"),
            '*' => String::from("shift-8"),
            ',' => String::from("comma"),
            c if c.is_ascii_uppercase() => format!("shift-{}", c.to_ascii_lowercase()),
            c => c.to_string(),
        };
        machine.press(&key)?;
    }
    Ok(())
}

const SERIAL_BATCH: usize = 8;
const SERIAL_PAUSE: Duration = Duration::from_millis(60);
const SETTLE: Duration = Duration::from_secs(3);

const HAVOC_CLIENT: u32 = 4;

fn havoc(machine: &mut Machine) -> Result<(), String> {
    type_text(machine, "havoc\n")?;
    machine.expect(&format!("hxwayland: client {HAVOC_CLIENT} connected"), STEP_BUDGET)?;
    machine.expect(&format!("hxwayland: client {HAVOC_CLIENT} shows "), STEP_BUDGET)?;
    machine.snapshot("havoc")?;
    type_text(machine, "echo hamixos\n")?;
    std::thread::sleep(SETTLE);
    machine.snapshot("havoc-typed")?;
    type_text(machine, "exit\n")?;
    machine.expect(&format!("hxwayland: client {HAVOC_CLIENT} disconnected"), STEP_BUDGET)?;
    std::thread::sleep(SETTLE);
    machine.snapshot("havoc-closed")?;
    Ok(())
}

const TERMINAL_FRAME: (usize, usize) = (740, 468);
const TASKBAR_HEIGHT: usize = 36;
const CORNER_INSET: usize = 3;
const RESIZE_BY: (usize, usize) = (90, 80);
const OUTLINE_MIN_CHANGED: usize = 200;

fn pointer_at(machine: &mut Machine, (x, y): (usize, usize), screen: (usize, usize)) -> Result<(), String> {
    send_input(
        machine,
        &[
            axis("abs", "x", absolute(x, screen.0)),
            axis("abs", "y", absolute(y, screen.1)),
        ],
    )
}

fn outline_change(before: &Image, during: &Image, to: (usize, usize), screen: (usize, usize)) -> usize {
    let (width, height) = screen;
    let edge_y = to.1 + CORNER_INSET - 1;
    (width / 4..to.0)
        .flat_map(|x| (edge_y.saturating_sub(4)..edge_y + 4).map(move |y| (x, y)))
        .filter(|&(x, y)| y < height && before.at(x, y) != during.at(x, y))
        .count()
}

fn drag_corner(
    machine: &mut Machine,
    from: (usize, usize),
    to: (usize, usize),
    screen: (usize, usize),
    dump: &Path,
) -> Result<usize, String> {
    pointer_at(machine, from, screen)?;
    std::thread::sleep(HOVER_SETTLE);
    let before = dump_screen(machine, dump, None)?;
    send_input(machine, &[button("left", true)])?;
    let mut changed = 0;
    for _ in 0..NUDGES {
        pointer_at(machine, (to.0 - 1, to.1), screen)?;
        pointer_at(machine, to, screen)?;
        std::thread::sleep(HOVER_SETTLE);
        changed = outline_change(&before, &dump_screen(machine, dump, None)?, to, screen);
        if changed >= OUTLINE_MIN_CHANGED {
            break;
        }
    }
    machine.snapshot("resize-outline")?;
    send_input(machine, &[button("left", false)])?;
    Ok(changed)
}

fn resize_outline(machine: &mut Machine, width: usize, height: usize, dump: &Path) -> Result<(), String> {
    let screen = (width, height);
    let corner = (
        (width + TERMINAL_FRAME.0) / 2 - CORNER_INSET,
        (height - TASKBAR_HEIGHT + TERMINAL_FRAME.1) / 2 - CORNER_INSET,
    );
    let pulled = (
        (corner.0 + RESIZE_BY.0).min(width - CORNER_INSET),
        (corner.1 + RESIZE_BY.1).min(height - TASKBAR_HEIGHT - CORNER_INSET),
    );
    let changed = drag_corner(machine, corner, pulled, screen, dump)?;
    if changed < OUTLINE_MIN_CHANGED {
        return Err(format!(
            "no resize outline along the new bottom edge ({changed} pixels changed)"
        ));
    }
    machine.expect("nook-ui: window is ", STEP_BUDGET)?;
    std::thread::sleep(HOVER_SETTLE);
    drag_corner(machine, pulled, corner, screen, dump)?;
    machine.expect("nook-ui: window is ", STEP_BUDGET)?;
    std::thread::sleep(HOVER_SETTLE);
    Ok(())
}

fn wayland_client(machine: &mut Machine) -> Result<(), String> {
    let typed = "hxwayland-test".chars().map(|c| match c {
        '-' => String::from("minus"),
        c => c.to_string(),
    });
    for key in typed.chain([String::from("ret")]) {
        machine.press(&key)?;
    }
    const CONNECTED: &str = " connected";
    let earlier = machine.log[..machine.seen]
        .lines()
        .filter(|line| line.starts_with("hxwayland: client ") && line.ends_with(CONNECTED))
        .count();
    if earlier == 0 {
        machine.expect("hxwayland: listening on /var/run/user/1001/", STEP_BUDGET)?;
    }
    let client = format!("hxwayland: client {}", earlier + 1);
    machine.expect(&format!("{client}{CONNECTED}"), STEP_BUDGET)?;
    machine.expect(&format!("{client} shows \"hello\" at 200x120"), STEP_BUDGET)?;
    machine.snapshot("wayland-client")?;
    machine.expect(&format!("{client} broke the protocol"), STEP_BUDGET)?;
    machine.expect("nook: 1 windows on the taskbar", STEP_BUDGET)
}

fn check_screen(machine: &mut Machine, dump: &Path) -> Result<(), String> {
    let image = dump_screen(machine, dump, None)?;
    let console = screen::read_console(&image, BACKGROUND).ok_or("no console font fits the screen")?;
    let (layout, lines) = (console.layout, &console.lines);
    println!(
        "\nconsole screen as {}x{} cells of {}x{} pixels:",
        layout.columns, layout.rows, layout.cell_width, layout.cell_height
    );
    for line in lines {
        println!("  |{line}|");
    }
    if !console.shows(UKRAINIAN) {
        return Err(format!("the screen does not show {UKRAINIAN:?}"));
    }
    let typed = format!("{PROMPT}{SCREEN_LINE}");
    lines
        .windows(2)
        .any(|w| w[0] == typed && w[1] == SCREEN_ANSWER)
        .then_some(())
        .ok_or_else(|| format!("the screen does not show {typed:?} followed by {SCREEN_ANSWER:?}"))
}

fn top(machine: &mut Machine) -> Result<(), String> {
    machine.run("hxtop", "PROGRAM")?;
    machine.expect("by cpu", STEP_BUDGET)?;
    machine.snapshot("hxtop")?;
    machine.press("s")?;
    machine.expect("PID↓", STEP_BUDGET)?;
    machine.press("q")?;
    machine.run("echo top closed", "\ntop closed")
}

fn fastfetch(machine: &mut Machine) -> Result<(), String> {
    machine.run("fastfetch --pipe", "HamixOS 0.")?;
    for line in ["Kernel: HamixOS ", "CPU: ", "GPU: ", "Memory: ", "MiB / "] {
        machine.expect(line, STEP_BUDGET)?;
    }
    machine.run("clear; fastfetch", "C.UTF-8")?;
    std::thread::sleep(SETTLE);
    machine.snapshot("fastfetch")?;
    machine.run("echo fetch done", "\nfetch done")
}

fn choose_in_menu(machine: &mut Machine) -> Result<(), String> {
    machine.expect(MENU_COUNTDOWN, BOOT_BUDGET)?;
    machine.press("down")?;
    machine.expect("> 2. ", STEP_BUDGET)?;
    machine.press("up")?;
    machine.expect("> 1. ", STEP_BUDGET)?;
    machine.press("ret")
}

pub fn test_volume(arch: Arch) -> PathBuf {
    crate::root().join(format!("target/system/hxfs-{}.img", arch.name()))
}

pub fn system(opts: &Options, scratch: PathBuf) -> Result<(), String> {
    if !opts.pages.is_empty() || opts.parts.contains(&Part::Browser) {
        crate::nook_browser::require()?;
    }
    let image = test_volume(opts.arch);
    crate::volume::for_test(&image)?;
    session(opts, scratch)?;
    let is_partial = opts.desktop_only || !opts.parts.is_empty() || opts.ps2_only || opts.net == NetCard::Radio;
    match is_partial || !opts.commands.is_empty() || !opts.pages.is_empty() {
        true => Ok(()),
        false => crate::volume::verify_test(&image, crate::userland::FONTS[0].1),
    }
}

pub fn installed_volume(arch: Arch) -> PathBuf {
    crate::root().join(format!("target/system/installed-{}.img", arch.name()))
}

const INSTALLED_USER: &str = "oleh";
const INSTALLED_PASSWORD: &str = "installed-secret";
const DISK_PASSWORD: &str = "disk-secret";
const DISK_PROMPT: &str = "Disk password: ";
const INSTALLED_HOST: &str = "test-board";
const INSTALLED_MIB: u64 = 512;
const ROOM_FOR_SWAP_MIB: u64 = 256;

pub fn installed(opts: &Options, scratch: PathBuf) -> Result<(), String> {
    crate::volume::for_test(&test_volume(opts.arch))?;
    let mut plan = Plan::new(opts.arch, Board::Generic, Product::Installed);
    plan.account = (!opts.first_start).then(|| Account {
        name: INSTALLED_USER.into(),
        password: INSTALLED_PASSWORD.into(),
    });
    plan.mebibytes = INSTALLED_MIB;
    plan.disk_password = opts.encrypted.then(|| DISK_PASSWORD.into());
    let image = installed_volume(opts.arch);
    let newer = format!("{}.1", release::version());
    let repository = crate::pantry::build(opts, &newer, &crate::root().join("target/pantry/system"))?
        .parent()
        .map(Path::to_path_buf)
        .ok_or("no repository directory")?;
    builder::installed(&plan, opts, &image)?;
    leave_room_after(&image, ROOM_FOR_SWAP_MIB)?;
    let opts = Options {
        boot: Boot::Installed(Firmware::Uefi),
        ..opts.clone()
    };
    let configured = match opts.first_start {
        true => set_up(&opts, &scratch),
        false => Ok(()),
    };
    let with_screen = |step: fn(&Options, &Path) -> Result<(), String>| match opts.serial_only {
        true => Ok(()),
        false => step(&opts, &scratch),
    };
    let result = configured
        .and_then(|()| with_screen(graphical_login))
        .and_then(|()| first_start(&opts, &scratch))
        .and_then(|()| swap_on_disk(&opts, &scratch))
        .and_then(|()| match opts.encrypted {
            true => change_disk_keys(&opts, &scratch),
            false => Ok(()),
        })
        .and_then(|()| upgrade_system(&opts, &scratch, repository, &newer))
        .and_then(|()| return_to_previous(&opts, &scratch, &newer))
        .and_then(|()| second_start(&opts, &scratch))
        .and_then(|()| with_screen(console_login_to_desktop));
    let _ = std::fs::remove_file(&image);
    result
}

const TARGET_MIB: u64 = 3072;
const INSTALL_BUDGET: Duration = Duration::from_secs(600);

fn empty_disk(path: &Path) -> Result<(), String> {
    std::fs::File::create(path)
        .and_then(|file| file.set_len(TARGET_MIB << 20))
        .map_err(|e| format!("{}: {e}", path.display()))
}

fn target_number(machine: &Machine) -> Result<String, String> {
    let size = format!(") {TARGET_MIB} MiB, empty");
    let line = machine.log.lines().rev().find(|line| line.contains(&size));
    line.and_then(|line| line.trim().split(')').next())
        .map(str::to_string)
        .ok_or_else(|| "the installer does not offer the empty disk".into())
}

fn live_medium(opts: &Options, scratch: &Path) -> Result<Machine, String> {
    let mut machine = start(opts, scratch)?;
    machine.expect(USER_PROMPT, BOOT_BUDGET)?;
    if !opts.serial_only {
        started(&mut machine, "hxgpu: adapter Red Hat Virtio 1.0 GPU")?;
    }
    let deadline = Instant::now() + SETTLE;
    while Instant::now() < deadline {
        machine.pump()?;
    }
    Ok(machine)
}

fn install_in_console(opts: &Options, scratch: &Path, is_encrypted: bool) -> Result<(), String> {
    let mut machine = live_medium(opts, scratch)?;
    machine.type_line("hxinstall")?;
    machine.expect("Disk number: ", STEP_BUDGET)?;
    let number = target_number(&machine)?;
    machine.type_line("99")?;
    machine.expect("Choose a disk from the list", STEP_BUDGET)?;
    machine.answer("Disk number: ", &number)?;
    machine.answer("Swap size in MiB", "128")?;
    machine.answer("Computer name [hamixos]: ", INSTALLED_HOST)?;
    machine.answer("User name: ", "Root")?;
    machine.expect("a user name has up to 31", STEP_BUDGET)?;
    machine.answer("User name: ", INSTALLED_USER)?;
    machine.answer_new_password(INSTALLED_PASSWORD)?;
    machine.answer("Encrypt the disk?", if is_encrypted { "y" } else { "" })?;
    if is_encrypted {
        machine.answer_new_password(DISK_PASSWORD)?;
    }
    machine.answer("Type erase to continue: ", "erase")?;
    machine.expect("hxsetup: disk", STEP_BUDGET)?;
    let started = Instant::now();
    machine.expect("HamixOS is installed", INSTALL_BUDGET)?;
    println!("xtask: installed in {:?}", started.elapsed());
    machine.expect("Restart the computer", STEP_BUDGET)
}

fn press_in_wizard(machine: &mut Machine, name: &str, screen: (usize, usize)) -> Result<(), String> {
    let at = reported(machine, &format!("nook-install: {name} at "))?;
    click(machine, at, screen.0, screen.1)
}

fn turn_wizard(machine: &mut Machine, name: &str, screen: (usize, usize)) -> Result<(), String> {
    press_in_wizard(machine, name, screen)?;
    machine.expect("nook-install: page is shown", STEP_BUDGET)
}

fn install_in_window(opts: &Options, scratch: &Path, is_encrypted: bool) -> Result<(), String> {
    let mut machine = live_medium(opts, scratch)?;
    machine.type_line("doas /bin/sh -c '/bin/login -f live /bin/nook & /bin/login -f live /bin/nook-welcome'")?;
    machine.expect("doas (live) password:", STEP_BUDGET)?;
    machine.type_line("")?;
    machine.expect(NOOK_READY, STEP_BUDGET)?;
    started(&mut machine, "hxdisplay: took the screen")?;
    started(&mut machine, "nook: desktop ready")?;
    let image = dump_screen(&mut machine, &scratch.join("installer.ppm"), None)?;
    let screen = (image.width(), image.height());
    machine.snapshot("welcome")?;
    let install = reported(&machine, "nook-welcome: install at ")?;
    click(&mut machine, install, screen.0, screen.1)?;
    machine.expect("nook-install: disk 0 at ", STEP_BUDGET)?;
    machine.expect("nook-install: page is shown", STEP_BUDGET)?;
    machine.snapshot("install-disk")?;
    turn_wizard(&mut machine, "manual", screen)?;
    turn_wizard(&mut machine, "next", screen)?;
    machine.snapshot("install-parts")?;
    turn_wizard(&mut machine, "part 1", screen)?;
    machine.snapshot("install-part-chosen")?;
    turn_wizard(&mut machine, "fill", screen)?;
    machine.snapshot("install-parts-filled")?;
    turn_wizard(&mut machine, "next", screen)?;
    press_in_wizard(&mut machine, "host", screen)?;
    machine.press("ctrl-a")?;
    type_text(&mut machine, INSTALLED_HOST)?;
    for (entry, text) in [
        ("name", INSTALLED_USER),
        ("password", INSTALLED_PASSWORD),
        ("repeat", "different"),
    ] {
        press_in_wizard(&mut machine, entry, screen)?;
        type_text(&mut machine, text)?;
    }
    press_in_wizard(&mut machine, "next", screen)?;
    std::thread::sleep(SETTLE);
    machine.snapshot("install-account-refused")?;
    press_in_wizard(&mut machine, "repeat", screen)?;
    machine.press("ctrl-a")?;
    type_text(&mut machine, INSTALLED_PASSWORD)?;
    if is_encrypted {
        turn_wizard(&mut machine, "encrypt", screen)?;
        for entry in ["disk password", "disk repeat"] {
            press_in_wizard(&mut machine, entry, screen)?;
            type_text(&mut machine, DISK_PASSWORD)?;
        }
    }
    machine.snapshot("install-account")?;
    turn_wizard(&mut machine, "next", screen)?;
    turn_wizard(&mut machine, "agree", screen)?;
    machine.snapshot("install-summary")?;
    let started = Instant::now();
    press_in_wizard(&mut machine, "next", screen)?;
    machine.expect("nook-install: installing", STEP_BUDGET)?;
    machine.expect("Copying the system", STEP_BUDGET)?;
    machine.snapshot("install-working")?;
    machine.expect("nook-install: installed", INSTALL_BUDGET)?;
    println!("xtask: installed in {:?}", started.elapsed());
    machine.expect("nook-install: page is shown", STEP_BUDGET)?;
    machine.snapshot("install-done")?;
    press_in_wizard(&mut machine, "next", screen)?;
    match machine.stopped(STEP_BUDGET) {
        true => Ok(()),
        false => Err("the computer does not restart after the installation".into()),
    }
}

fn check_installed(opts: &Options, scratch: &Path) -> Result<(), String> {
    let mut machine = installed_login(opts, scratch)?;
    let steps = [
        ("id", "uid=1000(oleh) gid=1000(oleh) groups=1000(oleh),0(wheel)"),
        ("hostname", "\ntest-board"),
        ("ls -ld /home/oleh", "drwx------"),
        ("ls /etc/setup-pending", "No such file"),
        ("ls /bin/hxinstall", "No such file"),
        ("ls /bin/nook-install", "No such file"),
        ("ls /usr/share/install", "No such file"),
        ("ls -l /bin/hxauth", "-rwsr-xr-x"),
        ("swapinfo -h", if opts.serial_only { "128M" } else { "disk" }),
        (
            "echo kept over a restart > note; sync; cat note",
            "\nkept over a restart",
        ),
    ];
    for (line, answer) in steps {
        machine.run_at(USER_PROMPT, line, answer)?;
    }
    if !machine.log.contains("MiB on disk") {
        return Err("the swap partition made by the installer is not used".into());
    }
    as_administrator(&mut machine, "touch /bin/x", "Read-only file system")?;
    as_administrator(&mut machine, "pantry system", release::version())?;
    shut_down(&mut machine)
}

pub fn installer(opts: &Options, scratch: &Path) -> Result<(), String> {
    crate::volume::for_test(&test_volume(opts.arch))?;
    let target = installed_volume(opts.arch);
    match opts.serial_only {
        true => empty_disk(&target)?,
        false => crate::volume::with_neighbour(&target, TARGET_MIB << 20)?,
    }
    let live = Options {
        boot: Boot::Iso(IsoStart {
            firmware: Firmware::Uefi,
            medium: Medium::Disc,
        }),
        cmdline: userland::SYSTEM_CMDLINE.to_string(),
        extra: vec![
            "-drive".into(),
            format!("if=none,id=target,format=raw,file={}", target.display()),
            "-device".into(),
            "virtio-blk-pci,drive=target".into(),
        ],
        ..opts.clone()
    };
    let on = |firmware| Options {
        boot: Boot::Installed(firmware),
        ..opts.clone()
    };
    let live = Options {
        encrypted: false,
        ..live
    };
    let installed = match opts.serial_only {
        true => install_in_console(&live, scratch, opts.encrypted),
        false => {
            install_in_window(&live, scratch, opts.encrypted).and_then(|()| crate::volume::check_neighbour(&target))
        }
    };
    let result = installed
        .and_then(|()| check_installed(&on(Firmware::Uefi), scratch))
        .and_then(|()| match (opts.arch, opts.serial_only) {
            (Arch::X86_64, true) => second_login(&on(Firmware::Bios), scratch),
            _ => Ok(()),
        });
    let _ = std::fs::remove_file(&target);
    result
}

fn second_login(opts: &Options, scratch: &Path) -> Result<(), String> {
    let mut machine = installed_login(opts, scratch)?;
    machine.run_at(USER_PROMPT, "cat note", "\nkept over a restart")?;
    shut_down(&mut machine)
}

fn leave_room_after(image: &Path, mebibytes: u64) -> Result<(), String> {
    let grown = std::fs::OpenOptions::new()
        .append(true)
        .open(image)
        .and_then(|file| file.set_len(file.metadata()?.len() + (mebibytes << 20)));
    grown.map_err(|e| format!("{}: {e}", image.display()))
}

fn swap_on_disk(opts: &Options, scratch: &Path) -> Result<(), String> {
    let mut machine = installed_login(opts, scratch)?;
    if opts.first_start {
        machine.run_at(USER_PROMPT, "swapinfo -h", "128M")?;
        as_administrator(&mut machine, "swapctl create 64", "swapctl: ")?;
    } else {
        machine.run_at(USER_PROMPT, "swapctl create 128", "Operation not permitted")?;
        as_administrator(&mut machine, "swapctl create 9999", "No space left on device")?;
        as_administrator(&mut machine, "swapctl create 128", "\n")?;
        machine.run_at(USER_PROMPT, "swapinfo -h", "128M")?;
    }
    shut_down(&mut machine)?;
    drop(machine);
    let mut machine = installed_login(opts, scratch)?;
    if !machine.log.contains("128 MiB on disk") {
        return Err("the swap partition is not found after a restart".into());
    }
    shut_down(&mut machine)
}

fn change_disk_keys(opts: &Options, scratch: &Path) -> Result<(), String> {
    const TEMPORARY: &str = "another-secret";
    const QUESTION: &str = "Disk password or recovery key:";
    let with_secret = |secret: &str| Options {
        disk_secret: Some(secret.into()),
        ..opts.clone()
    };
    let mut machine = installed_login(opts, scratch)?;
    machine.run_at(USER_PROMPT, "diskkey status", "only root can do this")?;
    as_administrator(&mut machine, "diskkey status", "Recovery key: no")?;
    as_administrator(&mut machine, "diskkey recovery", QUESTION)?;
    machine.type_secret("wrong")?;
    machine.expect("diskkey: wrong password", STEP_BUDGET)?;
    as_administrator(&mut machine, "diskkey recovery", QUESTION)?;
    machine.type_secret(DISK_PASSWORD)?;
    machine.expect("Recovery key: ", STEP_BUDGET)?;
    machine.expect("no longer works", STEP_BUDGET)?;
    let recovery = machine
        .log
        .rsplit_once("Recovery key: ")
        .and_then(|(_, rest)| rest.lines().next())
        .map(|line| line.trim().to_string())
        .ok_or("diskkey printed no recovery key")?;
    as_administrator(&mut machine, "diskkey password", QUESTION)?;
    machine.type_secret(DISK_PASSWORD)?;
    machine.answer_new_password(TEMPORARY)?;
    machine.expect("The disk password is changed", STEP_BUDGET)?;
    shut_down(&mut machine)?;
    drop(machine);
    shut_down(&mut installed_login(&with_secret(TEMPORARY), scratch)?)?;
    let mut machine = installed_login(&with_secret(&recovery), scratch)?;
    as_administrator(&mut machine, "diskkey password", QUESTION)?;
    machine.type_secret(&recovery)?;
    machine.answer_new_password(DISK_PASSWORD)?;
    machine.expect("The disk password is changed", STEP_BUDGET)?;
    as_administrator(&mut machine, "diskkey forget-recovery", QUESTION)?;
    machine.type_secret(DISK_PASSWORD)?;
    machine.expect("The recovery key no longer works", STEP_BUDGET)?;
    as_administrator(&mut machine, "diskkey status", "Recovery key: no")?;
    shut_down(&mut machine)
}

fn set_up(opts: &Options, scratch: &Path) -> Result<(), String> {
    let mut machine = start(opts, scratch)?;
    machine.expect("Welcome to HamixOS", BOOT_BUDGET)?;
    machine.answer("Computer name [hamixos]:", "-bad-")?;
    machine.expect("Use letters, digits", STEP_BUDGET)?;
    machine.answer("Computer name [hamixos]:", INSTALLED_HOST)?;
    machine.answer("Swap size in MiB, 0 for none", "7")?;
    machine.expect("Use 0 or a number from 64", STEP_BUDGET)?;
    machine.answer("Swap size in MiB, 0 for none", "128")?;
    machine.expect("Swap of 128 MiB is ready", STEP_BUDGET)?;
    machine.answer("User name:", "root")?;
    machine.expect("root is a system name", STEP_BUDGET)?;
    machine.answer("User name:", INSTALLED_USER)?;
    machine.answer_new_password(INSTALLED_PASSWORD)?;
    if !opts.serial_only {
        machine.expect("nook-dm: ready, 1 accounts", STEP_BUDGET)?;
        log_in_over_serial(&mut machine)?;
    }
    machine.expect(BANNER, STEP_BUDGET)?;
    machine.run_at(USER_PROMPT, "hostname; ls /etc/setup-pending", INSTALLED_HOST)?;
    machine.expect("No such file", STEP_BUDGET)?;
    shut_down(&mut machine)
}

fn installed_login(opts: &Options, scratch: &Path) -> Result<Machine, String> {
    let mut machine = start(opts, scratch)?;
    machine.expect(LOGIN_PROMPT, BOOT_BUDGET)?;
    if !machine.log.contains("hxfs: volume \"hamixos\"") || machine.log.contains("volume \"system-test\"") {
        return Err("the system did not take its own volume".into());
    }
    for (name, secret) in [("root", ""), ("live", ""), (INSTALLED_USER, "wrong")] {
        machine.type_line(name)?;
        machine.answer_secret(PASSWORD_PROMPT, secret)?;
        machine.expect("Login incorrect", STEP_BUDGET)?;
        machine.expect(LOGIN_PROMPT, STEP_BUDGET)?;
    }
    machine.type_line(INSTALLED_USER)?;
    machine.answer_secret(PASSWORD_PROMPT, INSTALLED_PASSWORD)?;
    machine.expect(BANNER, STEP_BUDGET)?;
    Ok(machine)
}

fn as_administrator(machine: &mut Machine, command: &str, answer: &str) -> Result<(), String> {
    machine.run_at(USER_PROMPT, &format!("doas {command}"), "password:")?;
    machine.type_secret(INSTALLED_PASSWORD)?;
    machine.expect(answer, STEP_BUDGET)
}

fn upgrade_as_administrator(machine: &mut Machine, answer: &str) -> Result<(), String> {
    as_administrator(machine, "pantry upgrade", "to download)")?;
    machine.expect(answer, DOWNLOAD_BUDGET)
}

fn shut_down(machine: &mut Machine) -> Result<(), String> {
    as_administrator(machine, "poweroff", "\n")?;
    stops(machine)
}

fn log_in_over_serial(machine: &mut Machine) -> Result<(), String> {
    machine.type_line("")?;
    machine.expect(LOGIN_PROMPT, STEP_BUDGET)?;
    machine.type_line(INSTALLED_USER)?;
    machine.answer_secret(PASSWORD_PROMPT, INSTALLED_PASSWORD)
}

fn leave_desktop(machine: &mut Machine) -> Result<(), String> {
    machine.press("ctrl-alt-backspace")?;
    machine.expect("nook: leaving the session", STEP_BUDGET)
}

fn graphical_login(opts: &Options, scratch: &Path) -> Result<(), String> {
    let mut machine = start(opts, scratch)?;
    machine.expect("nook-dm: ready, 1 accounts", BOOT_BUDGET)?;
    machine.snapshot("nook-dm")?;
    machine.press_secret("wrong")?;
    machine.expect("nook-dm: refused", STEP_BUDGET)?;
    machine.snapshot("nook-dm-refused")?;
    machine.press_secret(INSTALLED_PASSWORD)?;
    machine.expect("nook: desktop ready", STEP_BUDGET)?;
    machine.snapshot("nook-after-dm")?;
    leave_desktop(&mut machine)?;
    machine.expect("nook-dm: ready, 1 accounts", STEP_BUDGET)
}

fn change_login_mode(machine: &mut Machine, mode: &str) -> Result<(), String> {
    machine.run_at(USER_PROMPT, &format!("loginmode {mode}"), PASSWORD_PROMPT)?;
    machine.type_secret("wrong")?;
    machine.expect("loginmode: wrong password", STEP_BUDGET)?;
    machine.run_at(USER_PROMPT, &format!("loginmode {mode}"), PASSWORD_PROMPT)?;
    machine.type_secret(INSTALLED_PASSWORD)?;
    machine.expect(&format!("The login mode is {mode}"), STEP_BUDGET)
}

fn console_login_to_desktop(opts: &Options, scratch: &Path) -> Result<(), String> {
    let mut machine = start(opts, scratch)?;
    machine.expect(LOGIN_PROMPT, BOOT_BUDGET)?;
    log_in_over_serial(&mut machine)?;
    machine.expect("nook: desktop ready", STEP_BUDGET)?;
    if machine.log.contains("nook-dm: ready") {
        return Err("nook-dm started although it is turned off".into());
    }
    leave_desktop(&mut machine)?;
    machine.expect(LOGIN_PROMPT, STEP_BUDGET)
}

fn first_start(opts: &Options, scratch: &Path) -> Result<(), String> {
    let mut machine = installed_login(opts, scratch)?;
    let steps = [
        ("id", "uid=1000(oleh) gid=1000(oleh) groups=1000(oleh),0(wheel)"),
        ("pwd", "\n/home/oleh"),
        ("ls /home; ls -ld /home/oleh", "drwx------"),
        ("cat /etc/master.passwd", "Permission denied"),
        ("echo no > /etc/passwd", "Permission denied"),
        ("ls /bin | grep -c -e -test -e -probe", "\n0"),
        ("ls -l /bin/hxauth", "-rwsr-xr-x"),
        ("echo kept over a restart > note; cat note", "\nkept over a restart"),
    ];
    for (line, answer) in steps {
        machine.run_at(USER_PROMPT, line, answer)?;
    }
    as_administrator(&mut machine, "sh -c 'echo set by oleh > /etc/motd.local; id -u'", "\n0")?;
    change_login_mode(&mut machine, "text")?;
    shut_down(&mut machine)
}

fn second_start(opts: &Options, scratch: &Path) -> Result<(), String> {
    let mut machine = installed_login(opts, scratch)?;
    machine.run_at(USER_PROMPT, "cat note", "\nkept over a restart")?;
    machine.run_at(USER_PROMPT, "cat /etc/motd.local", "\nset by oleh")?;
    machine.run_at(USER_PROMPT, "ls -l /etc/motd.local", " root wheel ")?;
    if machine.log.contains("nook-dm: ready") {
        return Err("nook-dm started although only the console is chosen".into());
    }
    change_login_mode(&mut machine, "console")?;
    shut_down(&mut machine)
}

fn upgrade_system(opts: &Options, scratch: &Path, repository: PathBuf, newer: &str) -> Result<(), String> {
    let mut machine = installed_login(opts, scratch)?;
    let current = release::version();
    let port = serve_pantry(repository)?;
    let at = |flavour: &str| format!("pantry repos set main http://{GUEST_GATEWAY}:{port}/{flavour}");
    machine.run_at(USER_PROMPT, "cat /usr/release", &format!("\nversion {current}"))?;
    machine.run_at(USER_PROMPT, "pantry system rollback", "Permission denied")?;
    as_administrator(&mut machine, "touch /bin/x", "Read-only file system")?;
    as_administrator(&mut machine, "pantry system rollback", "there is no other system")?;
    as_administrator(&mut machine, &at("damaged"), "run `pantry update`")?;
    as_administrator(&mut machine, "pantry update", "signature verified)")?;
    upgrade_as_administrator(&mut machine, "does not match the signed index")?;
    as_administrator(&mut machine, &at("good"), "run `pantry update`")?;
    as_administrator(&mut machine, "pantry update", "signature verified)")?;
    as_administrator(
        &mut machine,
        "pantry system",
        &format!("offered:     HamixOS {newer} from main"),
    )?;
    upgrade_as_administrator(&mut machine, &format!("HamixOS {newer} is ready, restart to use it"))?;
    as_administrator(&mut machine, "pantry upgrade", "waits for a restart")?;
    machine.run_at(USER_PROMPT, "cat /usr/release", &format!("\nversion {current}"))?;
    shut_down(&mut machine)
}

fn return_to_previous(opts: &Options, scratch: &Path, newer: &str) -> Result<(), String> {
    let current = release::version();
    let mut machine = installed_login(opts, scratch)?;
    machine.run_at(USER_PROMPT, "cat /usr/release", &format!("\nversion {newer}"))?;
    machine.run_at(USER_PROMPT, "cat note /etc/motd.local", "\nset by oleh")?;
    machine.run_at(USER_PROMPT, "ls -l /bin/hxauth", "-rwsr-xr-x")?;
    machine.run_at(USER_PROMPT, "ls /system | wc -l", "\n       2")?;
    as_administrator(
        &mut machine,
        "pantry system rollback",
        &format!("the next start uses HamixOS {current}"),
    )?;
    shut_down(&mut machine)?;
    drop(machine);
    let mut machine = installed_login(opts, scratch)?;
    machine.run_at(USER_PROMPT, "cat /usr/release", &format!("\nversion {current}\r\n"))?;
    shut_down(&mut machine)
}

fn disk(machine: &mut Machine, arch: Arch) -> Result<(), String> {
    if arch != Arch::Riscv64 && !machine.log.contains("hxfs: checksums by cpu instructions") {
        return Err("hxfs does not use the cpu's crc32c instructions".into());
    }
    if !machine.log.contains("hxfs: volume \"system-test\"") {
        return Err("the log has no hxfs volume".into());
    }
    let steps = [
        ("cat /mnt/from-host", "\nwritten by the host"),
        (
            "echo written by hamixos > /mnt/from-guest; cat /mnt/from-guest",
            "\nwritten by hamixos",
        ),
        (
            "mkdir -p /mnt/a/b && mv /mnt/a/b /mnt/tree && rmdir /mnt/a && ls /mnt",
            "tree",
        ),
        (
            "f=/usr/share/fonts/noto/NotoSans-Regular.ttf; cp $f /mnt/tree/large && diff $f /mnt/tree/large && echo same",
            "\nsame",
        ),
        (
            "cp /mnt/from-host /mnt/x; echo and by hamixos >> /mnt/x; mv /mnt/x /mnt/tree/renamed; tail -n 1 /mnt/tree/renamed",
            "\nand by hamixos",
        ),
        ("cp /bin/id /mnt/id && /mnt/id", "uid=0(root) gid=0(wheel)"),
        (
            "ln -s tree/renamed /mnt/soft && head -n 1 /mnt/soft",
            "\nwritten by the host",
        ),
        (
            "ln /mnt/soft /mnt/hard && rm /mnt/soft && readlink /mnt/hard",
            "\ntree/renamed",
        ),
        ("rmdir /mnt/tree", "Directory not empty"),
        (
            "chmod 600 /mnt/from-guest; su user -c 'cat /mnt/from-guest'",
            "Permission denied",
        ),
        ("df /mnt | tail -n 1 | tr -s ' ' | cut -d ' ' -f 6", "\n/mnt"),
        ("sync && echo synced", "\nsynced"),
    ];
    steps.iter().try_for_each(|(line, answer)| machine.run(line, answer))
}

fn services(machine: &mut Machine) -> Result<(), String> {
    let steps = [
        (
            "hxctl status console | tr -d 0-9",
            "\nconsole running pid  for s,  restarts",
        ),
        ("hxctl start nothing", "hxctl: no service nothing"),
        ("su user -c hxctl", "hxctl: cannot reach hxinit: Permission denied"),
        (
            "su user -c poweroff",
            "poweroff: cannot reach hxinit: Permission denied",
        ),
    ];
    steps.iter().try_for_each(|(line, answer)| machine.run(line, answer))
}

const CONFINED_DISKS: &str = "hxdev: /svc/dev/disk: DMA is confined to an IoSpace";
const PS2_ONLY_COMMAND: &str = "id";

fn chosen_commands(machine: &mut Machine, commands: &[String]) -> Result<(), String> {
    for command in commands {
        machine.run(&format!("{command}; echo ended with $?"), "\nended with ")?;
        machine.expect("\n", STEP_BUDGET)?;
        let ending = machine.log[..machine.seen].trim_end().rsplit(' ').next();
        if ending != Some("0") {
            return Err(format!("{command:?} failed"));
        }
    }
    Ok(())
}

fn desktop(machine: &mut Machine, opts: &Options, scratch: &Path) -> Result<(), String> {
    let installed = |program: &str| opts.ports && crate::ports::install_root(opts.arch).join(program).exists();
    nook(
        machine,
        opts,
        &scratch.join(format!("nook-{}.ppm", opts.arch.name())),
        Ports {
            light: opts.ports,
            vulkan: installed(VULKAN_DEMO),
            doom: installed(DOOM),
        },
        &recorded_audio(opts.arch),
    )
}

fn unlock_root(machine: &mut Machine) -> Result<(), String> {
    for locked in ["root", "user"] {
        machine.type_line(locked)?;
        machine.answer_secret(PASSWORD_PROMPT, "")?;
        machine.expect("Login incorrect", STEP_BUDGET)?;
        machine.expect(LOGIN_PROMPT, STEP_BUDGET)?;
    }
    machine.type_line("live")?;
    machine.run_at(USER_PROMPT, "doas passwd root", "doas (live) password:")?;
    machine.type_line("")?;
    machine.expect("Changing password for", STEP_BUDGET)?;
    machine.answer_new_password(ROOT_PASSWORD)?;
    machine.run_at(USER_PROMPT, "exit", "exit")?;
    machine.log_in("root", Some(ROOT_PASSWORD))?;
    machine.run(
        "su user -c /bin/hxdisplay-test",
        "hxdisplay-test: Display(NotPermitted)",
    )?;
    storm_of_messages(machine)
}

fn storm_of_messages(machine: &mut Machine) -> Result<(), String> {
    for service in ["vfs", "proc", "net", "swap", "time"] {
        machine.run(
            &format!("su user -c '/bin/hxproto-storm {service}'"),
            "calmed after 20000",
        )?;
    }
    machine.run("su user -c 'echo still $((40 + 2))'", "still 42")
}

fn session(opts: &Options, scratch: PathBuf) -> Result<(), String> {
    let plain = Options {
        cmdline: String::new(),
        ..opts.clone()
    };
    let repository = crate::pantry::build(&plain, release::version(), &crate::root().join("target/pantry/system"))?
        .parent()
        .map(Path::to_path_buf)
        .ok_or("no repository directory")?;
    let mut machine = start(opts, &scratch)?;
    choose_in_menu(&mut machine)?;
    live_session(&mut machine, opts.ps2_only, opts.usb)?;
    unlock_root(&mut machine)?;
    if opts.iommu.is_present() && !machine.log.contains(CONFINED_DISKS) {
        return Err("the DMA of the disk driver is not confined by the IOMMU".into());
    }
    if !opts.commands.is_empty() {
        return chosen_commands(&mut machine, &opts.commands);
    }
    if !opts.pages.is_empty() {
        return browse(&mut machine, &opts.pages, &scratch.join("browse.ppm"));
    }
    if opts.net == NetCard::Radio {
        return wireless(&mut machine);
    }
    if opts.ps2_only {
        return chosen_commands(&mut machine, &[PS2_ONLY_COMMAND.to_string()]);
    }
    if opts.parts.contains(&Part::Sound) {
        sound(&mut machine, opts)?;
    }
    if opts.parts.iter().all(|&part| part == Part::Sound) && !opts.parts.is_empty() {
        return Ok(());
    }
    if opts.desktop_only || !opts.parts.is_empty() {
        if opts.parts.is_empty() || opts.parts.contains(&Part::Terminal) {
            pantry(&mut machine, repository, opts.ports)?;
        }
        return desktop(&mut machine, opts, &scratch);
    }
    let arch = opts.arch.name();
    let steps = [
        ("echo hello from hamixos", "\nhello from hamixos".to_string()),
        ("uname -a", format!("HamixOS hamixos {VERSION} MicroHX {arch}")),
        ("ls /etc", "hxinit.conf".to_string()),
        ("cat /etc/hxinit.conf", "command /bin/getty -a live".to_string()),
        ("echo saved in tmp > /tmp/note", String::new()),
        ("cat /tmp/note", "\nsaved in tmp".to_string()),
        ("cd /etc", String::new()),
        ("pwd", "\n/etc".to_string()),
        ("ls", "hxinit.conf".to_string()),
        ("echo layered > /usr/note; cat /usr/note", "\nlayered".to_string()),
        ("rm /usr/note; ls /usr/note", "No such file or directory".to_string()),
        ("/bin/hxproc-test exit 7; echo status $?", "\nstatus 7".to_string()),
        (
            "/bin/hxproc-test print hello from a child",
            "\nhello from a child".to_string(),
        ),
        ("/bin/hxproc-test print kept in a file > /tmp/out", String::new()),
        ("cat /tmp/out", "\nkept in a file".to_string()),
        ("ls /dev", "zero".to_string()),
        ("echo gone > /dev/null", String::new()),
        (
            "/bin/hxproc-test print hello pipe | /bin/hxproc-test upper",
            "\nHELLO PIPE".to_string(),
        ),
        (
            "/bin/hxproc-test print three stages | /bin/hxproc-test upper | /bin/hxproc-test upper > /tmp/up",
            String::new(),
        ),
        ("cat /tmp/up", "\nTHREE STAGES".to_string()),
        ("cd /", String::new()),
        ("/bin/hxlibc-test", "HXLIBC-TEST: PASS".to_string()),
        ("/bin/hxlibc-test swap 960", SWAP_HELD.to_string()),
        ("swapinfo -h", "\ncompressed".to_string()),
        ("/bin/hxstd-test", "HXSTD-TEST: PASS".to_string()),
        ("nosuch", "sh: nosuch: not found".to_string()),
        ("sh -c 'exec echo replaced'", "\nreplaced".to_string()),
        (
            "cd; echo n=$((6 * 7)) $(echo nested) ${HOME}",
            "\nn=42 nested /root".to_string(),
        ),
        (
            "for i in 3 1 2; do echo l$i; done | sort | tr -d l | wc -l",
            "\n       3".to_string(),
        ),
        (
            "seq 9 >/tmp/nine; echo $(head -2 /tmp/nine) $(tail -2 /tmp/nine) $(tail -n +8 </tmp/nine) $(seq 9 | tail -c 4)",
            "\n1 2 8 9 8 9 8 9".to_string(),
        ),
        (
            "tail -fn 1 /tmp/nine >/tmp/seen & sleep 1; echo ten >>/tmp/nine; sleep 2; kill $!; echo $(cat /tmp/seen)",
            "\n9 ten".to_string(),
        ),
        (
            "mkdir -p /tmp/a/b && cd /tmp/a/b && touch x.txt y.txt && echo *.txt",
            "\nx.txt y.txt".to_string(),
        ),
        (
            "case $PWD in */b) echo matched;; *) echo missed;; esac",
            "\nmatched".to_string(),
        ),
        ("f() { echo in $1 with $#; }; f one two", "\nin one with 2".to_string()),
        ("ls /bin | grep -c -E '^(sh|ls|cat)$'", "\n3".to_string()),
        ("printf '%s=%04d\\n' code 7", "\ncode=0007".to_string()),
        ("id", "uid=0(root) gid=0(wheel)".to_string()),
        (
            "touch -t 202501021530 /tmp/old && ls -l /tmp/old",
            "Jan  2  2025 /tmp/old".to_string(),
        ),
        (
            "ln /tmp/old /tmp/new && ls -l /tmp/new",
            " 2 root wheel 0 Jan  2  2025 /tmp/new".to_string(),
        ),
        ("ln -s old /tmp/soft && readlink /tmp/soft", "\nold".to_string()),
        (
            "ls -l /tmp/soft | tr -s ' ' | cut -d ' ' -f 1,9-",
            "\nlrwxrwxrwx /tmp/soft -> old".to_string(),
        ),
        (
            "HISTFILE=/tmp/history; alias say='echo alias:' e='say ' w=chained && alias say",
            "\nsay='echo alias:'".to_string(),
        ),
        ("e w", "\nalias: chained".to_string()),
        ("unalias say; say 2>&1 | wc -l", "\n       1".to_string()),
        ("grep -c '^e w$' $HISTFILE", "\n1".to_string()),
        (
            "printf 'a b\\nc\\n' | xargs -n 2 echo x | tr '\\n' ,",
            "\nx a b,x c,".to_string(),
        ),
        ("echo one two | xargs -I {} echo [{}]", "\n[one two]".to_string()),
        ("printf 'AB\\n' | od -c", "\n0000000   A   B  \\n".to_string()),
        ("printf 'AB' | od -A x -t x1", "\n000000 41 42".to_string()),
        (
            "test -n \"$(sysctl -n hw.model)\" && echo model known",
            "\nmodel known".to_string(),
        ),
        (
            "hxtop -b > /tmp/top && head -n 24 /tmp/top && grep -q PROGRAM /tmp/top && grep -q '[0-9] hxtop ' /tmp/top && grep -q 'hxvfs  *system' /tmp/top && echo top ok",
            "\ntop ok".to_string(),
        ),
        (SCREEN_LINE, format!("\n{SCREEN_ANSWER}")),
    ];
    for (line, answer) in &steps {
        let silence = if answer == SWAP_HELD { SWAP_BUDGET } else { STEP_BUDGET };
        machine.run_within(line, answer, silence)?;
    }
    top(&mut machine)?;
    accounts(&mut machine)?;
    machine.run("pw usermod live -e 0; id live", "uid=1001(live)")?;
    held_backspace(&mut machine)?;
    machine.run(
        "cp /bin/id /var/id && chmod 4755 /var/id && su user -c /var/id",
        "uid=1000(user) gid=1000(user) euid=0(root)",
    )?;
    machine.run(
        "cp /bin/id /tmp/id && chmod 4755 /tmp/id && su user -c /tmp/id",
        "\nuid=1000(user) gid=1000(user)",
    )?;
    machine.run(
        "su user -c 'cat /dev/zero > /tmp/hog'; echo spare > /tmp/spare && cat /tmp/spare; rm /tmp/hog /tmp/spare",
        "No space left on device",
    )?;
    machine.expect("\nspare", STEP_BUDGET)?;
    machine.run("cp /bin/id /dev/shm/id; /dev/shm/id", "/dev/shm/id: permission denied")?;
    machine.run("/bin/hxlibc-test raw", "raw ready")?;
    machine.type_line("ab")?;
    machine.expect("\r\n\r\nhxlibc-test: raw got 61 62 0d", STEP_BUDGET)?;
    machine.run("/bin/hxlibc-test poll-key", "hxlibc-test: poll waiting")?;
    machine.type_line("key")?;
    machine.expect("hxlibc-test: polled key", STEP_BUDGET)?;
    machine.run("sh /usr/share/hxutils/test.sh", "hxutils-test: PASS")?;
    machine.run("vi /tmp/typed", "[new file]")?;
    machine.press("i")?;
    machine.type_line("seen in vi")?;
    machine.press("esc")?;
    machine.type_line(":wq")?;
    machine.run("cat /tmp/typed", "\nseen in vi")?;
    disk(&mut machine, opts.arch)?;
    services(&mut machine)?;
    machine.run("/bin/hxlibc-test main-exit", "worker outlived main")?;
    machine.run("echo status $?", "\nstatus 0")?;
    machine.run("/bin/hxlibc-test spin", "hxlibc-test: spinning")?;
    machine.press("ctrl-c")?;
    machine.expect("^C", STEP_BUDGET)?;
    machine.run("echo status $?", "\nstatus 130")?;
    machine.run("/bin/hxlibc-test spin", "hxlibc-test: spinning")?;
    machine.press("ctrl-z")?;
    machine.expect("^Z", STEP_BUDGET)?;
    machine.expect("Stopped", STEP_BUDGET)?;
    machine.run("jobs", "Stopped   \t/bin/hxlibc-test spin")?;
    machine.run("fg", "\n/bin/hxlibc-test spin")?;
    machine.press("ctrl-c")?;
    machine.run("echo status $?", "\nstatus 130")?;
    machine.run("/bin/hxlibc-test catch-interrupt", "hxlibc-test: waiting for ^C")?;
    machine.press("ctrl-c")?;
    machine.expect("hxlibc-test: caught SIGINT", STEP_BUDGET)?;
    machine.run("echo status $?", "\nstatus 0")?;
    machine.run("echo ask; /bin/hxproc-test readline", "\nask")?;
    machine.type_line("typed for a child")?;
    machine.expect("\nchild read typed for a child", STEP_BUDGET)?;
    machine.run("read -p 'words: ' a b; echo [$b] [$a]", "\nwords: ")?;
    machine.type_line("first second third")?;
    machine.expect("\n[second third] [first]", STEP_BUDGET)?;
    let clock = match opts.arch {
        Arch::X86_64 => "hxtime: cmos clock, ",
        Arch::Aarch64 => "hxtime: firmware clock, ",
        Arch::Riscv64 => "hxtime: goldfish clock, ",
    };
    if !machine.log.contains(clock) {
        return Err(format!("the log has no {clock:?}"));
    }
    started(&mut machine, "hxdev-probe: a driver reaches only its own devices")?;
    clock_rate(&mut machine)?;
    machine.run("/bin/hxlibc-test ukrainian", UKRAINIAN)?;
    network(&mut machine, opts.net)?;
    sound(&mut machine, opts)?;
    machine.run(SCREEN_LINE, &format!("\n{SCREEN_ANSWER}"))?;
    std::thread::sleep(Duration::from_secs(1));
    check_screen(&mut machine, &scratch.join(format!("console-{arch}.ppm")))?;
    check_second_output(&mut machine, &scratch.join(format!("virtio-gpu-{arch}.ppm")))?;
    windows(&mut machine, &scratch.join(format!("windows-{arch}.ppm")))?;
    if opts.ports && crate::ports::install_root(opts.arch).join(CXX_TEST).exists() {
        machine.run(
            "cxx-test",
            "cxx-test: threads=10 map=2 float=3.25 caught=boom alive=1 slept=1 root=1",
        )?;
    }
    if opts.ports && crate::ports::install_root(opts.arch).join(VULKAN_DEMO).exists() {
        machine.run(PROCESS_MEMORY_RETURNED, "hxproc returned memory")?;
    }
    if opts.ports {
        fastfetch(&mut machine)?;
    }
    pantry(&mut machine, repository, opts.ports)?;
    desktop(&mut machine, opts, &scratch)?;
    machine.type_line("poweroff")?;
    machine.expect("Stopping services", STEP_BUDGET)?;
    machine.expect("hxinit: console ", STEP_BUDGET)?;
    machine.expect("hxinit: services stopped", STEP_BUDGET)?;
    stops(&mut machine)
}

pub fn recorded_audio(arch: Arch) -> PathBuf {
    crate::root().join(format!("target/system/audio-{}.wav", arch.name()))
}

const TONE_HZ: f64 = 440.0;
const TONE_TOLERANCE_HZ: f64 = 10.0;
const TONE_PEAK: std::ops::RangeInclusive<i16> = 12_000..=20_000;
const LOUD: i16 = 2_000;
const STEADY_SHARE: usize = 10;
const WAV_HEADER: usize = 44;

const MENU_POINTER: (usize, usize) = (60, 22);
const MENU_PROBE: (usize, usize) = (165, 22);
const ICON_PITCH: (usize, usize) = (110, 96);
const CORNER_WAIT: Duration = Duration::from_millis(1_500);
const HOVER_SETTLE: Duration = Duration::from_millis(800);
const MOVE_SETTLE: Duration = Duration::from_millis(300);
const HOVER_BRIGHTNESS: u8 = 0x58;
const PCM_FRAME: usize = 4;

fn loud_since(recording: &Path, offset: usize) -> Result<(), String> {
    let wav = std::fs::read(recording).map_err(|e| format!("{}: {e}", recording.display()))?;
    let start = offset.max(WAV_HEADER).next_multiple_of(PCM_FRAME);
    let loud = wav
        .get(start..)
        .unwrap_or_default()
        .as_chunks::<2>()
        .0
        .iter()
        .any(|&s| i16::from_le_bytes(s).saturating_abs() > LOUD);
    match loud {
        true => Ok(()),
        false => Err("the startup sound was not heard".into()),
    }
}

fn heard_tone(wav: &[u8]) -> Result<(f64, i16), String> {
    let field = |at: usize, width: usize| -> Result<u32, String> {
        let bytes = wav.get(at..at + width).ok_or("the recording has no header")?;
        Ok(bytes.iter().rev().fold(0u32, |acc, &b| acc << 8 | u32::from(b)))
    };
    let (channels, rate, bits) = (field(22, 2)? as usize, field(24, 4)?, field(34, 2)?);
    if bits != 16 || channels == 0 || rate == 0 {
        return Err(format!("the recording is {bits}-bit, {channels} channels at {rate} Hz"));
    }
    let left: Vec<i16> = wav[WAV_HEADER..]
        .chunks_exact(2 * channels)
        .map(|frame| i16::from_le_bytes([frame[0], frame[1]]))
        .collect();
    let first = left
        .iter()
        .position(|s| s.abs() > LOUD)
        .ok_or("the recording is silent")?;
    let last = left.iter().rposition(|s| s.abs() > LOUD).unwrap_or(first);
    let tone = &left[first..=last];
    let peak = tone.iter().map(|s| s.saturating_abs()).max().unwrap_or(0);
    Ok((steady_frequency(tone, rate), peak))
}

fn steady_frequency(tone: &[i16], rate: u32) -> f64 {
    let crossings: Vec<usize> = (1..tone.len())
        .filter(|&i| (tone[i - 1] < 0) != (tone[i] < 0))
        .collect();
    let mut halves: Vec<usize> = crossings.windows(2).map(|pair| pair[1] - pair[0]).collect();
    halves.sort_unstable();
    let Some(&median) = halves.get(halves.len() / 2) else {
        return 0.0;
    };
    halves.retain(|&half| half.abs_diff(median) * STEADY_SHARE <= median);
    let samples: usize = halves.iter().sum();
    halves.len() as f64 * f64::from(rate) / 2.0 / samples.max(1) as f64
}

fn sound(machine: &mut Machine, opts: &Options) -> Result<(), String> {
    let greeting = opts.sound.greeting();
    if !machine.log.contains(greeting) {
        return Err(format!("the log has no {greeting:?}"));
    }
    machine.run("/bin/hxlibc-test tone 1", "hxlibc-test: tone played")?;
    std::thread::sleep(Duration::from_secs(1));
    let path = recorded_audio(opts.arch);
    let wav = std::fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    let (frequency, peak) = heard_tone(&wav)?;
    println!("\nxtask: recorded a {frequency:.1} Hz tone peaking at {peak}");
    match (frequency - TONE_HZ).abs() <= TONE_TOLERANCE_HZ && TONE_PEAK.contains(&peak) {
        true => Ok(()),
        false => Err(format!(
            "expected a {TONE_HZ} Hz tone, heard {frequency:.1} Hz peaking at {peak}"
        )),
    }
}

const GUEST_GATEWAY: &str = "10.0.2.2";

#[derive(Clone, Copy)]
enum Flavour {
    Good,
    ForgedIndex,
    ForgedKey,
    DamagedArchives,
}

fn flavour_of(path: &str) -> Option<(Flavour, &str)> {
    let (prefix, rest) = path.strip_prefix('/')?.split_once('/')?;
    let flavour = match prefix {
        "good" => Flavour::Good,
        "forged" => Flavour::ForgedIndex,
        "rekeyed" => Flavour::ForgedKey,
        "damaged" => Flavour::DamagedArchives,
        _ => return None,
    };
    let clean = rest.split('/').all(|part| {
        !part.is_empty()
            && !part.starts_with('.')
            && part.chars().all(|c| c.is_ascii_alphanumeric() || "._-".contains(c))
    });
    clean.then_some((flavour, rest))
}

fn repository_file(repo: &Path, path: &str) -> Option<Vec<u8>> {
    let (flavour, rest) = flavour_of(path)?;
    let mut data = std::fs::read(repo.join(rest)).ok()?;
    match flavour {
        Flavour::Good => {}
        Flavour::ForgedIndex if rest.ends_with("/INDEX") => {
            data = String::from_utf8_lossy(&data).replace("Spark", "Spork").into_bytes();
        }
        Flavour::ForgedKey if rest.ends_with("/KEY") => {
            data = String::from_utf8_lossy(&data)
                .replace("generation ", "generation 9")
                .into_bytes();
        }
        Flavour::DamagedArchives if rest.ends_with(".tar") || rest.ends_with(".cpio") => {
            let middle = data.len() / 2;
            data[middle] ^= 0x55;
        }
        _ => {}
    }
    Some(data)
}

fn serve_repository(stream: &mut std::net::TcpStream, repo: &Path) {
    let mut request = Vec::new();
    let mut byte = [0u8; 1];
    while !request.ends_with(b"\r\n\r\n") && request.len() < 8192 && stream.read(&mut byte).is_ok_and(|n| n == 1) {
        request.push(byte[0]);
    }
    let text = String::from_utf8_lossy(&request);
    let path = text
        .lines()
        .next()
        .and_then(|l| l.strip_prefix("GET "))
        .and_then(|l| l.split(' ').next());
    let reply = match path.and_then(|p| repository_file(repo, p)) {
        Some(body) => {
            let mut reply = format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            )
            .into_bytes();
            reply.extend_from_slice(&body);
            reply
        }
        None => b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_vec(),
    };
    let _ = stream.write_all(&reply);
}

fn serve_pantry(repo: PathBuf) -> Result<u16, String> {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").map_err(|e| format!("pantry server: {e}"))?;
    let port = listener.local_addr().map_err(|e| format!("pantry server: {e}"))?.port();
    std::thread::spawn(move || {
        for mut stream in listener.incoming().flatten() {
            serve_repository(&mut stream, &repo);
        }
    });
    Ok(port)
}

fn use_repository(machine: &mut Machine, port: u16, flavour: &str) -> Result<(), String> {
    machine.run(
        &format!("pantry repos set main http://{GUEST_GATEWAY}:{port}/{flavour}; pantry repos"),
        &format!("\nmain http://{GUEST_GATEWAY}:{port}/{flavour} ("),
    )
}

fn pantry(machine: &mut Machine, repo: PathBuf, ports: bool) -> Result<(), String> {
    machine.run("pantry list --available", "no package list yet, run `pantry update`")?;
    let port = serve_pantry(repo)?;
    use_repository(machine, port, "forged")?;
    machine.run("pantry update", "the index signature does not verify")?;
    use_repository(machine, port, "rekeyed")?;
    machine.run("pantry update", "the key notice is not signed by the root key")?;
    use_repository(machine, port, "damaged")?;
    machine.run("pantry update", "packages (serial ")?;
    machine.run("pantry install clicker", "the archive does not match the signed index")?;
    machine.run("ls /usr/local/bin/clicker", "No such file or directory")?;
    use_repository(machine, port, "good")?;
    machine.run("pantry update", "signature verified)")?;
    machine.run(
        "pantry search spark",
        "\nclicker 1.0.0 - Spark, a small clicker game for Nook",
    )?;
    machine.run("pantry info clicker", "license:     GPL-3.0-or-later")?;
    machine.run("pantry install clicker", "\ninstalled clicker 1.0.0 (3 files)")?;
    machine.run("pantry install clicker", "\nnothing to do")?;
    machine.run("pantry list", "\nclicker 1.0.0")?;
    machine.run("pantry files clicker", "\n/usr/local/bin/clicker")?;
    machine.run("pantry owner /usr/local/bin/clicker", "belongs to clicker 1.0.0")?;
    machine.run("pantry remove clicker", "\nremoved clicker 1.0.0")?;
    machine.run("ls /usr/local/bin/clicker", "No such file or directory")?;
    machine.run("pantry install clicker", "\ninstalled clicker 1.0.0")?;
    if ports {
        machine.run("pantry install hello-wayland", "\ninstalled hello-wayland 1.0.0")?;
    }
    machine.run("pantry upgrade", "\neverything is up to date")
}

const FULL_DATAGRAM: usize = 1472;

fn ntp_reply(request: &[u8]) -> Vec<u8> {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default();
    let seconds = (now.as_secs() + NTP_EPOCH + NTP_LEAD) as u32;
    let fraction = ((u64::from(now.subsec_nanos()) << 32) / 1_000_000_000) as u32;
    let stamp = [seconds.to_be_bytes(), fraction.to_be_bytes()].concat();
    let mut reply = vec![0u8; NTP_BYTES];
    (reply[0], reply[1]) = (NTP_ANSWER, 1);
    reply[24..32].copy_from_slice(&request[40..48]);
    reply[32..40].copy_from_slice(&stamp);
    reply[40..48].copy_from_slice(&stamp);
    reply
}

fn serve_host_peer() -> Result<u16, String> {
    let tcp = std::net::TcpListener::bind("127.0.0.1:0").map_err(|e| format!("host tcp: {e}"))?;
    let port = tcp.local_addr().map_err(|e| format!("host tcp: {e}"))?.port();
    let udp = std::net::UdpSocket::bind(("127.0.0.1", port)).map_err(|e| format!("host udp: {e}"))?;
    std::thread::spawn(move || {
        if let Ok((mut stream, _)) = tcp.accept() {
            let mut line = Vec::new();
            let mut byte = [0u8; 1];
            while stream.read(&mut byte).is_ok_and(|n| n == 1) && byte[0] != b'\n' {
                line.push(byte[0]);
            }
            let reply = format!("pong to {}\n", String::from_utf8_lossy(&line));
            let _ = stream.write_all(reply.as_bytes());
        }
    });
    std::thread::spawn(move || {
        let mut buffer = [0u8; FULL_DATAGRAM];
        while let Ok((n, from)) = udp.recv_from(&mut buffer) {
            let reply = match n {
                NTP_BYTES if buffer[0] == NTP_REQUEST => ntp_reply(&buffer[..n]),
                FULL_DATAGRAM => buffer.to_vec(),
                _ => [b"echo ", &buffer[..n]].concat(),
            };
            let _ = udp.send_to(&reply, from);
        }
    });
    Ok(port)
}

fn wireless(machine: &mut Machine) -> Result<(), String> {
    let prompt = format!("Password for {}", radio::NETWORK);
    let join = format!("wlanctl join {}", radio::NETWORK);
    let joined = format!("connected to {}", radio::NETWORK);
    let leased = "until ifconfig net0 | grep -q 'inet 10.0.2.15'; do sleep 1; done; echo leased";
    machine.run("ifconfig net0", "net0: flags=<UP> mtu 1500")?;
    machine.run("wlanctl scan", radio::NETWORK)?;
    machine.run("wlanctl scan | awk '/hamix/ { print $2, $4 }'", "\n6 WPA2")?;
    machine.type_line(&join)?;
    machine.answer_secret(&prompt, "short")?;
    machine.expect("a password has 8 to 63 characters", STEP_BUDGET)?;
    machine.type_line(&join)?;
    machine.answer_secret(&prompt, "wrong password")?;
    machine.expect("the password is wrong", STEP_BUDGET)?;
    machine.type_line(&join)?;
    machine.answer_secret(&prompt, radio::PASSPHRASE)?;
    machine.expect(&joined, STEP_BUDGET)?;
    machine.run(leased, "\nleased")?;
    machine.run("ifconfig net0", "net0: flags=<UP,RUNNING> mtu 1500")?;
    let port = serve_host_peer()?;
    machine.run(
        &format!("/bin/hxlibc-test net {GUEST_GATEWAY} {port}"),
        "hxlibc-test: net local 10.0.2.15",
    )?;
    machine.expect("hxlibc-test: tcp got pong to ping from hamixos", STEP_BUDGET)?;
    machine.expect(
        "hxlibc-test: udp got echo datagram from hamixos from port ",
        STEP_BUDGET,
    )?;
    machine.expect("hxlibc-test: net datagrams passed", STEP_BUDGET)?;
    machine.run(
        "ls -l /etc/wireless.keys | cut -c 1-10; grep -c . /etc/wireless.keys",
        "\n-rw-------",
    )?;
    machine.run("su live -c 'cat /etc/wireless.keys'", "Permission denied")?;
    machine.run("wlanctl leave; sleep 1; wlanctl", "\nnot connected")?;
    machine.type_line(&join)?;
    machine.answer_secret(&prompt, "")?;
    machine.expect(&joined, STEP_BUDGET)?;
    machine.run(leased, "\nleased")?;
    machine.run("ifconfig net0 down; ifconfig net0", "net0: flags=<")?;
    machine.run(
        &format!("wlanctl forget {}; sleep 1; wc -c < /etc/wireless.keys", radio::NETWORK),
        "\n       0",
    )?;
    wireless_settings(machine)?;
    println!("system: wireless network joined, used and forgotten");
    Ok(())
}

fn wireless_settings(machine: &mut Machine) -> Result<(), String> {
    machine.run("/bin/login -f live /bin/nook &", "nook: desktop ready")?;
    let scene = crate::root().join("target/system/wireless.ppm");
    let image = dump_screen(machine, &scene, None)?;
    let (width, height) = (image.width(), image.height());
    let network = reported(machine, "nook: tray Network at ")?;
    click(machine, network, width, height)?;
    machine.expect("nook: network popover settings at ", STEP_BUDGET)?;
    machine.expect("\n", STEP_BUDGET)?;
    let settings = reported(machine, "nook: network popover settings at ")?;
    click(machine, settings, width, height)?;
    machine.expect("nook-settings: mode Off at ", STEP_BUDGET)?;
    machine.expect("nook-settings: ready", STEP_BUDGET)?;
    let mode = reported(machine, "nook-settings: mode Wireless at ")?;
    click(machine, mode, width, height)?;
    let item_report = format!("nook-settings: network {} at ", radio::NETWORK);
    machine.expect(&item_report, STEP_BUDGET)?;
    machine.expect("\n", STEP_BUDGET)?;
    let item = reported(machine, &item_report)?;
    click(machine, item, width, height)?;
    machine.expect(&format!("nook-settings: chose {}", radio::NETWORK), STEP_BUDGET)?;
    machine.snapshot("settings-wifi-password")?;
    type_text(machine, radio::PASSPHRASE)?;
    type_text(machine, "\n")?;
    machine.expect("hxnet: net0 10.0.2.15/24 gateway 10.0.2.2", STEP_BUDGET)?;
    std::thread::sleep(SETTLE);
    machine.snapshot("settings-wifi-connected")?;
    let item = reported(machine, &item_report)?;
    click(machine, item, width, height)?;
    machine.expect(&format!("nook-settings: chose {}", radio::NETWORK), STEP_BUDGET)?;
    machine.expect("nook-settings: network action at ", STEP_BUDGET)?;
    machine.expect("\n", STEP_BUDGET)?;
    let action = reported(machine, "nook-settings: network action at ")?;
    click(machine, action, width, height)?;
    machine.expect(&format!("nook-settings: left {}: true", radio::NETWORK), STEP_BUDGET)?;
    machine.expect("network Not connected", STEP_BUDGET)
}

fn network(machine: &mut Machine, card: NetCard) -> Result<(), String> {
    for line in [card.announced(), "hxnet: net0 10.0.2.15/24 gateway 10.0.2.2"] {
        if !machine.log.contains(line) {
            return Err(format!("the log has no {line:?}"));
        }
    }
    let port = serve_host_peer()?;
    machine.run(
        &format!("/bin/hxlibc-test net {GUEST_GATEWAY} {port}"),
        "hxlibc-test: net local 10.0.2.15",
    )?;
    machine.expect("hxlibc-test: tcp got pong to ping from hamixos", STEP_BUDGET)?;
    machine.expect(
        "hxlibc-test: udp got echo datagram from hamixos from port ",
        STEP_BUDGET,
    )?;
    machine.expect("hxlibc-test: net datagrams passed", STEP_BUDGET)?;
    machine.run(
        &format!("sntp {GUEST_GATEWAY}:{port} | awk '{{ print ($1 > 900 && $1 < 1100) ? \"ahead\" : $0 }}'"),
        "\nahead",
    )
}

fn live_session(machine: &mut Machine, ps2_only: bool, bus: UsbBus) -> Result<(), String> {
    machine.expect(BANNER, BOOT_BUDGET)?;
    if machine.log.contains(LOGIN_PROMPT) {
        return Err("the live session asked for a login".into());
    }
    machine.run_at(USER_PROMPT, "id", "uid=1001(live) gid=1001(live)")?;
    machine.expect(USER_PROMPT, STEP_BUDGET)?;
    screen_handover(machine)?;
    match ps2_only {
        true => ps2_pointer(machine)?,
        false => {
            pointer(machine)?;
            usb(machine, bus)?;
        }
    }
    machine.type_line("exit")?;
    machine.expect(LOGIN_PROMPT, STEP_BUDGET)
}

fn send_input(machine: &mut Machine, events: &[String]) -> Result<(), String> {
    machine.qmp(&format!(
        "{{\"execute\":\"input-send-event\",\"arguments\":{{\"events\":[{}]}}}}",
        events.join(",")
    ))
}

fn axis(kind: &str, axis: &str, value: i32) -> String {
    format!("{{\"type\":\"{kind}\",\"data\":{{\"axis\":\"{axis}\",\"value\":{value}}}}}")
}

fn button(name: &str, down: bool) -> String {
    format!("{{\"type\":\"btn\",\"data\":{{\"down\":{down},\"button\":\"{name}\"}}}}")
}

fn key(code: &str, down: bool) -> String {
    format!("{{\"type\":\"key\",\"data\":{{\"down\":{down},\"key\":{{\"type\":\"qcode\",\"data\":\"{code}\"}}}}}}")
}

fn started(machine: &mut Machine, line: &str) -> Result<(), String> {
    match machine.log.contains(line) {
        true => Ok(()),
        false => machine.expect(line, STEP_BUDGET),
    }
}

fn plug(machine: &mut Machine, driver: &str, id: &str, attached: &str) -> Result<(), String> {
    machine.qmp(&format!(
        "{{\"execute\":\"device_add\",\"arguments\":{{\"driver\":\"{driver}\",\"bus\":\"usb.0\",\"id\":\"{id}\"}}}}"
    ))?;
    machine.expect(attached, STEP_BUDGET)
}

fn unplug(machine: &mut Machine, id: &str) -> Result<(), String> {
    machine.qmp(&format!(
        "{{\"execute\":\"device_del\",\"arguments\":{{\"id\":\"{id}\"}}}}"
    ))?;
    machine.expect(": disconnected", STEP_BUDGET)
}

fn screen_handover(machine: &mut Machine) -> Result<(), String> {
    for line in [
        "hxgpu-probe: captured the screen: true",
        "hxgpu-probe: took the screen",
        "hxgpu-probe: gave the screen back",
    ] {
        started(machine, line)?;
    }
    Ok(())
}

fn pointer(machine: &mut Machine) -> Result<(), String> {
    for line in ["hxinput: virtio tablet", "hxinput-probe: watching"] {
        started(machine, line)?;
    }
    send_input(machine, &[axis("abs", "x", 16384), axis("abs", "y", 8192)])?;
    std::thread::sleep(MOVE_SETTLE);
    send_input(machine, &[button("left", true)])?;
    machine.expect("hxinput-probe: buttons 1 at 32768,16384", STEP_BUDGET)?;
    send_input(machine, &[button("left", false)])?;
    machine.expect("hxinput-probe: buttons 0 at 32768,16384", STEP_BUDGET)?;
    send_input(machine, &[button("wheel-down", true)])?;
    machine.expect("hxinput-probe: wheel -1", STEP_BUDGET)
}

fn ps2_pointer(machine: &mut Machine) -> Result<(), String> {
    for line in ["hxinput: ps/2 keyboard and mouse", "hxinput-probe: watching"] {
        started(machine, line)?;
    }
    send_input(machine, &[axis("rel", "x", 25), axis("rel", "y", 10)])?;
    send_input(machine, &[button("left", true)])?;
    machine.expect("hxinput-probe: buttons 1 at ", STEP_BUDGET)?;
    send_input(machine, &[button("left", false)])?;
    machine.expect("hxinput-probe: buttons 0 at ", STEP_BUDGET)?;
    send_input(machine, &[button("wheel-down", true)])?;
    machine.expect("hxinput-probe: wheel -1", STEP_BUDGET)
}

const USB_KEYBOARD: &str = "0627:0001 keyboard";
const USB_MOUSE: &str = "0627:0001 mouse";

fn usb(machine: &mut Machine, bus: UsbBus) -> Result<(), String> {
    for line in [bus.announced(), USB_KEYBOARD] {
        started(machine, line)?;
    }
    unplug(machine, "ukbd")?;
    plug(machine, "usb-kbd", "ukbd", USB_KEYBOARD)?;
    for code in ["i", "d", "ret"] {
        send_input(machine, &[key(code, true)])?;
        send_input(machine, &[key(code, false)])?;
    }
    machine.expect("uid=1001(live) gid=1001(live)", STEP_BUDGET)?;
    machine.expect(USER_PROMPT, STEP_BUDGET)?;
    unplug(machine, "ukbd")?;
    plug(machine, "usb-mouse", "umouse", USB_MOUSE)?;
    send_input(
        machine,
        &[axis("rel", "x", 10), axis("rel", "y", 5), button("left", true)],
    )?;
    machine.expect("hxinput-probe: buttons 1 at 10,5", STEP_BUDGET)?;
    let before_unplug = machine.log.len();
    unplug(machine, "umouse")?;
    let released = "hxinput-probe: buttons 0 at 0,0";
    match machine.log[before_unplug..].contains(released) {
        true => Ok(()),
        false => machine.expect(released, STEP_BUDGET),
    }
}

const ERASURE: &str = "\u{8} \u{8}";

fn held_backspace(machine: &mut Machine) -> Result<(), String> {
    const ERASED: &str = "echo xyzzy";
    machine.expect(PROMPT, STEP_BUDGET)?;
    let from = machine.log.len();
    type_text(machine, ERASED)?;
    machine.await_echo(from, ERASED)?;
    machine.hold_until("backspace", from, ERASURE, ERASED.len())?;
    machine.type_line("echo held")?;
    machine.expect("\nheld", STEP_BUDGET)
}

fn managed_accounts(machine: &mut Machine) -> Result<(), String> {
    let before_lock = [
        (
            "pw useradd olena -c 'Olena K' -G operator -m; pw usershow olena",
            "\nolena:*:1002:1002::0:0:Olena K:/home/olena:/bin/sh",
        ),
        ("ls -ld /home/olena", "drwx------"),
        ("su olena -c 'id; touch ~/note && echo made'", "\nmade"),
        (
            "su olena -c id",
            "uid=1002(olena) gid=1002(olena) groups=1002(olena),5(operator)",
        ),
        (
            "grep olena /etc/passwd",
            "\nolena:*:1002:1002:Olena K:/home/olena:/bin/sh",
        ),
        ("pw useradd olena", "pw: olena already exists"),
        ("pw useradd twin -u 1002", "pw: the ID 1002 is already used"),
        ("pw useradd 'a:b'", "is not a valid name"),
        ("pw useradd eve -c 'x:0:0'", "pw: the comment is not valid"),
        ("pw userdel root", "pw: root is needed by the system"),
        ("pw groupdel olena", "pw: it is the login group of olena"),
        (
            "pw groupadd crew -M olena,user; pw groupshow crew",
            "\ncrew:*:1003:olena,user",
        ),
        (
            "pw groupmod crew -d user -l team; pw groupshow team",
            "\nteam:*:1003:olena",
        ),
        ("pw lock user; grep -c '^user:[*]LOCKED[*]' /etc/master.passwd", "\n1"),
    ];
    let after_lock = [
        ("pw unlock user; grep -c '^user:[$]2b[$]' /etc/master.passwd", "\n1"),
        (
            "pw usermod olena -e 5; su user -c 'pw usershow -a'",
            "pw: must be run by root",
        ),
        ("pw usershow olena", "\nolena:*:1002:1002::0:5:Olena K"),
        (
            "pw userdel olena -r; pw usershow olena; ls /home",
            "pw: no such user or group",
        ),
        ("ls -d /home/olena", "No such file or directory"),
        (
            "pw groupdel team; grep -c -e olena -e team /etc/group /etc/passwd",
            ":0",
        ),
        ("who", "root "),
        ("last live", "live "),
        ("lastlogin", "live "),
    ];
    before_lock
        .iter()
        .try_for_each(|(line, answer)| machine.run(line, answer))?;
    machine.run("su live -c 'su user -c id'", PASSWORD_PROMPT)?;
    machine.type_secret(EXPIRED_PASSWORD)?;
    machine.expect("su: Sorry", STEP_BUDGET)?;
    after_lock
        .iter()
        .try_for_each(|(line, answer)| machine.run(line, answer))
}

fn accounts(machine: &mut Machine) -> Result<(), String> {
    machine.run("pw groupmod wheel -m user", "")?;
    machine.set_password(PROMPT, "passwd user", EXPIRED_PASSWORD)?;
    machine.run("grep -c '^user:[$]2b[$]' /etc/master.passwd", "\n1")?;
    machine.run("grep -c '^user:[*]:1000:' /etc/passwd", "\n1")?;
    machine.run("ls -l /etc/master.passwd", "-rw-------")?;
    machine.run(
        "echo permit persist user as live >> /etc/doas.conf; doas -C /etc/doas.conf id",
        "\npermit",
    )?;
    machine.run("su user -c id", "uid=1000(user) gid=1000(user)")?;
    managed_accounts(machine)?;
    machine.run(
        "sed -e 's/:0:0:HamixOS/:1:0:HamixOS/' -e 's/:0:0:Live/:0:1:Live/' /etc/master.passwd > /tmp/aged",
        "",
    )?;
    machine.run("cat /tmp/aged > /etc/master.passwd; rm /tmp/aged", "")?;
    machine.run("grep -c ':1:0:HamixOS' /etc/master.passwd", "\n1")?;
    machine.run("exit", LOGIN_PROMPT)?;
    machine.type_line("user")?;
    machine.answer_secret(PASSWORD_PROMPT, "wrong")?;
    machine.expect("Login incorrect", STEP_BUDGET)?;
    machine.answer(LOGIN_PROMPT, "user")?;
    machine.answer_secret(PASSWORD_PROMPT, EXPIRED_PASSWORD)?;
    machine.expect("Your password has expired.", STEP_BUDGET)?;
    machine.answer_secret("New Password:", EXPIRED_PASSWORD)?;
    machine.expect("must differ from the old one", STEP_BUDGET)?;
    machine.answer_secret("New Password:", USER_PASSWORD)?;
    machine.answer_secret("Retype New Password:", USER_PASSWORD)?;
    machine.expect(BANNER, STEP_BUDGET)?;
    machine.run_at(USER_PROMPT, "su live -c id", "the account or its password has expired")?;
    machine.run_at(USER_PROMPT, "exit", "exit")?;
    machine.log_in("user", Some(USER_PASSWORD))?;
    machine.run_at(USER_PROMPT, "id", "uid=1000(user) gid=1000(user)")?;
    machine.run_at(USER_PROMPT, "pwd", "\n/home/user")?;
    machine.run_at(USER_PROMPT, "cat /etc/master.passwd", "Permission denied")?;
    machine.run_at(USER_PROMPT, "su -c id", PASSWORD_PROMPT)?;
    machine.type_secret("wrong")?;
    machine.expect("su: Sorry", STEP_BUDGET)?;
    machine.run_at(USER_PROMPT, "su -c id", PASSWORD_PROMPT)?;
    machine.type_secret(ROOT_PASSWORD)?;
    machine.expect("uid=0(root) gid=0(wheel)", STEP_BUDGET)?;
    machine.run_at(USER_PROMPT, "doas -C /etc/doas.conf id", "\npermit")?;
    machine.run_at(USER_PROMPT, "doas -n id", "doas: Authentication required")?;
    machine.run_at(USER_PROMPT, "doas -u live id", "doas (user) password:")?;
    machine.type_secret(USER_PASSWORD)?;
    machine.expect("uid=1001(live) gid=1001(live)", STEP_BUDGET)?;
    machine.run_at(USER_PROMPT, "doas -n -u live id", "uid=1001(live) gid=1001(live)")?;
    machine.run_at(
        USER_PROMPT,
        "doas -L; doas -n -u live id",
        "doas: Authentication required",
    )?;
    machine.run_at(USER_PROMPT, "ls /var/run/doas", "Permission denied")?;
    machine.run_at(USER_PROMPT, "doas id", "doas (user) password:")?;
    machine.type_secret("wrong")?;
    machine.expect("doas: Authentication failed", STEP_BUDGET)?;
    machine.run_at(USER_PROMPT, "exit", "exit")?;
    machine.log_in("root", Some(ROOT_PASSWORD))
}
