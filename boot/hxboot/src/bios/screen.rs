use core::arch::asm;
use core::fmt::{self, Write};

use crate::global::Global;
use crate::key::{ATTR_SELECTED, InputKey, SCAN_DOWN, SCAN_END, SCAN_ESC, SCAN_HOME, SCAN_UP};
use crate::rm::{self, CARRY, Regs, ZERO};

const VGA: usize = 0xb8000;
const COLS: usize = 80;
const ROWS: usize = 25;
const COM1: u16 = 0x3f8;
const CRTC: u16 = 0x3d4;
const BDA_CURSOR: usize = 0x450;
const ESC: u8 = 0x1b;

struct State {
    col: usize,
    row: usize,
    attr: u8,
    serial: bool,
}

static STATE: Global<State> = Global::new(State {
    col: 0,
    row: 0,
    attr: 0x07,
    serial: false,
});

fn state() -> &'static mut State {
    STATE.get()
}

fn outb(port: u16, v: u8) {
    unsafe { asm!("out dx, al", in("dx") port, in("al") v, options(nostack, nomem)) };
}

fn inb(port: u16) -> u8 {
    let v: u8;
    unsafe { asm!("in al, dx", in("dx") port, out("al") v, options(nostack, nomem)) };
    v
}

pub fn init() {
    let st = state();
    outb(COM1 + 1, 0);
    outb(COM1 + 3, 0x80);
    outb(COM1, 1);
    outb(COM1 + 1, 0);
    outb(COM1 + 3, 0x03);
    outb(COM1 + 2, 0xc7);
    outb(COM1 + 4, 0x03);
    st.serial = inb(COM1 + 5) != 0xff;
    let cursor = unsafe { (BDA_CURSOR as *const [u8; 2]).read_volatile() };
    st.col = (cursor[0] as usize).min(COLS - 1);
    st.row = (cursor[1] as usize).min(ROWS - 1);
}

fn serial_put(b: u8) {
    if !state().serial {
        return;
    }
    for _ in 0..100_000 {
        if inb(COM1 + 5) & 0x20 != 0 {
            break;
        }
    }
    outb(COM1, b);
}

struct Serial;

impl Write for Serial {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        s.bytes().for_each(serial_put);
        Ok(())
    }
}

fn cell(row: usize, col: usize) -> *mut u16 {
    (VGA as *mut u16).wrapping_add(row * COLS + col)
}

fn scroll() {
    for i in 0..(ROWS - 1) * COLS {
        unsafe { cell(0, i).write_volatile(cell(1, i).read_volatile()) };
    }
    for c in 0..COLS {
        unsafe { cell(ROWS - 1, c).write_volatile(0x0720) };
    }
}

fn vga_put(b: u8) {
    let st = state();
    match b {
        b'\n' => {
            st.col = 0;
            st.row += 1;
        }
        b'\r' => st.col = 0,
        _ => {
            unsafe { cell(st.row, st.col).write_volatile(u16::from(st.attr) << 8 | u16::from(b)) };
            st.col += 1;
            if st.col == COLS {
                st.col = 0;
                st.row += 1;
            }
        }
    }
    if st.row == ROWS {
        scroll();
        st.row = ROWS - 1;
    }
}

fn move_hardware_cursor() {
    let st = state();
    let pos = (st.row * COLS + st.col) as u16;
    outb(CRTC, 0x0f);
    outb(CRTC + 1, pos as u8);
    outb(CRTC, 0x0e);
    outb(CRTC + 1, (pos >> 8) as u8);
}

pub fn write_str(s: &str) {
    for c in s.chars() {
        let b = if c.is_ascii() { c as u8 } else { b'?' };
        if b == b'\n' {
            serial_put(b'\r');
        }
        serial_put(b);
        vga_put(b);
    }
    move_hardware_cursor();
}

pub fn set_cursor(column: usize, row: usize) {
    let st = state();
    st.col = column.min(COLS - 1);
    st.row = row.min(ROWS - 1);
    move_hardware_cursor();
    let _ = write!(Serial, "\x1b[{};{}H", row + 1, column + 1);
}

pub fn set_attribute(attribute: usize) {
    state().attr = attribute as u8;
    let _ = Serial.write_str(if attribute == ATTR_SELECTED {
        "\x1b[7m"
    } else {
        "\x1b[0m"
    });
}

pub fn clear_screen() {
    for i in 0..ROWS * COLS {
        unsafe { cell(0, i).write_volatile(0x0720) };
    }
    let st = state();
    st.col = 0;
    st.row = 0;
    st.attr = 0x07;
    move_hardware_cursor();
    let _ = Serial.write_str("\x1b[0m\x1b[2J\x1b[H");
}

pub fn show_cursor(on: bool) {
    outb(CRTC, 0x0a);
    outb(CRTC + 1, if on { 0x0e } else { 0x20 });
    let _ = Serial.write_str(if on { "\x1b[?25h" } else { "\x1b[?25l" });
}

pub fn stall(microseconds: usize) {
    let mut r = Regs {
        eax: 0x8600,
        ecx: (microseconds >> 16) as u32,
        edx: (microseconds & 0xffff) as u32,
        ..Regs::default()
    };
    rm::int(0x15, &mut r);
    if r.eflags & CARRY != 0 {
        for _ in 0..microseconds {
            outb(0x80, 0);
        }
    }
}

fn key(scan: u16, ch: u16) -> InputKey {
    InputKey {
        scan_code: scan,
        unicode_char: ch,
    }
}

fn keyboard() -> Option<InputKey> {
    let mut r = Regs {
        eax: 0x0100,
        ..Regs::default()
    };
    rm::int(0x16, &mut r);
    if r.eflags & ZERO != 0 {
        return None;
    }
    let mut r = Regs::default();
    rm::int(0x16, &mut r);
    let (scan, ascii) = ((r.eax >> 8) as u8, r.eax as u8);
    Some(match (scan, ascii) {
        (0x48, 0 | 0xe0) => key(SCAN_UP, 0),
        (0x50, 0 | 0xe0) => key(SCAN_DOWN, 0),
        (0x47, 0 | 0xe0) => key(SCAN_HOME, 0),
        (0x4f, 0 | 0xe0) => key(SCAN_END, 0),
        (_, ESC) => key(SCAN_ESC, 0),
        (_, c) => key(0, u16::from(c)),
    })
}

fn serial_byte() -> Option<u8> {
    if !state().serial || inb(COM1 + 5) & 1 == 0 {
        return None;
    }
    Some(inb(COM1))
}

fn serial_byte_soon() -> Option<u8> {
    for _ in 0..20 {
        if let Some(b) = serial_byte() {
            return Some(b);
        }
        stall(1000);
    }
    None
}

fn serial_key() -> Option<InputKey> {
    let b = serial_byte()?;
    Some(match b {
        ESC => match serial_byte_soon() {
            Some(b'[') => match serial_byte_soon() {
                Some(b'A') => key(SCAN_UP, 0),
                Some(b'B') => key(SCAN_DOWN, 0),
                Some(b'H') => key(SCAN_HOME, 0),
                Some(b'F') => key(SCAN_END, 0),
                _ => key(0, 0),
            },
            _ => key(SCAN_ESC, 0),
        },
        0x7f => key(0, 0x08),
        b'\n' => key(0, 0x0d),
        c => key(0, u16::from(c)),
    })
}

pub fn read_key() -> Option<InputKey> {
    keyboard().or_else(serial_key)
}
