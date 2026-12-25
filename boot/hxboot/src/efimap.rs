use core::mem::size_of;

use microhx_boot::{MemoryRegion, kind};

use crate::block::{self, Block, Inputs};
use crate::efi::{self, BUFFER_TOO_SMALL, LOADER_DATA, MemoryDescriptor, SUCCESS, memory};
use crate::uefi::{self, Error, PAGE, check};

const SPARE_DESCRIPTORS: usize = 64;
const MAX_FDT: usize = 8 << 20;
const MIN_DESCRIPTOR: usize = size_of::<MemoryDescriptor>();

pub struct EfiBlock {
    pub block: Block,
    raw_map: u64,
    raw_capacity: usize,
}

impl EfiBlock {
    #[cfg(target_arch = "x86_64")]
    pub fn map_range(&self) -> (u64, u64) {
        (self.raw_map, self.raw_map + self.raw_capacity as u64)
    }
}

pub fn fdt_from_table(ptr: *const u8) -> Option<&'static [u8]> {
    let head = unsafe { core::slice::from_raw_parts(ptr, 8) };
    if head[..4] != [0xd0, 0x0d, 0xfe, 0xed] {
        return None;
    }
    let total = u32::from_be_bytes([head[4], head[5], head[6], head[7]]) as usize;
    (40..=MAX_FDT)
        .contains(&total)
        .then(|| unsafe { core::slice::from_raw_parts(ptr, total) })
}

fn map_size() -> Result<(usize, usize), Error> {
    let mut size = 0usize;
    let mut key = 0usize;
    let mut desc = 0usize;
    let mut version = 0u32;
    let status =
        unsafe { (uefi::boot().get_memory_map)(&mut size, core::ptr::null_mut(), &mut key, &mut desc, &mut version) };
    if status != BUFFER_TOO_SMALL || desc < MIN_DESCRIPTOR {
        return Err(Error::Firmware("GetMemoryMap", status));
    }
    Ok((size, desc))
}

pub fn build(inputs: &Inputs) -> Result<EfiBlock, Error> {
    let (map_bytes, desc) = map_size()?;
    let raw_capacity = map_bytes + SPARE_DESCRIPTORS * desc;
    let raw_map = uefi::allocate(LOADER_DATA, efi::ALLOCATE_ANY_PAGES, 0, raw_capacity)?;
    let block = block::build(inputs, raw_capacity / desc + SPARE_DESCRIPTORS)?;
    Ok(EfiBlock {
        block,
        raw_map,
        raw_capacity,
    })
}

#[cfg(target_arch = "x86_64")]
pub fn is_released_on_exit(base: u64, bytes: u64) -> Result<bool, Error> {
    let (map_bytes, desc) = map_size()?;
    let capacity = map_bytes + SPARE_DESCRIPTORS * desc;
    let raw = uefi::allocate(LOADER_DATA, efi::ALLOCATE_ANY_PAGES, 0, capacity)?;
    let (mut size, mut key, mut desc, mut version) = (capacity, 0usize, 0usize, 0u32);
    let status = unsafe { (uefi::boot().get_memory_map)(&mut size, raw as *mut u8, &mut key, &mut desc, &mut version) };
    let is_readable = status == SUCCESS && desc >= MIN_DESCRIPTOR && size <= capacity;
    let count = if is_readable { size / desc } else { 0 };
    let end = base.saturating_add(bytes);
    let released: u64 = (0..count)
        .map(|i| unsafe { &*((raw as usize + i * desc) as *const MemoryDescriptor) })
        .filter(|d| convert(d.kind) == Some(kind::USABLE))
        .map(|d| {
            let limit = d
                .physical_start
                .saturating_add(d.number_of_pages.saturating_mul(PAGE as u64));
            limit.min(end).saturating_sub(d.physical_start.max(base))
        })
        .sum();
    uefi::free(raw, capacity);
    Ok(released == bytes)
}

fn convert(efi_kind: u32) -> Option<u32> {
    Some(match efi_kind {
        memory::LOADER_CODE
        | memory::LOADER_DATA
        | memory::BOOT_SERVICES_CODE
        | memory::BOOT_SERVICES_DATA
        | memory::CONVENTIONAL => kind::USABLE,
        memory::RUNTIME_SERVICES_CODE | memory::RUNTIME_SERVICES_DATA => kind::FIRMWARE,
        memory::UNUSABLE => kind::BAD,
        memory::ACPI_RECLAIM => kind::ACPI_RECLAIMABLE,
        memory::ACPI_NVS => kind::ACPI_NVS,
        memory::MMIO | memory::MMIO_PORT_SPACE => return None,
        _ => kind::RESERVED,
    })
}

impl EfiBlock {
    pub fn exit_boot_services(&self) -> Result<(), Error> {
        let mut last = SUCCESS;
        for _ in 0..4 {
            let mut size = self.raw_capacity;
            let mut key = 0usize;
            let mut desc = 0usize;
            let mut version = 0u32;
            let status = unsafe {
                (uefi::boot().get_memory_map)(&mut size, self.raw_map as *mut u8, &mut key, &mut desc, &mut version)
            };
            check(status, "GetMemoryMap")?;
            if desc < MIN_DESCRIPTOR || size > self.raw_capacity {
                return Err(Error::Firmware("GetMemoryMap", efi::LOAD_ERROR));
            }
            last = unsafe { (uefi::boot().exit_boot_services)(uefi::image(), key) };
            if last == SUCCESS {
                uefi::forget_boot_services();
                self.fill_map(size, desc);
                return Ok(());
            }
        }
        Err(Error::Firmware("ExitBootServices", last))
    }

    fn fill_map(&self, size: usize, desc: usize) {
        let raw = self.raw_map as usize;
        self.block.write_map((0..size / desc).filter_map(|i| {
            let d = unsafe { &*((raw + i * desc) as *const MemoryDescriptor) };
            let kind = convert(d.kind)?;
            let bytes = d.number_of_pages.checked_mul(PAGE as u64)?;
            Some(MemoryRegion {
                base: d.physical_start,
                size: bytes,
                kind,
                reserved: 0,
            })
        }));
    }
}
