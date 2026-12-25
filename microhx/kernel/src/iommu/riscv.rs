use super::{Backend, Fault, barrier, spin_until};
use crate::boot::BootParams;
use crate::boot::fdt::Fdt;
use crate::drivers::mmio::Mmio;
use crate::mem::ptable::{Format, Perm};
use crate::mem::{PAGE_SIZE, frames, phys_ptr};
use crate::sync::Global;
use microhx_abi::object::{MAX_IO_DEVICES, io};

const CAPABILITIES: usize = 0x00;
const DDTP: usize = 0x10;
const CQB: usize = 0x18;
const CQH: usize = 0x20;
const CQT: usize = 0x24;
const FQB: usize = 0x28;
const FQH: usize = 0x30;
const FQT: usize = 0x34;
const CQCSR: usize = 0x48;
const FQCSR: usize = 0x4c;

const CAP_SV39: u64 = 1 << 8;
const CAP_MSI_FLAT: u64 = 1 << 22;
const DDTP_2LVL: u64 = 3;
const DDTP_BUSY: u64 = 1 << 4;
const QUEUE_ON: u32 = 1 << 16;
const QUEUE_BUSY: u32 = 1 << 17;
const QUEUE_ENABLE: u32 = 1;

const DC_V: u64 = 1;
const FSC_SV39: u64 = 8 << 60;

const PTE_V: u64 = 1;
const PTE_R: u64 = 1 << 1;
const PTE_W: u64 = 1 << 2;
const PTE_U: u64 = 1 << 4;
const PTE_A: u64 = 1 << 6;
const PTE_D: u64 = 1 << 7;

const CMD_IOTINVAL: u64 = 1;
const CMD_IOFENCE: u64 = 2;
const CMD_IODIR: u64 = 3;
const PSCV: u64 = 1 << 32;
const DV: u64 = 1 << 33;
const CQ_LOG2: u64 = 8;
const FQ_LOG2: u64 = 7;
const FAULT_BYTES: usize = 32;

pub struct Iommu {
    regs: Mmio,
    leaves: usize,
    dc_bytes: usize,
    cq: usize,
    fq: usize,
    tail: u32,
    head: u32,
    did_offset: usize,
}

static IOMMU: Global<Option<Iommu>> = Global::new(None);

pub fn probe(params: &BootParams) -> Option<&'static mut dyn Backend> {
    let fdt = unsafe { Fdt::from_ptr(crate::mem::phys_to_virt(params.fdt?) as *const u8) }?;
    let node = fdt.find_compatible(&["riscv,iommu"]).filter(|n| n.is_enabled())?;
    let (base, _) = node.reg(0)?;
    let regs = Mmio(crate::mem::kspace::map_device(base, PAGE_SIZE));
    let caps = regs.read64(CAPABILITIES);
    if caps & CAP_SV39 == 0 {
        crate::kwarn!("iommu: riscv iommu at {base:#x} has no sv39 (capabilities {caps:#x})");
        return None;
    }
    let extended = caps & CAP_MSI_FLAT != 0;
    let dc_bytes = if extended { 64 } else { 32 };
    let per_leaf = PAGE_SIZE / dc_bytes;
    let leaf_count = MAX_IO_DEVICES.div_ceil(per_leaf);
    let root = frames::alloc_page()?;
    let leaves = frames::alloc(leaf_count * PAGE_SIZE, PAGE_SIZE)?;
    for i in 0..leaf_count {
        let leaf = leaves + i * PAGE_SIZE;
        unsafe {
            phys_ptr::<u64>(root)
                .add(i)
                .write_volatile(((leaf >> 12) << 10) as u64 | 1)
        };
    }
    let cq = frames::alloc_page()?;
    let fq = frames::alloc_page()?;
    let mut v = Iommu {
        regs,
        leaves,
        dc_bytes,
        cq,
        fq,
        tail: 0,
        head: 0,
        did_offset: super::iommu_map(&fdt),
    };
    spin_until(|| regs.read64(DDTP) & DDTP_BUSY == 0, "riscv iommu ddtp");
    regs.write64(CQB, ((cq >> 12) << 10) as u64 | (CQ_LOG2 - 1));
    regs.write32(CQT, 0);
    regs.write32(CQCSR, QUEUE_ENABLE);
    spin_until(
        || regs.read32(CQCSR) & (QUEUE_ON | QUEUE_BUSY) == QUEUE_ON,
        "riscv iommu command queue",
    );
    regs.write64(FQB, ((fq >> 12) << 10) as u64 | (FQ_LOG2 - 1));
    regs.write32(FQH, 0);
    regs.write32(FQCSR, QUEUE_ENABLE);
    spin_until(
        || regs.read32(FQCSR) & (QUEUE_ON | QUEUE_BUSY) == QUEUE_ON,
        "riscv iommu fault queue",
    );
    v.tail = regs.read32(CQT);
    barrier();
    regs.write64(DDTP, ((root >> 12) << 10) as u64 | DDTP_2LVL);
    spin_until(|| regs.read64(DDTP) & DDTP_BUSY == 0, "riscv iommu ddtp");
    v.push(CMD_IODIR, 0);
    v.push(CMD_IOTINVAL, 0);
    v.fence();
    crate::kprintln!(
        "iommu: riscv iommu at {base:#x}, capabilities {caps:#x}, {}-byte device contexts",
        dc_bytes
    );
    let slot = IOMMU.get();
    *slot = Some(v);
    slot.as_mut().map(|v| v as &mut dyn Backend)
}

impl Iommu {
    fn push(&mut self, w0: u64, w1: u64) {
        let size = 1u32 << CQ_LOG2;
        let next = (self.tail + 1) & (size - 1);
        spin_until(|| self.regs.read32(CQH) != next, "riscv iommu command space");
        let p = phys_ptr::<u64>(self.cq + self.tail as usize * 16);
        unsafe {
            p.write_volatile(w0);
            p.add(1).write_volatile(w1);
        }
        self.tail = next;
        barrier();
        self.regs.write32(CQT, self.tail);
    }

    fn fence(&mut self) {
        self.push(CMD_IOFENCE, 0);
        let tail = self.tail;
        spin_until(|| self.regs.read32(CQH) == tail, "riscv iommu fence");
        let csr = self.regs.read32(CQCSR);
        if csr & (0x7 << 8) != 0 {
            crate::kwarn!("iommu: riscv iommu command queue error {csr:#x}");
            self.regs.write32(CQCSR, csr);
        }
    }

    fn dc(&self, device: usize) -> Option<*mut u64> {
        let id = device.wrapping_add(self.did_offset);
        (id < MAX_IO_DEVICES).then(|| phys_ptr::<u64>(self.leaves + id * self.dc_bytes))
    }

    fn inval_dc(&mut self, device: usize) {
        let id = device.wrapping_add(self.did_offset) as u64;
        self.push(CMD_IODIR | DV | id << 40, 0);
    }
}

impl Format for Iommu {
    fn table(&self, pa: usize, _level: usize) -> u64 {
        ((pa >> 12) << 10) as u64 | PTE_V
    }

    fn leaf(&self, pa: usize, perm: Perm) -> u64 {
        let write = perm.write;
        ((pa >> 12) << 10) as u64 | PTE_V | PTE_R | PTE_U | PTE_A | if write { PTE_W | PTE_D } else { 0 }
    }

    fn valid(&self, e: u64) -> bool {
        e & PTE_V != 0
    }

    fn entry_pa(&self, e: u64) -> usize {
        (((e >> 10) & ((1 << 44) - 1)) << 12) as usize
    }
}

impl Backend for Iommu {
    fn name(&self) -> &'static str {
        "riscv iommu, first stage sv39"
    }

    fn domains(&self) -> usize {
        super::MAX_DOMAINS
    }

    fn attach(&mut self, device: usize, domain: usize, root: usize) {
        let Some(dc) = self.dc(device) else { return };
        unsafe {
            dc.add(1).write_volatile(0);
            dc.add(2).write_volatile((domain as u64) << 12);
            dc.add(3).write_volatile(FSC_SV39 | (root >> 12) as u64);
            barrier();
            dc.write_volatile(DC_V);
        }
        self.inval_dc(device);
        self.push(CMD_IOTINVAL | PSCV | (domain as u64) << 12, 0);
        self.fence();
    }

    fn detach(&mut self, device: usize, domain: usize) {
        let Some(dc) = self.dc(device) else { return };
        unsafe {
            dc.write_volatile(0);
            dc.add(3).write_volatile(0);
        }
        self.inval_dc(device);
        self.push(CMD_IOTINVAL | PSCV | (domain as u64) << 12, 0);
        self.fence();
    }

    fn flush(&mut self, domain: usize) {
        barrier();
        self.push(CMD_IOTINVAL | PSCV | (domain as u64) << 12, 0);
        self.fence();
    }

    fn fault(&mut self) -> Option<Fault> {
        let size = 1u32 << FQ_LOG2;
        if self.regs.read32(FQT) == self.head {
            return None;
        }
        let p = phys_ptr::<u64>(self.fq + self.head as usize * FAULT_BYTES);
        let w: [u64; 3] = core::array::from_fn(|i| unsafe { p.add(i).read_volatile() });
        self.head = (self.head + 1) & (size - 1);
        self.regs.write32(FQH, self.head);
        let cause = w[0] & 0xfff;
        let ttyp = (w[0] >> 34) & 0x3f;
        let kind = match cause {
            13 | 15 => io::FAULT_TRANSLATION,
            5 | 7 => io::FAULT_PERMISSION,
            _ => 0,
        };
        Some(Fault {
            device: ((w[0] >> 40) as usize).wrapping_sub(self.did_offset),
            address: w[2] as usize & !0xfff,
            flags: kind
                | if ttyp == 3 || cause == 7 || cause == 15 {
                    io::FAULT_WRITE
                } else {
                    io::FAULT_READ
                },
        })
    }
}
