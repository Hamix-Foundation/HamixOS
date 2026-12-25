use microhx_boot::{BLOCK_ALIGN, Block, HEADER_SIZE, MAGIC, kind};

use super::fdt::{self, Fdt};
use super::{BootParams, Region, RegionSet};
use crate::mem::{PAGE_SIZE, align_up, phys_to_virt};

pub fn is_block(phys: usize) -> bool {
    phys != 0
        && phys.is_multiple_of(BLOCK_ALIGN as usize)
        && unsafe { core::ptr::read(phys_to_virt(phys) as *const u64) } == MAGIC
}

pub fn parse(phys: usize, window: Region) -> BootParams {
    assert!(
        phys.is_multiple_of(BLOCK_ALIGN as usize) && window.contains(phys) && phys + HEADER_SIZE <= window.end,
        "microhx boot block at {phys:#x} is outside the early window"
    );
    let head = unsafe { core::slice::from_raw_parts(phys_to_virt(phys) as *const u8, HEADER_SIZE) };
    let header = Block::header_from(head).unwrap_or_else(|e| panic!("microhx boot block at {phys:#x}: {e:?}"));
    let size = header.total_size as usize;
    assert!(
        size <= window.end - phys,
        "microhx boot block [{phys:#x} +{size:#x}] crosses the early window"
    );
    let bytes: &'static [u8] = unsafe { core::slice::from_raw_parts(phys_to_virt(phys) as *const u8, size) };
    let block = Block::parse(bytes).unwrap_or_else(|e| panic!("microhx boot block at {phys:#x}: {e:?}"));

    let mut p = BootParams::empty("microhx");
    p.loader = block.loader();
    if let Some(tree) = block.fdt() {
        let tree_phys = phys + (tree.as_ptr() as usize - bytes.as_ptr() as usize);
        let parsed = Fdt::from_bytes(tree).unwrap_or_else(|| panic!("microhx boot block: bad device tree"));
        fdt::parse_into(&parsed, &mut p);
        p.ram = RegionSet::new();
        p.fdt = Some(tree_phys);
    }
    for r in block.memory_map() {
        let Some(end) = r.base.checked_add(r.size) else {
            continue;
        };
        let region = Region::new(r.base as usize, end as usize);
        match r.kind {
            kind::USABLE => {
                p.ram.add(region);
            }
            _ => p.reserved.add_or_merge(region),
        }
    }
    p.reserved
        .add_or_merge(Region::new(phys, align_up(phys + size, PAGE_SIZE)));
    p.cmdline = block.cmdline();
    p.initrd = block
        .initrd()
        .map(|r| Region::new(r.base as usize, (r.base + r.size) as usize));
    p.acpi_rsdp = block.acpi_rsdp().map(|a| a as usize);
    p.framebuffer = block.framebuffer();
    p.seed = block.seed();
    p.wall_clock = block.wall_clock();
    if let Some(fb) = p.framebuffer
        && let Some(end) = fb.base.checked_add(fb.size)
    {
        p.reserved.add_or_merge(Region::new(fb.base as usize, end as usize));
    }
    assert!(!p.ram.is_empty(), "microhx boot block has no usable memory");
    p
}
