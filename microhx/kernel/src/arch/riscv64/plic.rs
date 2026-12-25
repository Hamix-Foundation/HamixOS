use crate::boot::fdt::Fdt;
use crate::drivers::mmio::Mmio;
use crate::sync::Global;

const PRIORITY: usize = 0x0;
const ENABLE: usize = 0x2000;
const ENABLE_STRIDE: usize = 0x80;
const CONTEXT: usize = 0x20_0000;
const CONTEXT_STRIDE: usize = 0x1000;

struct Plic {
    base: Mmio,
    context: usize,
    sources: usize,
}

static PLIC: Global<Option<Plic>> = Global::new(None);

pub fn hart_intc(fdt: &Fdt, hart: usize) -> Option<u32> {
    let mut found = None;
    fdt.walk(|n, parents| {
        if n.name == "interrupt-controller"
            && n.depth == 3
            && parents.get(1) == Some(&"cpus")
            && let Some(cpu) = parents.get(2)
            && let Some(id) = cpu.strip_prefix("cpu@")
            && usize::from_str_radix(id, 16) == Ok(hart)
        {
            found = n.u32_prop("phandle");
        }
        found.is_none()
    });
    found
}

#[derive(Clone, Copy)]
pub struct Desc {
    pub pa: usize,
    pub size: usize,
    pub sources: usize,
    pub context: usize,
}

pub fn from_fdt(fdt: &Fdt, hart: usize) -> Option<Desc> {
    let node = fdt.find_compatible(&["riscv,plic0", "sifive,plic-1.0.0", "thead,c900-plic"])?;
    let (pa, size) = node.reg(0)?;
    let sources = node.u32_prop("riscv,ndev").unwrap_or(127) as usize + 1;
    let intc = hart_intc(fdt, hart);
    let context = node
        .prop("interrupts-extended")
        .and_then(|p| {
            (0..p.value.len() / 8)
                .find(|&i| p.u32(i * 2 + 1) == Some(9) && intc.is_none_or(|h| p.u32(i * 2) == Some(h)))
        })
        .unwrap_or(1);
    Some(Desc {
        pa,
        size,
        sources,
        context,
    })
}

pub fn init(desc: Desc) {
    let Desc {
        pa,
        size,
        sources,
        context,
    } = desc;
    let base = Mmio(crate::mem::kspace::map_device(pa, size));
    for s in 1..sources {
        base.write32(PRIORITY + 4 * s, 1);
    }
    for w in 0..sources.div_ceil(32) {
        base.write32(ENABLE + ENABLE_STRIDE * context + 4 * w, 0);
    }
    base.write32(CONTEXT + CONTEXT_STRIDE * context, 0);
    *PLIC.get() = Some(Plic { base, context, sources });
}

pub fn count() -> usize {
    PLIC.get().as_ref().map_or(0, |p| p.sources)
}

fn set_enable(irq: usize, on: bool) {
    if let Some(p) = PLIC.get().as_ref()
        && irq > 0
        && irq < p.sources
    {
        let off = ENABLE + ENABLE_STRIDE * p.context + 4 * (irq / 32);
        let v = p.base.read32(off);
        let bit = 1 << (irq % 32);
        p.base.write32(off, if on { v | bit } else { v & !bit });
    }
}

pub fn mask(irq: usize) {
    set_enable(irq, false);
}

pub fn unmask(irq: usize) {
    set_enable(irq, true);
}

pub fn claim() -> usize {
    PLIC.get()
        .as_ref()
        .map_or(0, |p| p.base.read32(CONTEXT + CONTEXT_STRIDE * p.context + 4) as usize)
}

pub fn complete(irq: usize) {
    if let Some(p) = PLIC.get().as_ref()
        && irq > 0
    {
        p.base.write32(CONTEXT + CONTEXT_STRIDE * p.context + 4, irq as u32);
    }
}
