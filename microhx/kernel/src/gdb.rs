use core::sync::atomic::{AtomicBool, Ordering};

use crate::arch::gdb as hw;
use crate::mem::paging;
use crate::sync::Global;

const PACKET: usize = 4096;
const MAX_BREAKPOINTS: usize = 32;
const LINE: usize = 256;

#[derive(Clone, Copy)]
struct Breakpoint {
    addr: usize,
    len: usize,
    saved: [u8; 4],
}

struct Stub {
    enabled: bool,
    wait: bool,
    attached: bool,
    noack: bool,
    inside: bool,
    panicked: bool,
    breakpoints: [Option<Breakpoint>; MAX_BREAKPOINTS],
    input: [u8; PACKET],
    output: [u8; PACKET],
    out: usize,
    line: [u8; LINE],
    line_len: usize,
}

static STUB: Global<Stub> = Global::new(Stub {
    enabled: false,
    wait: false,
    attached: false,
    noack: false,
    inside: false,
    panicked: false,
    breakpoints: [None; MAX_BREAKPOINTS],
    input: [0; PACKET],
    output: [0; PACKET],
    out: 0,
    line: [0; LINE],
    line_len: 0,
});
static LOCK: AtomicBool = AtomicBool::new(false);

pub fn configure(cmdline: &str) {
    let s = STUB.get();
    for arg in cmdline.split_ascii_whitespace() {
        match arg {
            "gdb" => (s.enabled, s.wait) = (true, true),
            "gdb=nowait" => (s.enabled, s.wait) = (true, false),
            "gdb=off" => (s.enabled, s.wait) = (false, false),
            _ => {}
        }
    }
}

pub fn enabled() -> bool {
    STUB.get().enabled
}

pub fn boot() {
    let s = STUB.get();
    if !s.enabled {
        return;
    }
    crate::kprintln!(
        "gdb: stub on the console, {}",
        if s.wait {
            "waiting for the debugger"
        } else {
            "stops on panic and breakpoints"
        }
    );
    if s.wait {
        hw::breakpoint();
    }
}

pub fn panicked() {
    let s = STUB.get();
    if s.enabled && !s.inside {
        s.panicked = true;
        hw::breakpoint();
    }
}

pub fn console(c: u8) -> bool {
    let s = STUB.get();
    if !s.enabled || !s.attached {
        return false;
    }
    if s.inside {
        return true;
    }
    s.line[s.line_len] = c;
    s.line_len += 1;
    if c == b'\n' || s.line_len == LINE {
        flush_line(s);
    }
    true
}

fn flush_line(s: &mut Stub) {
    if s.line_len == 0 {
        return;
    }
    begin(s);
    put(s, b'O');
    for i in 0..s.line_len {
        put_hex(s, s.line[i]);
    }
    s.line_len = 0;
    send(s);
}

fn raw_getc() -> u8 {
    loop {
        if let Some(c) = crate::console::getc() {
            return c;
        }
        core::hint::spin_loop();
    }
}

fn hex_digit(v: u8) -> u8 {
    b"0123456789abcdef"[(v & 0xf) as usize]
}

fn unhex(c: u8) -> Option<u8> {
    match c {
        b'0'..=b'9' => Some(c - b'0'),
        b'a'..=b'f' => Some(c - b'a' + 10),
        b'A'..=b'F' => Some(c - b'A' + 10),
        _ => None,
    }
}

fn begin(s: &mut Stub) {
    s.out = 0;
}

fn put(s: &mut Stub, c: u8) {
    if s.out < PACKET {
        s.output[s.out] = c;
        s.out += 1;
    }
}

fn put_str(s: &mut Stub, text: &[u8]) {
    text.iter().for_each(|&c| put(s, c));
}

fn put_hex(s: &mut Stub, b: u8) {
    put(s, hex_digit(b >> 4));
    put(s, hex_digit(b));
}

fn put_number(s: &mut Stub, v: usize) {
    let digits = (usize::BITS - v.leading_zeros()).div_ceil(4).max(1);
    for i in (0..digits).rev() {
        put(s, hex_digit((v >> (4 * i)) as u8));
    }
}

fn send(s: &mut Stub) {
    loop {
        let sum = s.output[..s.out].iter().fold(0u8, |a, &c| a.wrapping_add(c));
        crate::console::raw_putc(b'$');
        s.output[..s.out].iter().for_each(|&c| crate::console::raw_putc(c));
        crate::console::raw_putc(b'#');
        crate::console::raw_putc(hex_digit(sum >> 4));
        crate::console::raw_putc(hex_digit(sum));
        if s.noack {
            return;
        }
        loop {
            match raw_getc() {
                b'+' => return,
                b'-' => break,
                _ => {}
            }
        }
    }
}

fn reply(s: &mut Stub, text: &[u8]) {
    begin(s);
    put_str(s, text);
    send(s);
}

fn receive(s: &mut Stub) -> usize {
    loop {
        while raw_getc() != b'$' {}
        let mut len = 0;
        let mut sum = 0u8;
        let complete = loop {
            let c = raw_getc();
            if c == b'#' {
                break true;
            }
            if c == b'$' || len == PACKET {
                break false;
            }
            s.input[len] = c;
            sum = sum.wrapping_add(c);
            len += 1;
        };
        if !complete {
            continue;
        }
        let hi = unhex(raw_getc());
        let lo = unhex(raw_getc());
        let ok = matches!((hi, lo), (Some(h), Some(l)) if h << 4 | l == sum);
        if !s.noack {
            crate::console::raw_putc(if ok { b'+' } else { b'-' });
        }
        if ok {
            s.attached = true;
            return len;
        }
    }
}

fn parse_number(text: &[u8]) -> Option<(usize, &[u8])> {
    let digits = text.iter().take_while(|&&c| unhex(c).is_some()).count();
    if digits == 0 || digits > 16 {
        return None;
    }
    let v = text[..digits]
        .iter()
        .fold(0usize, |a, &c| a << 4 | unhex(c).unwrap() as usize);
    Some((v, &text[digits..]))
}

fn translate(va: usize) -> Option<*mut u8> {
    let root = crate::mem::kspace::root();
    let (level, entry) = paging::walk(root, va)?;
    let size = paging::level_size(level);
    let pa = (crate::arch::mmu::entry_pa(entry) & !(size - 1)) + (va & (size - 1));
    let alias = crate::mem::phys_to_virt(pa);
    paging::walk(root, alias).map(|_| alias as *mut u8)
}

fn read_memory(addr: usize, out: &mut [u8]) -> bool {
    for (i, b) in out.iter_mut().enumerate() {
        match addr.checked_add(i).and_then(translate) {
            Some(p) => *b = unsafe { p.read_volatile() },
            None => return false,
        }
    }
    true
}

fn write_memory(addr: usize, data: &[u8]) -> bool {
    if (0..data.len()).any(|i| addr.checked_add(i).and_then(translate).is_none()) {
        return false;
    }
    for (i, &b) in data.iter().enumerate() {
        let p = translate(addr + i).unwrap();
        unsafe { p.write_volatile(b) };
    }
    crate::arch::publish_code(addr, data.len());
    true
}

fn put_registers(s: &mut Stub, f: &hw::Frame) {
    let mut n = 0;
    while let Some((v, size)) = hw::reg(f, n) {
        v.to_le_bytes()[..size].iter().for_each(|&b| put_hex(s, b));
        n += 1;
    }
}

fn decode_bytes(text: &[u8], out: &mut [u8]) -> Option<usize> {
    if !text.len().is_multiple_of(2) || text.len() / 2 > out.len() {
        return None;
    }
    for (i, pair) in text.chunks(2).enumerate() {
        out[i] = unhex(pair[0])? << 4 | unhex(pair[1])?;
    }
    Some(text.len() / 2)
}

fn write_registers(f: &mut hw::Frame, text: &[u8]) -> bool {
    let mut bytes = [0u8; 8];
    let mut pos = 0;
    let mut n = 0;
    while let Some((_, size)) = hw::reg(f, n) {
        if pos + 2 * size > text.len() {
            break;
        }
        if decode_bytes(&text[pos..pos + 2 * size], &mut bytes[..size]).is_none() {
            return false;
        }
        let mut word = [0u8; 8];
        word[..size].copy_from_slice(&bytes[..size]);
        hw::set_reg(f, n, u64::from_le_bytes(word));
        pos += 2 * size;
        n += 1;
    }
    true
}

fn insert(s: &mut Stub, addr: usize, kind: usize) -> bool {
    if s.breakpoints.iter().flatten().any(|b| b.addr == addr) {
        return true;
    }
    let Some(insn) = hw::break_insn(kind) else {
        return false;
    };
    let Some(slot) = s.breakpoints.iter_mut().find(|b| b.is_none()) else {
        return false;
    };
    let mut saved = [0u8; 4];
    if !read_memory(addr, &mut saved[..insn.len()]) || !write_memory(addr, insn) {
        return false;
    }
    *slot = Some(Breakpoint {
        addr,
        len: insn.len(),
        saved,
    });
    true
}

fn remove(s: &mut Stub, addr: usize) -> bool {
    let Some(slot) = s.breakpoints.iter_mut().find(|b| b.is_some_and(|b| b.addr == addr)) else {
        return false;
    };
    let b = slot.take().unwrap();
    write_memory(b.addr, &b.saved[..b.len])
}

fn remove_all(s: &mut Stub) {
    for i in 0..MAX_BREAKPOINTS {
        if let Some(b) = s.breakpoints[i] {
            remove(s, b.addr);
        }
    }
}

fn stop_reply(s: &mut Stub) {
    begin(s);
    put(s, b'S');
    put_hex(s, if s.panicked { 6 } else { 5 });
    send(s);
}

fn offsets(s: &mut Stub) {
    let slide = crate::kaslr::slide();
    begin(s);
    put_str(s, b"Text=");
    put_number(s, slide);
    put_str(s, b";Data=");
    put_number(s, slide);
    put_str(s, b";Bss=");
    put_number(s, slide);
    send(s);
}

enum Resume {
    Continue,
    Step,
    Detach,
}

fn serve(s: &mut Stub, f: &mut hw::Frame) -> Resume {
    let mut buf = [0u8; PACKET / 2];
    loop {
        let len = receive(s);
        let mut packet = [0u8; PACKET];
        packet[..len].copy_from_slice(&s.input[..len]);
        let p = &packet[..len];
        let Some((&cmd, rest)) = p.split_first() else {
            reply(s, b"");
            continue;
        };
        match cmd {
            b'?' => stop_reply(s),
            b'g' => {
                begin(s);
                put_registers(s, f);
                send(s);
            }
            b'G' => reply(s, if write_registers(f, rest) { b"OK" } else { b"E01" }),
            b'p' => match parse_number(rest).and_then(|(n, _)| hw::reg(f, n)) {
                Some((v, size)) => {
                    begin(s);
                    v.to_le_bytes()[..size].iter().for_each(|&b| put_hex(s, b));
                    send(s);
                }
                None => reply(s, b"E01"),
            },
            b'P' => {
                let ok = parse_number(rest)
                    .filter(|(_, tail)| tail.first() == Some(&b'='))
                    .and_then(|(n, tail)| {
                        let (_, size) = hw::reg(f, n)?;
                        let mut word = [0u8; 8];
                        decode_bytes(&tail[1..], &mut word[..size])?;
                        hw::set_reg(f, n, u64::from_le_bytes(word)).then_some(())
                    });
                reply(s, if ok.is_some() { b"OK" } else { b"E01" });
            }
            b'm' => {
                let range = parse_number(rest)
                    .filter(|(_, t)| t.first() == Some(&b','))
                    .and_then(|(a, t)| parse_number(&t[1..]).map(|(n, _)| (a, n)));
                match range {
                    Some((addr, n)) if n <= buf.len() && read_memory(addr, &mut buf[..n]) => {
                        begin(s);
                        (0..n).for_each(|i| put_hex(s, buf[i]));
                        send(s);
                    }
                    _ => reply(s, b"E14"),
                }
            }
            b'M' => {
                let ok = parse_number(rest)
                    .filter(|(_, t)| t.first() == Some(&b','))
                    .and_then(|(a, t)| {
                        let (n, t) = parse_number(&t[1..])?;
                        (t.first() == Some(&b':')).then_some((a, n, &t[1..]))
                    })
                    .and_then(|(a, n, data)| {
                        (decode_bytes(data, &mut buf)? == n && write_memory(a, &buf[..n])).then_some(())
                    });
                reply(s, if ok.is_some() { b"OK" } else { b"E14" });
            }
            b'Z' | b'z' => {
                let target = rest
                    .strip_prefix(b"0,")
                    .and_then(parse_number)
                    .filter(|(_, t)| t.first() == Some(&b','))
                    .and_then(|(a, t)| parse_number(&t[1..]).map(|(k, _)| (a, k)));
                match target {
                    Some((addr, kind)) => {
                        let ok = if cmd == b'Z' {
                            insert(s, addr, kind)
                        } else {
                            remove(s, addr)
                        };
                        reply(s, if ok { b"OK" } else { b"E01" });
                    }
                    None => reply(s, b""),
                }
            }
            b'c' | b's' => {
                if let Some((addr, _)) = parse_number(rest) {
                    hw::set_pc(f, addr);
                }
                if cmd == b'c' {
                    return Resume::Continue;
                }
                if hw::set_step(f, true) {
                    return Resume::Step;
                }
                reply(s, b"E01");
            }
            b'D' => {
                reply(s, b"OK");
                return Resume::Detach;
            }
            b'k' => crate::arch::shutdown(),
            b'H' | b'T' => reply(s, b"OK"),
            b'q' if rest.starts_with(b"Supported") => reply(s, b"PacketSize=1000;QStartNoAckMode+"),
            b'q' if rest == b"Attached" => reply(s, b"1"),
            b'q' if rest == b"Offsets" => offsets(s),
            b'q' if rest == b"C" => reply(s, b"QC1"),
            b'q' if rest == b"fThreadInfo" => reply(s, b"m1"),
            b'q' if rest == b"sThreadInfo" => reply(s, b"l"),
            b'Q' if rest == b"StartNoAckMode" => {
                reply(s, b"OK");
                s.noack = true;
            }
            _ => reply(s, b""),
        }
    }
}

pub fn trap(f: &mut hw::Frame, step: bool) -> bool {
    let s = STUB.get();
    if !s.enabled || s.inside {
        return false;
    }
    while LOCK
        .compare_exchange(false, true, Ordering::Acquire, Ordering::Relaxed)
        .is_err()
    {
        core::hint::spin_loop();
    }
    if s.attached {
        flush_line(s);
    }
    s.inside = true;
    hw::set_step(f, false);
    let mut skip = 0;
    if !step {
        let at = hw::pc(f) - hw::PC_AFTER_BREAK;
        if s.breakpoints.iter().flatten().any(|b| b.addr == at) {
            hw::set_pc(f, at);
        } else {
            skip = hw::insn_len(f);
        }
    }
    let stopped_at = hw::pc(f);
    if s.attached {
        stop_reply(s);
    }
    let resume = serve(s, f);
    if skip != 0 && hw::pc(f) == stopped_at {
        hw::set_pc(f, stopped_at + skip);
    }
    if let Resume::Detach = resume {
        remove_all(s);
        s.attached = false;
        s.noack = false;
    }
    s.inside = false;
    LOCK.store(false, Ordering::Release);
    true
}
