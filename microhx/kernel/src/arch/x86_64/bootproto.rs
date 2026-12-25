use crate::boot::{BootParams, Region, cstr_at};
use crate::mem::phys_to_virt;

const PVH_MAGIC: u32 = 0x336e_c578;
const MB2_MAGIC: u32 = 0x36d7_6289;

#[repr(C)]
struct HvmStartInfo {
    magic: u32,
    version: u32,
    flags: u32,
    nr_modules: u32,
    modlist_paddr: u64,
    cmdline_paddr: u64,
    rsdp_paddr: u64,
    memmap_paddr: u64,
    memmap_entries: u32,
    reserved: u32,
}

#[repr(C)]
struct HvmModlistEntry {
    paddr: u64,
    size: u64,
    cmdline_paddr: u64,
    reserved: u64,
}

#[repr(C)]
struct HvmMemmapEntry {
    addr: u64,
    size: u64,
    kind: u32,
    reserved: u32,
}

pub fn parse(magic: u32, info: usize) -> Option<BootParams> {
    if magic == microhx_boot::ENTRY_MAGIC {
        return Some(crate::boot::handoff::parse(
            info,
            Region::new(0, microhx_boot::LOW_LIMIT as usize),
        ));
    }
    let pvh = unsafe { &*(phys_to_virt(info) as *const HvmStartInfo) };
    if pvh.magic == PVH_MAGIC {
        return Some(parse_pvh(pvh, info));
    }
    if magic == MB2_MAGIC {
        return Some(parse_mb2(info));
    }
    None
}

fn parse_pvh(si: &HvmStartInfo, info: usize) -> BootParams {
    let mut p = BootParams::empty("pvh");
    p.reserved
        .add_or_merge(Region::new(info & !0xfff, (info + 0x1000) & !0xfff));
    if si.cmdline_paddr != 0 {
        p.cmdline = cstr_at(phys_to_virt(si.cmdline_paddr as usize) as *const u8, 4096);
    }
    if si.rsdp_paddr != 0 {
        p.acpi_rsdp = Some(si.rsdp_paddr as usize);
    }
    if si.nr_modules > 0 && si.modlist_paddr != 0 {
        let m = unsafe { &*(phys_to_virt(si.modlist_paddr as usize) as *const HvmModlistEntry) };
        p.initrd = Some(Region::new(m.paddr as usize, (m.paddr + m.size) as usize));
    }
    if si.version >= 1 && si.memmap_paddr != 0 {
        let entries = unsafe {
            core::slice::from_raw_parts(
                phys_to_virt(si.memmap_paddr as usize) as *const HvmMemmapEntry,
                si.memmap_entries as usize,
            )
        };
        for e in entries {
            let r = Region::new(e.addr as usize, (e.addr + e.size) as usize);
            if e.kind == 1 {
                p.ram.add(r);
            } else {
                p.reserved.add_or_merge(r);
            }
        }
    }
    p
}

fn parse_mb2(info: usize) -> BootParams {
    let mut p = BootParams::empty("multiboot2");
    let base = phys_to_virt(info);
    let total = unsafe { *(base as *const u32) } as usize;
    p.reserved
        .add_or_merge(Region::new(info & !0xfff, (info + total + 0xfff) & !0xfff));
    let mut off = 8;
    while off + 8 <= total {
        let tag = base + off;
        let kind = unsafe { *(tag as *const u32) };
        let size = unsafe { *((tag + 4) as *const u32) } as usize;
        match kind {
            0 => break,
            1 => p.cmdline = cstr_at((tag + 8) as *const u8, size - 8),
            3 => {
                let start = unsafe { *((tag + 8) as *const u32) } as usize;
                let end = unsafe { *((tag + 12) as *const u32) } as usize;
                if p.initrd.is_none() {
                    p.initrd = Some(Region::new(start, end));
                }
            }
            6 => {
                let entry_size = unsafe { *((tag + 8) as *const u32) } as usize;
                let mut e = tag + 16;
                while e + entry_size <= tag + size {
                    let addr = unsafe { *(e as *const u64) } as usize;
                    let len = unsafe { *((e + 8) as *const u64) } as usize;
                    let ty = unsafe { *((e + 16) as *const u32) };
                    let r = Region::new(addr, addr + len);
                    if ty == 1 {
                        p.ram.add(r);
                    } else {
                        p.reserved.add_or_merge(r);
                    }
                    e += entry_size;
                }
            }
            14 | 15 if p.acpi_rsdp.is_none() || kind == 15 => p.acpi_rsdp = Some(info + off + 8),
            _ => {}
        }
        off = (off + size + 7) & !7;
    }
    p
}
