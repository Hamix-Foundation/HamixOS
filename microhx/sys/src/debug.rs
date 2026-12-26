use core::fmt::{self, Write};
use core::sync::atomic::{AtomicUsize, Ordering};

use microhx_abi::CPtr;
use microhx_abi::syscall::DEBUG_STRING_BYTES;

static OUTPUT: AtomicUsize = AtomicUsize::new(0);
static CONTROL: AtomicUsize = AtomicUsize::new(microhx_abi::bootinfo::SLOT_NULL);

pub fn set_control(control: CPtr) {
    CONTROL.store(control, Ordering::Release);
}

pub(crate) fn control() -> CPtr {
    CONTROL.load(Ordering::Acquire)
}

pub fn set_output(put: fn(u8)) {
    OUTPUT.store(put as usize, Ordering::Release);
}

struct Line {
    bytes: [u8; DEBUG_STRING_BYTES],
    len: usize,
}

impl Line {
    fn flush(&mut self) {
        if self.len != 0 {
            crate::debug_put_string(&self.bytes[..self.len]);
            self.len = 0;
        }
    }
}

impl Write for Line {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        for &b in s.as_bytes() {
            if self.len == self.bytes.len() {
                self.flush();
            }
            self.bytes[self.len] = b;
            self.len += 1;
        }
        Ok(())
    }
}

struct Chars(fn(u8));

impl Write for Chars {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        s.bytes().for_each(self.0);
        Ok(())
    }
}

pub fn print(args: fmt::Arguments) {
    match OUTPUT.load(Ordering::Acquire) {
        0 if cfg!(target_os = "hamixos") && crate::has_ipc_buffer() => {
            let mut line = Line {
                bytes: [0; DEBUG_STRING_BYTES],
                len: 0,
            };
            let _ = line.write_fmt(args);
            line.flush();
        }
        0 => {
            let _ = Chars(crate::debug_putchar).write_fmt(args);
        }
        f => {
            let put = unsafe { core::mem::transmute::<usize, fn(u8)>(f) };
            let _ = Chars(put).write_fmt(args);
        }
    }
}

#[macro_export]
macro_rules! print {
    ($($arg:tt)*) => ($crate::debug::print(format_args!($($arg)*)));
}

#[macro_export]
macro_rules! println {
    () => ($crate::print!("\n"));
    ($($arg:tt)*) => ($crate::print!("{}\n", format_args!($($arg)*)));
}
