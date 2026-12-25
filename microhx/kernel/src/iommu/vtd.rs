use super::{Backend, Fault, barrier, spin_until};
use crate::boot::BootParams;
use crate::boot::acpi::{Acpi, u16_at, u64_at};
use crate::drivers::mmio::Mmio;
use crate::mem::ptable::{Format, Perm};
use crate::mem::{PAGE_SIZE, frames, phys_ptr};
use crate::sync::Global;
use microhx_abi::object::{MAX_IO_DEVICES, io};

const CAP: usize = 0x08;
const ECAP: usize = 0x10;
const GCMD: usize = 0x18;
const GSTS: usize = 0x1c;
const RTADDR: usize = 0x20;
const CCMD: usize = 0x28;
const FSTS: usize = 0x34;

const GCMD_TE: u32 = 1 << 31;
const GCMD_SRTP: u32 = 1 << 30;
const GCMD_WBF: u32 = 1 << 27;
const GSTS_KEEP: u32 = 0x96ff_ffff;

const CCMD_ICC: u64 = 1 << 63;
const CCMD_GLOBAL: u64 = 1 << 61;
const IOTLB_IVT: u64 = 1 << 63;
const IOTLB_DOMAIN: u64 = 2 << 60;
const IOTLB_DRAIN: u64 = 3 << 48;

const SAGAW_39: u64 = 1 << 9;
const CAP_RWBF: u64 = 1 << 4;
const ECAP_C: u64 = 1;

const PTE_R: u64 = 1;
const PTE_W: u64 = 2;
const ADDR: u64 = 0x000f_ffff_ffff_f000;

const FUNCTIONS_PER_BUS: usize = 256;
const BUSES: usize = MAX_IO_DEVICES / FUNCTIONS_PER_BUS;
const ENTRY_WORDS: usize = 2;

pub struct Vtd {
    regs: Mmio,
    contexts: usize,
    domains: usize,
    iotlb: usize,
    faults: usize,
    records: usize,
    next_record: usize,
    coherent: bool,
    flush_writes: bool,
}

static VTD: Global<Option<Vtd>> = Global::new(None);

fn drhd(dmar: &[u8]) -> Option<usize> {
    let mut off = 48;
    let mut first = None;
    while off + 4 <= dmar.len() {
        let kind = u16_at(dmar, off)?;
        let len = u16_at(dmar, off + 2)? as usize;
        if len < 4 {
            break;
        }
        if kind == 0 && len >= 16 {
            let base = u64_at(dmar, off + 8)? as usize;
            let segment = u16_at(dmar, off + 6)?;
            if segment == 0 && dmar[off + 4] & 1 != 0 {
                return Some(base);
            }
            first.get_or_insert(base);
        }
        off += len;
    }
    first
}

pub fn probe(params: &BootParams) -> Option<&'static mut dyn Backend> {
    let acpi = Acpi::new(params.acpi_rsdp?)?;
    let base = drhd(acpi.find(b"DMAR")?)?;
    let regs = Mmio(crate::mem::kspace::map_device(base, PAGE_SIZE));
    let cap = regs.read64(CAP);
    let ecap = regs.read64(ECAP);
    if cap & SAGAW_39 == 0 {
        crate::kwarn!("iommu: vt-d at {base:#x} has no 3-level tables (cap {cap:#x})");
        return None;
    }
    let root = frames::alloc_page()?;
    let contexts = frames::alloc(BUSES * PAGE_SIZE, PAGE_SIZE)?;
    let v = Vtd {
        regs,
        contexts,
        domains: 1 << (4 + 2 * (cap & 7)),
        iotlb: ((ecap >> 8) & 0x3ff) as usize * 16,
        faults: ((cap >> 24) & 0x3ff) as usize * 16,
        records: ((cap >> 40) & 0xff) as usize + 1,
        next_record: 0,
        coherent: ecap & ECAP_C != 0,
        flush_writes: cap & CAP_RWBF != 0,
    };
    for bus in 0..BUSES {
        let entry = unsafe { phys_ptr::<u64>(root).add(bus * ENTRY_WORDS) };
        unsafe { entry.write_volatile((contexts + bus * PAGE_SIZE) as u64 | 1) };
        v.clflush(entry as *const u8);
    }
    v.command(GCMD_TE, false);
    regs.write64(RTADDR, root as u64);
    v.command(GCMD_SRTP, true);
    v.invalidate_context();
    v.invalidate_all();
    v.command(GCMD_TE, true);
    crate::kprintln!(
        "iommu: intel vt-d at {base:#x}, cap {cap:#x}, ecap {ecap:#x}, {} fault records",
        v.records
    );
    let slot = VTD.get();
    *slot = Some(v);
    slot.as_mut().map(|v| v as &mut dyn Backend)
}

impl Vtd {
    fn command(&self, bit: u32, on: bool) {
        let keep = self.regs.read32(GSTS) & GSTS_KEEP & !bit;
        self.regs.write32(GCMD, if on { keep | bit } else { keep });
        let want = match bit {
            GCMD_SRTP => bit,
            GCMD_WBF => 0,
            _ if on => bit,
            _ => 0,
        };
        spin_until(|| self.regs.read32(GSTS) & bit == want, "vt-d status");
    }

    fn clflush(&self, p: *const u8) {
        if !self.coherent {
            unsafe { core::arch::asm!("clflush [{}]", in(reg) p, options(nostack, preserves_flags)) };
            barrier();
        }
    }

    fn invalidate_context(&self) {
        self.regs.write64(CCMD, CCMD_ICC | CCMD_GLOBAL);
        spin_until(|| self.regs.read64(CCMD) & CCMD_ICC == 0, "vt-d context invalidation");
    }

    fn invalidate_all(&self) {
        self.regs.write64(self.iotlb + 8, IOTLB_IVT | (1 << 60) | IOTLB_DRAIN);
        spin_until(
            || self.regs.read64(self.iotlb + 8) & IOTLB_IVT == 0,
            "vt-d iotlb invalidation",
        );
    }

    fn entry(&self, device: usize) -> *mut u64 {
        unsafe { phys_ptr::<u64>(self.contexts).add(device * ENTRY_WORDS) }
    }
}

impl Format for Vtd {
    fn table(&self, pa: usize, _level: usize) -> u64 {
        pa as u64 | PTE_R | PTE_W
    }

    fn leaf(&self, pa: usize, perm: Perm) -> u64 {
        let write = perm.write;
        pa as u64 | PTE_R | if write { PTE_W } else { 0 }
    }

    fn valid(&self, e: u64) -> bool {
        e & (PTE_R | PTE_W) != 0
    }

    fn entry_pa(&self, e: u64) -> usize {
        (e & ADDR) as usize
    }

    fn written(&self, entry: *const u64) {
        self.clflush(entry as *const u8);
    }
}

impl Backend for Vtd {
    fn name(&self) -> &'static str {
        "intel vt-d, second-level 3-level tables"
    }

    fn domains(&self) -> usize {
        self.domains
    }

    fn attach(&mut self, device: usize, domain: usize, root: usize) {
        let e = self.entry(device);
        unsafe {
            e.add(1).write_volatile(1 | (domain as u64) << 8);
            barrier();
            e.write_volatile(root as u64 | 1);
        }
        self.clflush(e as *const u8);
        self.invalidate_context();
        self.flush(domain);
    }

    fn detach(&mut self, device: usize, domain: usize) {
        let e = self.entry(device);
        unsafe {
            e.write_volatile(0);
            e.add(1).write_volatile(0);
        }
        self.clflush(e as *const u8);
        self.invalidate_context();
        self.flush(domain);
    }

    fn flush(&mut self, domain: usize) {
        barrier();
        if self.flush_writes {
            self.command(GCMD_WBF, true);
        }
        self.regs.write64(
            self.iotlb + 8,
            IOTLB_IVT | IOTLB_DOMAIN | IOTLB_DRAIN | (domain as u64) << 32,
        );
        spin_until(
            || self.regs.read64(self.iotlb + 8) & IOTLB_IVT == 0,
            "vt-d iotlb invalidation",
        );
    }

    fn fault(&mut self) -> Option<Fault> {
        for i in 0..self.records {
            let r = self.faults + ((self.next_record + i) % self.records) * 16;
            let hi = self.regs.read64(r + 8);
            if hi & (1 << 63) == 0 {
                continue;
            }
            let lo = self.regs.read64(r);
            self.regs.write64(r + 8, 1 << 63);
            self.regs.write32(FSTS, self.regs.read32(FSTS));
            self.next_record = (self.next_record + i + 1) % self.records;
            let reason = (hi >> 32) & 0xff;
            let read = hi & (1 << 62) != 0;
            let kind = match reason {
                5 | 6 => io::FAULT_TRANSLATION,
                _ => 0,
            };
            return Some(Fault {
                device: (hi & 0xffff) as usize,
                address: (lo & !0xfff) as usize,
                flags: kind | if read { io::FAULT_READ } else { io::FAULT_WRITE },
            });
        }
        None
    }
}
