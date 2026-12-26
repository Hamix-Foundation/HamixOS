use core::fmt::{self, Write};

use crate::sync::{Global, Spin};

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum Level {
    Error = 1,
    Warn = 2,
    Info = 3,
    Debug = 4,
}

impl Level {
    fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "0" | "1" | "error" => Self::Error,
            "2" | "warn" => Self::Warn,
            "3" | "info" => Self::Info,
            "4" | "debug" => Self::Debug,
            _ => return None,
        })
    }
}

pub const RING_SIZE: usize = 16384;

struct Ring {
    buf: [u8; RING_SIZE],
    head: usize,
}

static RING: Global<Ring> = Global::new(Ring {
    buf: [0; RING_SIZE],
    head: 0,
});
static LEVEL: Global<Level> = Global::new(Level::Info);
static OUTPUT: Spin = Spin::new();

pub fn level() -> Level {
    *LEVEL.get()
}

pub fn set_level(l: Level) {
    *LEVEL.get() = l;
}

struct Sink {
    console: bool,
}

impl Write for Sink {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        let r = RING.get();
        for b in s.bytes() {
            r.buf[r.head % RING_SIZE] = b;
            r.head += 1;
            if self.console {
                crate::console::putc(b);
            }
        }
        if self.console {
            crate::boot_screen::write(s.as_bytes());
        }
        Ok(())
    }
}

pub fn write(level: Level, args: fmt::Arguments) {
    let taken = OUTPUT.take();
    let console = level <= self::level();
    let _ = Sink { console }.write_fmt(args);
    if console {
        crate::boot_screen::paint();
    }
    OUTPUT.give(taken);
}

fn harmless(byte: u8) -> u8 {
    match byte {
        b'\n' | b'\t' => byte,
        _ if byte.is_ascii_control() => b'?',
        _ => byte,
    }
}

pub fn write_untrusted(bytes: &[u8]) {
    const CHUNK: usize = 64;
    for chunk in bytes.chunks(CHUNK) {
        let mut filtered = [0; CHUNK];
        filtered
            .iter_mut()
            .zip(chunk)
            .for_each(|(to, &from)| *to = harmless(from));
        write_user(&filtered[..chunk.len()], true);
    }
}

pub fn write_user(bytes: &[u8], logged: bool) {
    let taken = OUTPUT.take();
    let r = RING.get();
    for &b in bytes {
        if logged {
            r.buf[r.head % RING_SIZE] = b;
            r.head += 1;
        }
        crate::console::putc(b);
    }
    crate::boot_screen::write(bytes);
    crate::boot_screen::paint();
    OUTPUT.give(taken);
}

pub fn attach_screen() {
    let taken = OUTPUT.take();
    crate::boot_screen::attach();
    OUTPUT.give(taken);
}

pub fn advance_screen(permille: u16) {
    let taken = OUTPUT.take();
    crate::boot_screen::advance(permille);
    OUTPUT.give(taken);
}

pub fn release_screen() {
    let taken = OUTPUT.take();
    crate::boot_screen::release();
    OUTPUT.give(taken);
}

pub fn head() -> usize {
    RING.get().head
}

pub fn read(pos: usize, out: &mut [u8]) -> (usize, usize) {
    let r = RING.get();
    let start = pos.clamp(r.head.saturating_sub(RING_SIZE), r.head);
    let n = (r.head - start).min(out.len());
    for (i, b) in out[..n].iter_mut().enumerate() {
        *b = r.buf[(start + i) % RING_SIZE];
    }
    (start, n)
}

pub fn configure(cmdline: &str) {
    for arg in cmdline.split_ascii_whitespace() {
        match arg.split_once('=') {
            Some(("loglevel", v)) => match Level::parse(v) {
                Some(l) => set_level(l),
                None => crate::kwarn!("cmdline: unknown log level '{v}'"),
            },
            Some(("console", v)) => {
                if !crate::console::select(v) {
                    crate::kwarn!("cmdline: unknown console '{v}'");
                }
            }
            None if arg == "quiet" => set_level(Level::Warn),
            None if arg == "debug" => set_level(Level::Debug),
            _ => {}
        }
    }
}

#[macro_export]
macro_rules! klog {
    ($level:expr, $($arg:tt)*) => ($crate::log::write($level, format_args!($($arg)*)));
}

#[macro_export]
macro_rules! kprint {
    ($($arg:tt)*) => ($crate::klog!($crate::log::Level::Info, $($arg)*));
}

#[macro_export]
macro_rules! kprintln {
    () => ($crate::kprint!("\n"));
    ($($arg:tt)*) => ($crate::kprint!("{}\n", format_args!($($arg)*)));
}

#[macro_export]
macro_rules! kerror {
    ($($arg:tt)*) => ($crate::klog!($crate::log::Level::Error, "{}\n", format_args!($($arg)*)));
}

#[macro_export]
macro_rules! kwarn {
    ($($arg:tt)*) => ($crate::klog!($crate::log::Level::Warn, "{}\n", format_args!($($arg)*)));
}

#[macro_export]
macro_rules! kdebug {
    ($($arg:tt)*) => ($crate::klog!($crate::log::Level::Debug, "{}\n", format_args!($($arg)*)));
}
