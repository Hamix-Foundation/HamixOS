use std::io::Write;
use std::path::Path;
use std::process::{ChildStdin, Command};
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};

use crate::Arch;

pub const BANNER: &str = "waiting for the debugger";

struct Session<'a> {
    rx: &'a Receiver<Vec<u8>>,
    stdin: &'a mut ChildStdin,
    pending: Vec<u8>,
    console: String,
}

impl Session<'_> {
    fn send(&mut self, body: &str) -> Result<(), String> {
        let sum = body.bytes().fold(0u8, |a, b| a.wrapping_add(b));
        let packet = format!("${body}#{sum:02x}");
        self.stdin
            .write_all(packet.as_bytes())
            .and_then(|_| self.stdin.flush())
            .map_err(|e| format!("gdb stub: write: {e}"))
    }

    fn text(&mut self, bytes: &[u8]) {
        let t = String::from_utf8_lossy(bytes);
        print!("{t}");
        self.console.push_str(&t);
    }

    fn take_packet(&mut self) -> Option<String> {
        let start = self.pending.iter().position(|&c| c == b'$')?;
        let end = start + self.pending[start..].iter().position(|&c| c == b'#')?;
        if self.pending.len() < end + 3 {
            return None;
        }
        let before: Vec<u8> = self.pending[..start].iter().copied().filter(|&c| c != b'+').collect();
        self.text(&before);
        let body = String::from_utf8_lossy(&self.pending[start + 1..end]).into_owned();
        self.pending.drain(..end + 3);
        Some(body)
    }

    fn packet(&mut self) -> Result<String, String> {
        let deadline = Instant::now() + Duration::from_secs(60);
        loop {
            while let Some(body) = self.take_packet() {
                match body.strip_prefix('O').filter(|h| !h.is_empty()).map(decode) {
                    Some(Ok(bytes)) => self.text(&bytes),
                    _ => return Ok(body),
                }
            }
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Err("gdb stub: no reply".into());
            }
            match self.rx.recv_timeout(left) {
                Ok(chunk) => self.pending.extend_from_slice(&chunk),
                Err(_) => return Err("gdb stub: the guest went away".into()),
            }
        }
    }

    fn ask(&mut self, body: &str) -> Result<String, String> {
        self.send(body)?;
        self.packet()
    }

    fn expect(&mut self, body: &str, want: &str) -> Result<(), String> {
        let got = self.ask(body)?;
        if got == want {
            Ok(())
        } else {
            Err(format!("gdb stub: `{body}` answered `{got}`, expected `{want}`"))
        }
    }

    fn pc(&mut self, arch: Arch) -> Result<u64, String> {
        let regs = decode(&self.ask("g")?)?;
        let at = match arch {
            Arch::X86_64 => 16 * 8,
            Arch::Aarch64 | Arch::Riscv64 => 32 * 8,
        };
        let bytes: [u8; 8] = regs
            .get(at..at + 8)
            .and_then(|b| b.try_into().ok())
            .ok_or("gdb stub: short register packet")?;
        Ok(u64::from_le_bytes(bytes))
    }

    fn memory(&mut self, addr: u64, len: usize) -> Result<Vec<u8>, String> {
        let reply = self.ask(&format!("m{addr:x},{len:x}"))?;
        decode(&reply).map_err(|_| format!("gdb stub: reading {addr:#x}: `{reply}`"))
    }
}

fn decode(hex: &str) -> Result<Vec<u8>, String> {
    if !hex.len().is_multiple_of(2) {
        return Err(format!("gdb stub: odd hex `{hex}`"));
    }
    (0..hex.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).map_err(|_| format!("gdb stub: bad hex `{hex}`")))
        .collect()
}

fn symbol(elf: &Path, needle: &str) -> Result<u64, String> {
    let out = Command::new("llvm-nm")
        .arg("--defined-only")
        .arg(elf)
        .output()
        .map_err(|e| format!("llvm-nm: {e}"))?;
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .find(|l| {
            l.split_whitespace()
                .nth(2)
                .is_some_and(|n| n == needle || n.contains(needle))
        })
        .and_then(|l| u64::from_str_radix(l.split_whitespace().next()?, 16).ok())
        .ok_or_else(|| format!("llvm-nm: no symbol {needle} in {}", elf.display()))
}

fn break_insn(arch: Arch, compressed: bool) -> &'static [u8] {
    match arch {
        Arch::X86_64 => &[0xcc],
        Arch::Aarch64 => &[0x00, 0x00, 0x20, 0xd4],
        Arch::Riscv64 if compressed => &[0x02, 0x90],
        Arch::Riscv64 => &[0x73, 0x00, 0x10, 0x00],
    }
}

fn script(s: &mut Session, arch: Arch, elf: &Path) -> Result<(), String> {
    s.send("QStartNoAckMode")?;
    let ok = s.packet()?;
    if ok != "OK" {
        return Err(format!("gdb stub: QStartNoAckMode answered `{ok}`"));
    }
    s.stdin.write_all(b"+").map_err(|e| e.to_string())?;
    s.expect("?", "S05")?;
    s.expect("qAttached", "1")?;
    let offsets = s.ask("qOffsets")?;
    let slide = offsets
        .strip_prefix("Text=")
        .and_then(|t| t.split(';').next())
        .and_then(|t| u64::from_str_radix(t, 16).ok())
        .ok_or_else(|| format!("gdb stub: qOffsets answered `{offsets}`"))?;
    let start = symbol(elf, "__kernel_start")? + slide;
    let end = symbol(elf, "__kernel_end")? + slide;
    let pc = s.pc(arch)?;
    if !(start..end).contains(&pc) {
        return Err(format!(
            "gdb stub: stopped at {pc:#x}, outside the kernel {start:#x}..{end:#x}"
        ));
    }
    let at = if arch == Arch::X86_64 { pc - 1 } else { pc };
    let insn = break_insn(arch, false);
    if s.memory(at, insn.len())? != insn {
        return Err(format!("gdb stub: no breakpoint instruction at {at:#x}"));
    }
    s.expect("m0,8", "E14")?;
    let target = symbol(elf, "10rootserver6create")? + slide;
    let compressed = arch == Arch::Riscv64 && s.memory(target, 2)?[0] & 3 != 3;
    let insn = break_insn(arch, compressed);
    let original = s.memory(target, insn.len())?;
    s.expect(&format!("Z0,{target:x},{:x}", insn.len()), "OK")?;
    if s.memory(target, insn.len())? != insn {
        return Err("gdb stub: Z0 did not write the breakpoint".into());
    }
    s.expect("c", "S05")?;
    let hit = s.pc(arch)?;
    if hit != target {
        return Err(format!("gdb stub: stopped at {hit:#x}, breakpoint at {target:#x}"));
    }
    s.expect(&format!("z0,{target:x},{:x}", insn.len()), "OK")?;
    if s.memory(target, insn.len())? != original {
        return Err("gdb stub: z0 did not restore the code".into());
    }
    if arch == Arch::Riscv64 {
        s.expect("s", "E01")?;
    } else {
        s.expect("s", "S05")?;
        let stepped = s.pc(arch)?;
        if stepped == target || !(start..end).contains(&stepped) {
            return Err(format!("gdb stub: single step went from {target:#x} to {stepped:#x}"));
        }
    }
    s.expect("D", "OK")?;
    println!("\ngdb stub: stopped at boot, breakpoint at {target:#x} hit and removed, detached");
    Ok(())
}

pub fn session(rx: &Receiver<Vec<u8>>, stdin: &mut ChildStdin, arch: Arch, elf: &Path) -> Result<String, String> {
    let mut s = Session {
        rx,
        stdin,
        pending: Vec::new(),
        console: String::new(),
    };
    script(&mut s, arch, elf)?;
    let rest = std::mem::take(&mut s.pending);
    s.text(&rest);
    Ok(s.console)
}
