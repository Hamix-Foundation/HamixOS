use core::mem::size_of;

use microhx_boot::{
    BLOCK_ALIGN, FLAG_WALL_CLOCK, Framebuffer, HEADER_SIZE, Header, LOW_LIMIT, MAGIC, MemoryRegion, PhysRange, Span,
    VERSION, WallClock,
};

use crate::error::Error;
use crate::platform::{self, PAGE};

pub struct Inputs<'a> {
    pub loader: &'a str,
    pub cmdline: &'a str,
    pub fdt: Option<&'a [u8]>,
    pub initrd: Option<PhysRange>,
    pub acpi_rsdp: u64,
    pub framebuffer: Framebuffer,
    pub seed: [u64; 4],
    pub wall_clock: Option<WallClock>,
}

pub struct Block {
    pub base: u64,
    pub size: usize,
    map_offset: usize,
    map_capacity: usize,
}

fn put(block: &mut [u8], cursor: &mut usize, bytes: &[u8], align: usize) -> Span {
    *cursor = cursor.next_multiple_of(align);
    let span = Span {
        offset: *cursor as u32,
        len: bytes.len() as u32,
    };
    block[*cursor..*cursor + bytes.len()].copy_from_slice(bytes);
    *cursor += bytes.len();
    span
}

pub fn build(inputs: &Inputs, map_capacity: usize) -> Result<Block, Error> {
    let fdt_len = inputs.fdt.map_or(0, |f| f.len());
    let mut size = HEADER_SIZE;
    for len in [inputs.loader.len() + 1, inputs.cmdline.len() + 1, fdt_len] {
        size = size.next_multiple_of(8) + len;
    }
    let map_offset = size.next_multiple_of(8);
    let size = map_offset + map_capacity * size_of::<MemoryRegion>();
    if size as u64 > microhx_boot::MAX_BLOCK_SIZE {
        return Err(Error::Kernel("boot block too large"));
    }
    let align = size.next_power_of_two().max(BLOCK_ALIGN as usize).max(PAGE);
    let limit = if cfg!(target_arch = "x86_64") {
        Some(LOW_LIMIT)
    } else {
        None
    };
    let base = platform::allocate_data(size, align, limit)?;
    let bytes = unsafe { core::slice::from_raw_parts_mut(base as *mut u8, size) };
    bytes.fill(0);

    let mut cursor = HEADER_SIZE;
    let mut loader = [0u8; 64];
    let name = &inputs.loader.as_bytes()[..inputs.loader.len().min(63)];
    loader[..name.len()].copy_from_slice(name);
    let loader_span = put(bytes, &mut cursor, &loader[..name.len() + 1], 8);
    let cmdline_span = put(bytes, &mut cursor, inputs.cmdline.as_bytes(), 8);
    cursor += 1;
    let fdt_span = match inputs.fdt {
        Some(f) => put(bytes, &mut cursor, f, 8),
        None => Span::default(),
    };
    debug_assert!(cursor <= map_offset);

    let header = Header {
        magic: MAGIC,
        version: VERSION,
        header_size: HEADER_SIZE as u32,
        total_size: size as u64,
        flags: if inputs.wall_clock.is_some() {
            FLAG_WALL_CLOCK
        } else {
            0
        },
        loader: loader_span,
        cmdline: cmdline_span,
        memory_map: Span {
            offset: map_offset as u32,
            len: 0,
        },
        fdt: fdt_span,
        initrd: inputs.initrd.unwrap_or_default(),
        acpi_rsdp: inputs.acpi_rsdp,
        framebuffer: inputs.framebuffer,
        seed: inputs.seed,
        wall_clock: inputs.wall_clock.unwrap_or_default(),
        reserved: [0; 2],
    };
    bytes[..HEADER_SIZE].copy_from_slice(microhx_boot::header_bytes(&header));
    Ok(Block {
        base,
        size,
        map_offset,
        map_capacity,
    })
}

impl Block {
    pub fn write_map(&self, source: impl Iterator<Item = MemoryRegion>) {
        let block = unsafe { core::slice::from_raw_parts_mut(self.base as *mut u8, self.size) };
        let regions = unsafe {
            core::slice::from_raw_parts_mut(
                block[self.map_offset..].as_mut_ptr() as *mut MemoryRegion,
                self.map_capacity,
            )
        };
        let mut count = 0;
        for r in source {
            if r.size == 0 || r.base.checked_add(r.size).is_none() || count == self.map_capacity {
                continue;
            }
            regions[count] = r;
            count += 1;
        }
        let regions = &mut regions[..count];
        for i in 1..regions.len() {
            let mut j = i;
            while j > 0 && regions[j - 1].base > regions[j].base {
                regions.swap(j - 1, j);
                j -= 1;
            }
        }
        let mut out = 0;
        for i in 0..regions.len() {
            let r = regions[i];
            if out > 0 {
                let prev = &mut regions[out - 1];
                if prev.kind == r.kind && prev.base + prev.size == r.base {
                    prev.size += r.size;
                    continue;
                }
            }
            regions[out] = r;
            out += 1;
        }
        let len = (out * size_of::<MemoryRegion>()) as u32;
        let header = unsafe { &mut *(self.base as *mut Header) };
        header.memory_map.len = len;
    }
}
