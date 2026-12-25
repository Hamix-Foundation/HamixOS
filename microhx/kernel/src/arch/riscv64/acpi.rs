use crate::boot::BootParams;
use crate::boot::acpi::{Acpi, Entries, u16_at, u32_at, u64_at};

use super::{Intc, Platform, aia, plic};

const RINTC: u8 = 0x18;
const IMSIC: u8 = 0x19;
const APLIC: u8 = 0x1a;
const PLIC: u8 = 0x1b;
const RHCT_ISA: u16 = 0;
const RHCT_HART: u16 = 0xffff;
const MAX_NODES: usize = 1024;

fn isa_string(rhct: &[u8], off: usize) -> Option<&str> {
    if u16_at(rhct, off)? != RHCT_ISA {
        return None;
    }
    let len = u16_at(rhct, off + 6)? as usize;
    let s = rhct.get(off + 8..off + 8 + len)?;
    core::str::from_utf8(s).ok().map(|s| s.trim_end_matches('\0'))
}

pub fn isa_has(isa: &str, ext: &str) -> bool {
    let mut parts = isa.split('_');
    let base = parts.next().unwrap_or("");
    if let [letter] = ext.as_bytes() {
        return base
            .get(4..)
            .is_some_and(|l| l.bytes().any(|c| c.eq_ignore_ascii_case(letter)));
    }
    parts.any(|e| e.eq_ignore_ascii_case(ext))
}

fn rhct(t: &[u8]) -> (Option<u64>, bool, bool) {
    let timebase = u64_at(t, 40).filter(|&f| f != 0);
    let count = u32_at(t, 48).unwrap_or(0) as usize;
    let mut off = u32_at(t, 52).unwrap_or(0) as usize;
    let (mut harts, mut with, mut vector) = (0, 0, 0);
    for _ in 0..count.min(MAX_NODES) {
        let (Some(kind), Some(len)) = (u16_at(t, off), u16_at(t, off + 2)) else {
            break;
        };
        let len = len as usize;
        if len < 6 || off + len > t.len() {
            break;
        }
        if kind == RHCT_HART {
            harts += 1;
            let n = u16_at(t, off + 6).unwrap_or(0) as usize;
            let isas = || {
                (0..n)
                    .filter(move |i| 12 + 4 * i + 4 <= len)
                    .filter_map(move |i| u32_at(t, off + 12 + 4 * i))
                    .filter_map(|o| isa_string(t, o as usize))
            };
            if isas().any(|isa| isa_has(isa, "sstc")) {
                with += 1;
            }
            if isas().any(|isa| isa_has(isa, "v")) {
                vector += 1;
            }
        }
        off += len;
    }
    (timebase, harts > 0 && harts == with, harts > 0 && harts == vector)
}

struct Harts {
    intc: Option<u32>,
    file: Option<usize>,
    files: Option<(usize, usize)>,
}

fn harts(madt: &[u8], params: &mut BootParams) -> Harts {
    let mut h = Harts {
        intc: None,
        file: None,
        files: None,
    };
    for (kind, e) in Entries::new(madt, 44) {
        if kind != RINTC || e.len() < 24 {
            continue;
        }
        let (Some(flags), Some(hart), Some(intc)) = (u32_at(e, 4), u64_at(e, 8), u32_at(e, 20)) else {
            continue;
        };
        if flags & 1 == 0 {
            continue;
        }
        params.add_cpu(hart as usize);
        let file = u64_at(e, 24)
            .and_then(|a| usize::try_from(a).ok())
            .filter(|&a| a != 0)
            .zip(u32_at(e, 32).map(|s| (s as usize).max(0x1000)));
        if let Some((pa, size)) = file {
            h.files = Some(match h.files {
                Some((lo, hi)) => (lo.min(pa), hi.max(pa + size)),
                None => (pa, pa + size),
            });
        }
        if hart as usize == params.boot_cpu {
            h.intc = Some(intc);
            h.file = file.map(|f| f.0);
        }
    }
    h
}

fn aplic(madt: &[u8], h: &Harts) -> Option<aia::Desc> {
    let imsic = Entries::new(madt, 44).find(|&(k, e)| k == IMSIC && e.len() >= 16);
    let aplic_id = h.intc.map(|i| (i >> 24) as u8);
    let (_, e) = Entries::new(madt, 44)
        .filter(|&(k, e)| k == APLIC && e.len() >= 36)
        .find(|(_, e)| imsic.is_some() || aplic_id.is_none_or(|id| e[3] == id))?;
    let pa = usize::try_from(u64_at(e, 24)?).ok().filter(|&a| a != 0)?;
    let size = (u32_at(e, 32)? as usize).max(0x1000);
    let sources = u16_at(e, 18)? as usize + 1;
    let mode = match imsic {
        Some((_, m)) => {
            let file = h.file?;
            let (lo, hi) = h.files?;
            let guest_bits = m[12] as usize;
            aia::Mode::Msi {
                files: (lo, hi - lo),
                file,
                hart: (file - lo) >> (12 + guest_bits),
                ids: u16_at(m, 8)? as usize,
            }
        }
        None => aia::Mode::Direct {
            idc: h.intc.map_or(0, |i| (i & 0xffff) as usize),
        },
    };
    Some(aia::fit(aia::Desc {
        pa,
        size,
        sources,
        mode,
    }))
}

fn plic(madt: &[u8], h: &Harts) -> Option<plic::Desc> {
    let plic_id = h.intc.map(|i| (i >> 24) as u8);
    Entries::new(madt, 44)
        .filter(|&(kind, e)| kind == PLIC && e.len() >= 36)
        .find(|(_, e)| plic_id.is_none_or(|id| e[3] == id))
        .and_then(|(_, e)| {
            let pa = usize::try_from(u64_at(e, 24)?).ok().filter(|&a| a != 0)?;
            Some(plic::Desc {
                pa,
                size: (u32_at(e, 20)? as usize).max(0x1000),
                sources: u16_at(e, 12)? as usize + 1,
                context: h.intc.map_or(1, |i| (i & 0xffff) as usize),
            })
        })
}

fn madt(madt: &[u8], params: &mut BootParams) -> Option<Intc> {
    let h = harts(madt, params);
    aplic(madt, &h)
        .map(Intc::Aplic)
        .or_else(|| plic(madt, &h).map(Intc::Plic))
}

pub fn parse(params: &mut BootParams) -> Platform {
    let acpi = params
        .acpi_rsdp
        .and_then(Acpi::new)
        .expect("neither a device tree nor valid acpi tables");
    if let Some(uart) = acpi.find(b"SPCR").and_then(crate::drivers::uart::from_spcr) {
        crate::console::install(uart);
    }
    let intc = acpi.find(b"APIC").and_then(|t| madt(t, params));
    let (timebase, sstc, vector) = acpi.find(b"RHCT").map_or((None, false, false), rhct);
    crate::kprintln!(
        "acpi: {} harts, {}, timebase {} Hz{}",
        params.cpus().len(),
        match intc {
            Some(Intc::Plic(_)) => "plic",
            Some(Intc::Aplic(_)) => "aplic",
            None => "no interrupt controller",
        },
        timebase.unwrap_or(0),
        if sstc { ", sstc" } else { "" }
    );
    Platform {
        intc,
        timebase,
        sstc,
        vector,
    }
}
