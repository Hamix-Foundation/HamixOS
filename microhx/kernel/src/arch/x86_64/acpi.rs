use core::sync::atomic::{AtomicBool, Ordering};

use crate::boot::BootParams;
use crate::boot::acpi::{Acpi, Entries, Fadt, ResetRegister, mcfg, u16_at, u32_at, valid_rsdp};
use crate::mem::kspace::map_firmware;
use crate::sync::Global;

static NO_MSI: AtomicBool = AtomicBool::new(false);
static RESET: Global<Option<ResetRegister>> = Global::new(None);

pub fn reset_register() -> Option<ResetRegister> {
    *RESET.get()
}

pub fn msi_supported() -> bool {
    !NO_MSI.load(Ordering::Relaxed)
}

fn scan(start: usize, end: usize) -> Option<usize> {
    (start..end).step_by(16).find(|&pa| valid_rsdp(pa))
}

fn find_rsdp(hint: Option<usize>) -> Option<usize> {
    if let Some(pa) = hint
        && valid_rsdp(pa)
    {
        return Some(pa);
    }
    let bda = map_firmware(0x40e, 2)?;
    let ebda = (unsafe { core::ptr::read_unaligned(bda as *const u16) } as usize) << 4;
    if (0x80000..0xa0000).contains(&ebda)
        && let Some(pa) = scan(ebda, ebda + 1024)
    {
        return Some(pa);
    }
    scan(0xe0000, 0x100000)
}

pub fn parse(params: &mut BootParams) {
    let Some(acpi) = find_rsdp(params.acpi_rsdp).and_then(Acpi::new) else {
        params.acpi_rsdp = None;
        return;
    };
    params.acpi_rsdp = Some(acpi.rsdp);
    if let Some(madt) = acpi.find(b"APIC") {
        for (kind, e) in Entries::new(madt, 44) {
            match kind {
                0 if e.len() >= 8 && u32_at(e, 4).unwrap_or(0) & 1 != 0 => params.add_cpu(e[3] as usize),
                9 if e.len() >= 16 && u32_at(e, 8).unwrap_or(0) & 1 != 0 => {
                    params.add_cpu(u32_at(e, 4).unwrap_or(0) as usize)
                }
                1 if e.len() >= 12 => super::ioapic::add(u32_at(e, 4).unwrap_or(0) as usize, u32_at(e, 8).unwrap_or(0)),
                2 if e.len() >= 10 => {
                    super::ioapic::add_override(e[3], u32_at(e, 4).unwrap_or(0), u16_at(e, 8).unwrap_or(0))
                }
                _ => {}
            }
        }
    }
    if let Some(fadt) = acpi.find(b"FACP").map(Fadt::parse) {
        NO_MSI.store(fadt.iapc_boot_arch & Fadt::IAPC_NO_MSI != 0, Ordering::Relaxed);
        *RESET.get() = fadt.reset;
        crate::kprintln!(
            "acpi: fadt sci {}, flags {:#x}, boot arch {:#x}{}",
            fadt.sci,
            fadt.flags,
            fadt.iapc_boot_arch,
            if fadt.flags & Fadt::HW_REDUCED != 0 {
                ", hardware reduced"
            } else {
                ""
            }
        );
    }
    if let Some(table) = acpi.find(b"MCFG") {
        for e in mcfg(table) {
            crate::kprintln!(
                "acpi: pci segment {} buses {}..={} ecam at {:#x}",
                e.segment,
                e.bus_start,
                e.bus_end,
                e.base
            );
        }
    }
}
