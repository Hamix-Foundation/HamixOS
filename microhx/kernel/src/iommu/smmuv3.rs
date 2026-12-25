use super::{Backend, Fault, barrier, spin_until};
use crate::boot::BootParams;
use crate::boot::fdt::Fdt;
use crate::drivers::mmio::Mmio;
use crate::mem::ptable::{Format, Perm};
use crate::mem::{PAGE_SIZE, frames, phys_ptr};
use crate::sync::Global;
use microhx_abi::object::{MAX_IO_DEVICES, io};

const IDR0: usize = 0x00;
const IDR1: usize = 0x04;
const CR0: usize = 0x20;
const CR0ACK: usize = 0x24;
const CR1: usize = 0x28;
const CR2: usize = 0x2c;
const GERROR: usize = 0x60;
const GERRORN: usize = 0x64;
const STRTAB_BASE: usize = 0x80;
const STRTAB_BASE_CFG: usize = 0x88;
const CMDQ_BASE: usize = 0x90;
const CMDQ_PROD: usize = 0x98;
const CMDQ_CONS: usize = 0x9c;
const EVENTQ_BASE: usize = 0xa0;
const EVENTQ_PROD: usize = 0x100a8;
const EVENTQ_CONS: usize = 0x100ac;
const MMIO_SIZE: usize = 0x20000;

const CR0_SMMUEN: u32 = 1;
const CR0_EVENTQEN: u32 = 1 << 2;
const CR0_CMDQEN: u32 = 1 << 3;
const CR1_WB_ISH: u32 = (3 << 10) | (1 << 8) | (1 << 6) | (3 << 4) | (1 << 2) | 1;
const CR2_PTM_RECINVSID: u32 = (1 << 2) | (1 << 1);
const READ_ALLOC: u64 = 1 << 62;

const STE_BYTES: usize = 64;
const CD_BYTES: usize = 64;
const STE_V: u64 = 1;
const STE_ABORT: u64 = 0;
const STE_S1: u64 = 5 << 1;
const STE_1_WB_ISH: u64 = (1 << 2) | (1 << 4) | (3 << 6);

const CD_T0SZ_39: u64 = 25;
const CD_WB_ISH: u64 = (1 << 8) | (1 << 10) | (3 << 12);
const CD_EPD1: u64 = 1 << 30;
const CD_V: u64 = 1 << 31;
const CD_IPS_48: u64 = 5 << 32;
const CD_AA64: u64 = 1 << 41;
const CD_R: u64 = 1 << 45;
const CD_A: u64 = 1 << 46;
const CD_ASET: u64 = 1 << 47;
const MAIR: u64 = 0xff | 0x04 << 8;

const PTE_TABLE: u64 = 3;
const PTE_PAGE: u64 = 3;
const PTE_DEVICE: u64 = 1 << 2;
const PTE_EL0: u64 = 1 << 6;
const PTE_RO: u64 = 1 << 7;
const PTE_ISH: u64 = 3 << 8;
const PTE_AF: u64 = 1 << 10;
const PTE_NG: u64 = 1 << 11;
const PTE_XN: u64 = 3 << 53;
const ADDR: u64 = 0x0000_ffff_ffff_f000;

const CMD_CFGI_STE: u64 = 0x03;
const CMD_CFGI_ALL: u64 = 0x04;
const CMD_CFGI_CD: u64 = 0x05;
const CMD_TLBI_NH_ASID: u64 = 0x11;
const CMD_TLBI_NSNH_ALL: u64 = 0x30;
const CMD_SYNC: u64 = 0x46;

const CMDQ_LOG2: u32 = 8;
const EVENTQ_LOG2: u32 = 7;
const EVENT_BYTES: usize = 32;
const STREAM_LOG2: u32 = MAX_IO_DEVICES.trailing_zeros();

pub struct Smmu {
    regs: Mmio,
    streams: usize,
    contexts: usize,
    cmdq: usize,
    eventq: usize,
    prod: u32,
    cons: u32,
    sid_offset: usize,
}

static SMMU: Global<Option<Smmu>> = Global::new(None);

pub fn probe(params: &BootParams) -> Option<&'static mut dyn Backend> {
    let fdt = unsafe { Fdt::from_ptr(crate::mem::phys_to_virt(params.fdt?) as *const u8) }?;
    let node = fdt.find_compatible(&["arm,smmu-v3"]).filter(|n| n.is_enabled())?;
    let (base, _) = node.reg(0)?;
    let regs = Mmio(crate::mem::kspace::map_device(base, MMIO_SIZE));
    let idr0 = regs.read32(IDR0);
    let idr1 = regs.read32(IDR1);
    if idr0 & 2 == 0 || (idr0 >> 2) & 3 == 1 {
        crate::kwarn!("iommu: smmuv3 at {base:#x} has no aarch64 stage 1 (idr0 {idr0:#x})");
        return None;
    }
    if (idr1 & 0x3f) < STREAM_LOG2 || (idr1 >> 21) & 0x1f < CMDQ_LOG2 || (idr1 >> 16) & 0x1f < EVENTQ_LOG2 {
        crate::kwarn!("iommu: smmuv3 at {base:#x} queues or stream ids too small (idr1 {idr1:#x})");
        return None;
    }
    let table_bytes = MAX_IO_DEVICES * STE_BYTES;
    let streams = frames::alloc(table_bytes, table_bytes)?;
    let contexts = frames::alloc(super::MAX_DOMAINS * CD_BYTES, PAGE_SIZE)?;
    let cmdq = frames::alloc_page()?;
    let eventq = frames::alloc_page()?;
    for s in 0..MAX_IO_DEVICES {
        unsafe { phys_ptr::<u64>(streams + s * STE_BYTES).write_volatile(STE_V | STE_ABORT) };
    }
    let mut v = Smmu {
        regs,
        streams,
        contexts,
        cmdq,
        eventq,
        prod: 0,
        cons: 0,
        sid_offset: super::iommu_map(&fdt),
    };
    v.enable(0);
    regs.write32(CR1, CR1_WB_ISH);
    regs.write32(CR2, CR2_PTM_RECINVSID);
    regs.write64(STRTAB_BASE, READ_ALLOC | streams as u64);
    regs.write32(STRTAB_BASE_CFG, STREAM_LOG2);
    regs.write64(CMDQ_BASE, READ_ALLOC | cmdq as u64 | CMDQ_LOG2 as u64);
    regs.write32(CMDQ_PROD, 0);
    regs.write32(CMDQ_CONS, 0);
    regs.write64(EVENTQ_BASE, READ_ALLOC | eventq as u64 | EVENTQ_LOG2 as u64);
    regs.write32(EVENTQ_PROD, 0);
    regs.write32(EVENTQ_CONS, 0);
    barrier();
    v.enable(CR0_CMDQEN);
    v.push(CMD_CFGI_ALL, 31);
    v.push(CMD_TLBI_NSNH_ALL, 0);
    v.sync();
    v.enable(CR0_CMDQEN | CR0_EVENTQEN);
    v.enable(CR0_CMDQEN | CR0_EVENTQEN | CR0_SMMUEN);
    crate::kprintln!(
        "iommu: arm smmuv3 at {base:#x}, idr0 {idr0:#x}, stream id = requester id + {:#x}",
        v.sid_offset
    );
    let slot = SMMU.get();
    *slot = Some(v);
    slot.as_mut().map(|v| v as &mut dyn Backend)
}

impl Smmu {
    fn enable(&self, bits: u32) {
        self.regs.write32(CR0, bits);
        spin_until(|| self.regs.read32(CR0ACK) == bits, "smmuv3 cr0 ack");
    }

    fn push(&mut self, w0: u64, w1: u64) {
        let size = 1u32 << CMDQ_LOG2;
        let full = |p: u32, c: u32| (p ^ c) == size;
        spin_until(
            || !full(self.prod, self.regs.read32(CMDQ_CONS) & (2 * size - 1)),
            "smmuv3 command space",
        );
        let p = phys_ptr::<u64>(self.cmdq + (self.prod & (size - 1)) as usize * 16);
        unsafe {
            p.write_volatile(w0);
            p.add(1).write_volatile(w1);
        }
        self.prod = (self.prod + 1) & (2 * size - 1);
        barrier();
        self.regs.write32(CMDQ_PROD, self.prod);
    }

    fn sync(&mut self) {
        self.push(CMD_SYNC, 0);
        let size = 1u32 << CMDQ_LOG2;
        let prod = self.prod;
        spin_until(|| self.regs.read32(CMDQ_CONS) & (2 * size - 1) == prod, "smmuv3 sync");
        let gerror = self.regs.read32(GERROR) ^ self.regs.read32(GERRORN);
        if gerror != 0 {
            crate::kwarn!("iommu: smmuv3 global error {gerror:#x}");
            self.regs.write32(GERRORN, self.regs.read32(GERROR));
        }
    }

    fn ste(&self, device: usize) -> Option<*mut u64> {
        let sid = device.wrapping_add(self.sid_offset);
        (sid < MAX_IO_DEVICES).then(|| phys_ptr::<u64>(self.streams + sid * STE_BYTES))
    }

    fn sid(&self, device: usize) -> u64 {
        device.wrapping_add(self.sid_offset) as u64
    }
}

impl Format for Smmu {
    fn table(&self, pa: usize, _level: usize) -> u64 {
        pa as u64 | PTE_TABLE
    }

    fn leaf(&self, pa: usize, perm: Perm) -> u64 {
        let (write, device) = (perm.write, perm.device);
        pa as u64
            | PTE_PAGE
            | PTE_AF
            | PTE_ISH
            | PTE_NG
            | PTE_EL0
            | PTE_XN
            | if write { 0 } else { PTE_RO }
            | if device { PTE_DEVICE } else { 0 }
    }

    fn valid(&self, e: u64) -> bool {
        e & 1 != 0
    }

    fn entry_pa(&self, e: u64) -> usize {
        (e & ADDR) as usize
    }
}

impl Backend for Smmu {
    fn name(&self) -> &'static str {
        "arm smmuv3, stage 1, 4 KiB granule, 39-bit iova"
    }

    fn domains(&self) -> usize {
        super::MAX_DOMAINS
    }

    fn attach(&mut self, device: usize, domain: usize, root: usize) {
        let Some(ste) = self.ste(device) else { return };
        let cd_pa = self.contexts + domain * CD_BYTES;
        let cd = phys_ptr::<u64>(cd_pa);
        unsafe {
            cd.add(1).write_volatile(root as u64);
            cd.add(3).write_volatile(MAIR);
            cd.write_volatile(
                CD_T0SZ_39
                    | CD_WB_ISH
                    | CD_EPD1
                    | CD_V
                    | CD_IPS_48
                    | CD_AA64
                    | CD_R
                    | CD_A
                    | CD_ASET
                    | (domain as u64) << 48,
            );
            ste.add(1).write_volatile(STE_1_WB_ISH);
            barrier();
            ste.write_volatile(STE_V | STE_S1 | cd_pa as u64);
        }
        let sid = self.sid(device);
        self.push(CMD_CFGI_CD | sid << 32, 1);
        self.push(CMD_CFGI_STE | sid << 32, 1);
        self.push(CMD_TLBI_NH_ASID | (domain as u64) << 48, 0);
        self.sync();
    }

    fn detach(&mut self, device: usize, domain: usize) {
        let Some(ste) = self.ste(device) else { return };
        unsafe {
            ste.write_volatile(STE_V | STE_ABORT);
            ste.add(1).write_volatile(0);
        }
        self.push(CMD_CFGI_STE | self.sid(device) << 32, 1);
        self.push(CMD_TLBI_NH_ASID | (domain as u64) << 48, 0);
        self.sync();
    }

    fn flush(&mut self, domain: usize) {
        barrier();
        self.push(CMD_TLBI_NH_ASID | (domain as u64) << 48, 0);
        self.sync();
    }

    fn fault(&mut self) -> Option<Fault> {
        let size = 1u32 << EVENTQ_LOG2;
        loop {
            let prod = self.regs.read32(EVENTQ_PROD) & (2 * size - 1);
            if prod == self.cons {
                return None;
            }
            let p = phys_ptr::<u64>(self.eventq + (self.cons & (size - 1)) as usize * EVENT_BYTES);
            let w: [u64; 3] = core::array::from_fn(|i| unsafe { p.add(i).read_volatile() });
            self.cons = (self.cons + 1) & (2 * size - 1);
            self.regs.write32(EVENTQ_CONS, self.cons);
            let id = w[0] & 0xff;
            if !(0x10..=0x13).contains(&id) {
                continue;
            }
            let read = w[1] & (1 << 35) != 0;
            return Some(Fault {
                device: ((w[0] >> 32) as usize).wrapping_sub(self.sid_offset),
                address: w[2] as usize & !0xfff,
                flags: if id == 0x13 {
                    io::FAULT_PERMISSION
                } else {
                    io::FAULT_TRANSLATION
                } | if read { io::FAULT_READ } else { io::FAULT_WRITE },
            });
        }
    }
}
