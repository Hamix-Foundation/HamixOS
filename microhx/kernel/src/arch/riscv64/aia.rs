use core::arch::asm;

use crate::boot::fdt::{Fdt, Node};
use crate::drivers::mmio::Mmio;
use crate::sync::Global;

const DOMAINCFG: usize = 0x0000;
const SOURCECFG: usize = 0x0004;
const SETIENUM: usize = 0x1edc;
const CLRIENUM: usize = 0x1fdc;
const TARGET: usize = 0x3004;
const IDC: usize = 0x4000;
const IDC_STRIDE: usize = 32;
const IDELIVERY: usize = 0x00;
const ITHRESHOLD: usize = 0x08;
const CLAIMI: usize = 0x1c;
const DOMAINCFG_IE: u32 = 1 << 8;
const DOMAINCFG_DM: u32 = 1 << 2;
const SM_LEVEL_HIGH: u32 = 6;
const MAX_SOURCES: usize = 1024;
const MAX_IDS: usize = 2047;

const EIDELIVERY: usize = 0x70;
const EITHRESHOLD: usize = 0x72;
const EIE0: usize = 0xc0;

#[derive(Clone, Copy)]
pub enum Mode {
    Direct {
        idc: usize,
    },
    Msi {
        files: (usize, usize),
        file: usize,
        hart: usize,
        ids: usize,
    },
}

#[derive(Clone, Copy)]
pub struct Desc {
    pub pa: usize,
    pub size: usize,
    pub sources: usize,
    pub mode: Mode,
}

struct Aplic {
    base: Mmio,
    sources: usize,
    mode: Mode,
}

static APLIC: Global<Option<Aplic>> = Global::new(None);

fn imsic_write(reg: usize, v: usize) {
    unsafe {
        asm!("csrw 0x150, {r}", "csrw 0x151, {v}", r = in(reg) reg, v = in(reg) v, options(nostack));
    }
}

fn imsic_init(ids: usize) {
    imsic_write(EIDELIVERY, 0);
    imsic_write(EITHRESHOLD, 0);
    for w in 0..=ids / 64 {
        let first = w * 64;
        let bits = (0..64)
            .filter(|b| (1..=ids).contains(&(first + b)))
            .fold(0usize, |a, b| a | 1 << b);
        imsic_write(EIE0 + 2 * w, bits);
    }
    imsic_write(EIDELIVERY, 1);
}

pub fn init(desc: Desc) {
    let base = Mmio(crate::mem::kspace::map_device(desc.pa, desc.size));
    base.write32(DOMAINCFG, 0);
    for s in 1..desc.sources {
        base.write32(CLRIENUM, s as u32);
        base.write32(SOURCECFG + 4 * (s - 1), SM_LEVEL_HIGH);
        let target = match desc.mode {
            Mode::Direct { idc } => (idc << 18) | 1,
            Mode::Msi { hart, .. } => (hart << 18) | s,
        };
        base.write32(TARGET + 4 * (s - 1), target as u32);
    }
    let cfg = match desc.mode {
        Mode::Direct { idc } => {
            let idc = IDC + IDC_STRIDE * idc;
            base.write32(idc + ITHRESHOLD, 0);
            base.write32(idc + IDELIVERY, 1);
            DOMAINCFG_IE
        }
        Mode::Msi { files, ids, .. } => {
            crate::mem::kspace::map_device(files.0, files.1);
            imsic_init(ids);
            DOMAINCFG_IE | DOMAINCFG_DM
        }
    };
    base.write32(DOMAINCFG, cfg);
    *APLIC.get() = Some(Aplic {
        base,
        sources: desc.sources,
        mode: desc.mode,
    });
}

pub fn count() -> usize {
    match APLIC.get().as_ref() {
        Some(Aplic {
            mode: Mode::Msi { ids, .. },
            ..
        }) => ids + 1,
        Some(a) => a.sources,
        None => 0,
    }
}

pub fn is_msi(irq: usize) -> bool {
    APLIC
        .get()
        .as_ref()
        .is_some_and(|a| matches!(a.mode, Mode::Msi { .. }) && irq >= a.sources)
}

pub fn doorbell() -> Option<usize> {
    match APLIC.get().as_ref()?.mode {
        Mode::Msi { file, .. } => Some(file & !0xfff),
        Mode::Direct { .. } => None,
    }
}

pub fn msi(irq: usize) -> Result<(usize, usize), microhx_abi::Error> {
    match APLIC.get().as_ref() {
        Some(Aplic {
            sources,
            mode: Mode::Msi { file, ids, .. },
            ..
        }) => {
            if (*sources..=*ids).contains(&irq) {
                Ok((*file, irq))
            } else {
                Err(microhx_abi::Error::RangeError)
            }
        }
        _ => Err(microhx_abi::Error::IllegalOperation),
    }
}

fn set_enable(irq: usize, on: bool) {
    if let Some(a) = APLIC.get().as_ref()
        && irq > 0
        && irq < a.sources
    {
        a.base.write32(if on { SETIENUM } else { CLRIENUM }, irq as u32);
    }
}

pub fn mask(irq: usize) {
    set_enable(irq, false);
}

pub fn unmask(irq: usize) {
    set_enable(irq, true);
}

pub fn claim() -> usize {
    match APLIC.get().as_ref().map(|a| a.mode) {
        Some(Mode::Direct { idc }) => {
            let a = APLIC.get().as_ref().unwrap();
            (a.base.read32(IDC + IDC_STRIDE * idc + CLAIMI) >> 16) as usize
        }
        Some(Mode::Msi { .. }) => {
            let v: usize;
            unsafe { asm!("csrrw {}, 0x15c, zero", out(reg) v, options(nostack)) };
            v >> 16
        }
        None => 0,
    }
}

pub fn fit(mut d: Desc) -> Desc {
    if let Mode::Msi { ids, .. } = d.mode {
        d.sources = d.sources.min(ids + 1);
    }
    d
}

fn position(n: &Node, phandle: Option<u32>, cause: u32) -> Option<usize> {
    let p = n.prop("interrupts-extended")?;
    (0..p.value.len() / 8).find(|&i| p.u32(i * 2 + 1) == Some(cause) && phandle.is_none_or(|h| p.u32(i * 2) == Some(h)))
}

fn supervisor(n: &Node) -> bool {
    position(n, None, 9).is_some()
}

fn by_phandle<'a>(fdt: &Fdt<'a>, phandle: u32) -> Option<Node<'a>> {
    fdt.find(|n, _| n.u32_prop("phandle") == Some(phandle))
}

pub fn from_fdt(fdt: &Fdt, intc: Option<u32>) -> Option<Desc> {
    let mut found = None;
    fdt.walk(|n, _| {
        if found.is_none() && n.is_compatible(&["riscv,aplic"]) && n.is_enabled() {
            found = desc_from_node(fdt, n, intc);
        }
        found.is_none()
    });
    found
}

fn desc_from_node(fdt: &Fdt, n: &Node, intc: Option<u32>) -> Option<Desc> {
    let (pa, size) = n.reg(0)?;
    let sources = (n.u32_prop("riscv,num-sources")? as usize + 1).min(MAX_SOURCES);
    let mode = if let Some(parent) = n.u32_prop("msi-parent") {
        let imsic = by_phandle(fdt, parent)?;
        if !supervisor(&imsic) {
            return None;
        }
        let hart = position(&imsic, intc, 9)?;
        let guest_bits = imsic.u32_prop("riscv,guest-index-bits").unwrap_or(0) as usize;
        let files = imsic.reg(0)?;
        let file = files.0 + (hart << (12 + guest_bits));
        if file + 0x1000 > files.0 + files.1 {
            return None;
        }
        let ids = (imsic.u32_prop("riscv,num-ids")? as usize).min(MAX_IDS);
        Mode::Msi { files, file, hart, ids }
    } else if !supervisor(n) {
        return None;
    } else {
        Mode::Direct {
            idc: position(n, intc, 9)?,
        }
    };
    Some(fit(Desc {
        pa,
        size,
        sources,
        mode,
    }))
}
