use core::arch::asm;

use crate::boot::fdt::Fdt;
use crate::drivers::mmio::Mmio;
use crate::mem::kspace::map_device;
use crate::smp::MAX_CPUS;
use crate::sync::Global;

const GICD_CTLR: usize = 0x000;
const GICD_TYPER: usize = 0x004;
const GICD_IGROUPR: usize = 0x080;
const GICD_ISENABLER: usize = 0x100;
const GICD_ICENABLER: usize = 0x180;
const GICD_IPRIORITYR: usize = 0x400;
const GICD_ITARGETSR: usize = 0x800;
const GICD_SGIR: usize = 0xf00;
const GICD_IROUTER: usize = 0x6000;

const GICC_CTLR: usize = 0x00;
const GICC_PMR: usize = 0x04;
const GICC_IAR: usize = 0x0c;
const GICC_EOIR: usize = 0x10;

const GICR_WAKER: usize = 0x14;
const GICR_TYPER: usize = 0x08;
const GICR_SGI: usize = 0x10000;
const GICR_STRIDE: usize = 0x20000;

pub const SPURIOUS: usize = 1023;
const LINE_MASK: u32 = 0x3ff;
const SOFTWARE_LINES: usize = 16;

#[derive(Clone, Copy)]
enum Gic {
    None,
    V2 {
        dist: Mmio,
        cpu: Mmio,
    },
    V3 {
        dist: Mmio,
        redist: Mmio,
        redist_pa: usize,
        size: usize,
    },
}

static GIC: Global<Gic> = Global::new(Gic::None);
static LINES: Global<usize> = Global::new(0);
static TARGET: Global<[usize; MAX_CPUS]> = Global::new([0; MAX_CPUS]);
static ACKNOWLEDGED: Global<[u32; MAX_CPUS]> = Global::new([0; MAX_CPUS]);

#[derive(Clone, Copy, Debug)]
pub enum Desc {
    V2 {
        dist: usize,
        cpu: usize,
    },
    V3 {
        dist: usize,
        redist: usize,
        size: usize,
        its: Option<usize>,
    },
}

const V2_DIST_SIZE: usize = 0x1000;
const V2_CPU_SIZE: usize = 0x2000;
const V3_DIST_SIZE: usize = 0x10000;

pub fn from_fdt(fdt: &Fdt) -> Option<Desc> {
    const V2: &[&str] = &[
        "arm,cortex-a15-gic",
        "arm,gic-400",
        "arm,cortex-a9-gic",
        "arm,cortex-a7-gic",
    ];
    const V3: &[&str] = &["arm,gic-v3"];
    if let Some(n) = fdt.find_compatible(V3) {
        let (dist, _) = n.reg(0)?;
        let (redist, size) = n.reg(1)?;
        let its = fdt
            .find_compatible(&["arm,gic-v3-its"])
            .and_then(|n| n.reg(0))
            .map(|r| r.0);
        return Some(Desc::V3 {
            dist,
            redist,
            size,
            its,
        });
    }
    let n = fdt.find_compatible(V2)?;
    Some(Desc::V2 {
        dist: n.reg(0)?.0,
        cpu: n.reg(1)?.0,
    })
}

pub fn from_madt(madt: &[u8]) -> Option<Desc> {
    use crate::boot::acpi::{Entries, u32_at, u64_at};
    let mut dist = None;
    let mut version = 0u8;
    let mut cpu_if = None;
    let mut redist = None;
    let mut gicc_redist: Option<usize> = None;
    let mut cpus = 0usize;
    let mut its = None;
    for (kind, e) in Entries::new(madt, 44) {
        match kind {
            0x0b if e.len() >= 76 => {
                if u32_at(e, 12)? & 1 == 0 {
                    continue;
                }
                cpus += 1;
                cpu_if = cpu_if.or(Some(u64_at(e, 32)? as usize));
                let r = u64_at(e, 60)? as usize;
                if r != 0 {
                    gicc_redist = Some(gicc_redist.map_or(r, |g| g.min(r)));
                }
            }
            0x0c if e.len() >= 24 => {
                dist = Some(u64_at(e, 8)? as usize);
                version = e[20];
            }
            0x0e if e.len() >= 16 && redist.is_none() => {
                redist = Some((u64_at(e, 4)? as usize, u32_at(e, 12)? as usize));
            }
            0x0f if e.len() >= 16 && its.is_none() => its = Some(u64_at(e, 8)? as usize),
            _ => {}
        }
    }
    let dist = dist?;
    let v3 = version >= 3 || (version == 0 && (redist.is_some() || gicc_redist.is_some()));
    if v3 {
        let (redist, size) = redist.or(gicc_redist.map(|r| (r, cpus * 2 * GICR_STRIDE)))?;
        return Some(Desc::V3 {
            dist,
            redist,
            size,
            its,
        });
    }
    Some(Desc::V2 { dist, cpu: cpu_if? })
}

pub fn init(desc: Desc) -> &'static str {
    match desc {
        Desc::V3 {
            dist,
            redist,
            size,
            its,
        } => {
            let size = size.clamp(GICR_STRIDE, MAX_CPUS * 2 * GICR_STRIDE);
            let redist_pa = redist;
            let dist = Mmio(map_device(dist, V3_DIST_SIZE));
            let redist = Mmio(map_device(redist, size));
            *GIC.get() = Gic::V3 {
                dist,
                redist,
                redist_pa,
                size,
            };
            init_v3(dist);
            init_cpu();
            let own = Mmio(REDIST.get()[crate::smp::cpu_id()]);
            match its.and_then(|pa| super::its::init(pa, own, dist.read32(GICD_TYPER))) {
                Some(_) => "GICv3 with ITS",
                None => "GICv3",
            }
        }
        Desc::V2 { dist, cpu } => {
            let dist = Mmio(map_device(dist, V2_DIST_SIZE));
            let cpu = Mmio(map_device(cpu, V2_CPU_SIZE));
            *GIC.get() = Gic::V2 { dist, cpu };
            init_v2(dist);
            init_cpu();
            "GICv2"
        }
    }
}

fn line_count(dist: Mmio) -> usize {
    let n = ((dist.read32(GICD_TYPER) & 0x1f) as usize + 1) * 32;
    *LINES.get() = n.min(1020);
    *LINES.get()
}

fn init_v2(dist: Mmio) {
    dist.write32(GICD_CTLR, 0);
    let n = line_count(dist);
    for i in (32..n).step_by(32) {
        dist.write32(GICD_ICENABLER + i / 8, u32::MAX);
    }
    for i in (32..n).step_by(4) {
        dist.write32(GICD_IPRIORITYR + i, 0xa0a0_a0a0);
    }
    let own = dist.read32(GICD_ITARGETSR) & 0xff;
    for i in (32..n).step_by(4) {
        dist.write32(GICD_ITARGETSR + i, own * 0x0101_0101);
    }
    dist.write32(GICD_CTLR, 1);
}

fn wait_rwp(dist: Mmio) {
    while dist.read32(GICD_CTLR) & (1 << 31) != 0 {
        core::hint::spin_loop();
    }
}

fn mpidr() -> usize {
    let v: usize;
    unsafe { asm!("mrs {}, mpidr_el1", out(reg) v, options(nostack, nomem)) };
    v & 0xff_00ff_ffff
}

fn redist_affinity(mpidr: usize) -> u64 {
    (((mpidr >> 32 & 0xff) << 24) | (mpidr & 0xff_ffff)) as u64
}

fn init_v3(dist: Mmio) {
    dist.write32(GICD_CTLR, 0);
    wait_rwp(dist);
    let n = line_count(dist);
    for i in (32..n).step_by(32) {
        dist.write32(GICD_ICENABLER + i / 8, u32::MAX);
        dist.write32(GICD_IGROUPR + i / 8, u32::MAX);
    }
    for i in (32..n).step_by(4) {
        dist.write32(GICD_IPRIORITYR + i, 0xa0a0_a0a0);
    }
    let route = mpidr() as u64;
    for i in 32..n {
        dist.write64(GICD_IROUTER + i * 8, route);
    }
    dist.write32(GICD_CTLR, (1 << 4) | (1 << 1));
    wait_rwp(dist);
}

fn own_redist(redist: Mmio, size: usize) -> Mmio {
    let me = redist_affinity(mpidr());
    let mut off = 0;
    while off < size {
        let frame = Mmio(redist.0 + off);
        let typer = frame.read64(GICR_TYPER);
        if typer >> 32 == me {
            return frame;
        }
        if typer & (1 << 4) != 0 {
            break;
        }
        off += if typer & (1 << 1) != 0 {
            2 * GICR_STRIDE
        } else {
            GICR_STRIDE
        };
    }
    panic!("no gicv3 redistributor for mpidr {:#x}", mpidr());
}

static REDIST: Global<[usize; MAX_CPUS]> = Global::new([0; MAX_CPUS]);

pub fn init_cpu() {
    let cpu = crate::smp::cpu_id();
    match *GIC.get() {
        Gic::V2 { dist, cpu: cif } => {
            TARGET.get()[cpu] = (dist.read32(GICD_ITARGETSR) & 0xff) as usize;
            dist.write32(GICD_ICENABLER, u32::MAX);
            for i in (0..32).step_by(4) {
                dist.write32(GICD_IPRIORITYR + i, 0xa0a0_a0a0);
            }
            cif.write32(GICC_PMR, 0xff);
            cif.write32(GICC_CTLR, 1);
        }
        Gic::V3 { redist, size, .. } => {
            let r = own_redist(redist, size);
            REDIST.get()[cpu] = r.0;
            let waker = r.read32(GICR_WAKER);
            r.write32(GICR_WAKER, waker & !(1 << 1));
            while r.read32(GICR_WAKER) & (1 << 2) != 0 {
                core::hint::spin_loop();
            }
            let sgi = Mmio(r.0 + GICR_SGI);
            sgi.write32(GICD_ICENABLER, u32::MAX);
            sgi.write32(GICD_IGROUPR, u32::MAX);
            for i in (0..32).step_by(4) {
                sgi.write32(GICD_IPRIORITYR + i, 0xa0a0_a0a0);
            }
            unsafe {
                asm!(
                    "mrs {t}, S3_0_C12_C12_5",
                    "orr {t}, {t}, #1",
                    "msr S3_0_C12_C12_5, {t}",
                    "isb",
                    "msr S3_0_C4_C6_0, {pmr}",
                    "msr S3_0_C12_C12_7, {one}",
                    "isb",
                    t = out(reg) _,
                    pmr = in(reg) 0xffusize,
                    one = in(reg) 1usize,
                    options(nostack)
                );
            }
        }
        Gic::None => {}
    }
}

pub fn redist_phys(frame: Mmio) -> usize {
    match *GIC.get() {
        Gic::V3 { redist, redist_pa, .. } => redist_pa + (frame.0 - redist.0),
        _ => 0,
    }
}

pub fn count() -> usize {
    *LINES.get()
}

fn bank(irq: usize) -> (Mmio, usize) {
    match *GIC.get() {
        Gic::V3 { .. } if irq < 32 => (Mmio(REDIST.get()[crate::smp::cpu_id()] + GICR_SGI), 0),
        Gic::V3 { dist, .. } | Gic::V2 { dist, .. } => (dist, irq / 32 * 4),
        Gic::None => unreachable!(),
    }
}

pub fn unmask(irq: usize) {
    let (base, off) = bank(irq);
    base.write32(GICD_ISENABLER + off, 1 << (irq % 32));
}

pub fn mask(irq: usize) {
    let (base, off) = bank(irq);
    base.write32(GICD_ICENABLER + off, 1 << (irq % 32));
}

pub fn send_sgi(cpu: usize, sgi: usize) {
    match *GIC.get() {
        Gic::V2 { dist, .. } => {
            unsafe { asm!("dsb ishst", options(nostack)) };
            dist.write32(GICD_SGIR, ((TARGET.get()[cpu] as u32) << 16) | sgi as u32);
        }
        Gic::V3 { .. } => {
            let m = crate::smp::hw_id(cpu);
            let v = ((m >> 32 & 0xff) << 48)
                | ((m >> 16 & 0xff) << 32)
                | (sgi << 24)
                | ((m >> 8 & 0xff) << 16)
                | (1 << (m & 0xf));
            unsafe { asm!("dsb ishst", "msr S3_0_C12_C11_5, {}", "isb", in(reg) v, options(nostack)) };
        }
        Gic::None => {}
    }
}

pub fn ack() -> usize {
    match *GIC.get() {
        Gic::V2 { cpu, .. } => {
            let line_and_sender = cpu.read32(GICC_IAR);
            ACKNOWLEDGED.get()[crate::smp::cpu_id()] = line_and_sender;
            (line_and_sender & LINE_MASK) as usize
        }
        Gic::V3 { .. } => {
            let v: usize;
            unsafe { asm!("mrs {}, S3_0_C12_C12_0", out(reg) v, options(nostack)) };
            v & 0xff_ffff
        }
        Gic::None => SPURIOUS,
    }
}

pub fn eoi(irq: usize) {
    match *GIC.get() {
        Gic::V2 { cpu, .. } => {
            let finished = match irq < SOFTWARE_LINES {
                true => ACKNOWLEDGED.get()[crate::smp::cpu_id()],
                false => irq as u32,
            };
            cpu.write32(GICC_EOIR, finished);
        }
        Gic::V3 { .. } => unsafe { asm!("msr S3_0_C12_C12_1, {}", "isb", in(reg) irq, options(nostack)) },
        Gic::None => {}
    }
}
