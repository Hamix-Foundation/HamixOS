#![no_std]

pub mod calendar;
pub mod chacha;
pub mod cpio;
pub mod elf;
pub mod fdt;
pub mod font;
pub mod logo;
pub mod panic_screen;
pub mod screen;
pub mod splash;

use core::mem::{align_of, size_of};

pub const MAGIC: u64 = u64::from_le_bytes(*b"MHXBOOT\0");
pub const VERSION: u32 = 1;
pub const IMAGE_MARKER: u64 = u64::from_le_bytes(*b"MHXPROT1");
pub const ENTRY_MAGIC: u32 = 0x4d48_5831;
pub const NOTE_NAME: &[u8; 8] = b"MicroHX\0";
pub const NOTE_ENTRY64: u32 = 1;
pub const MAX_BLOCK_SIZE: u64 = 64 << 20;
pub const BLOCK_ALIGN: u64 = 4096;
pub const LOW_LIMIT: u64 = 1 << 32;
pub const FLAG_WALL_CLOCK: u64 = 1;

pub mod kind {
    pub const USABLE: u32 = 1;
    pub const RESERVED: u32 = 2;
    pub const ACPI_RECLAIMABLE: u32 = 3;
    pub const ACPI_NVS: u32 = 4;
    pub const BAD: u32 = 5;
    pub const FIRMWARE: u32 = 6;
}

pub mod pixel {
    pub const NONE: u32 = 0;
    pub const RGBX8888: u32 = 1;
    pub const BGRX8888: u32 = 2;
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Span {
    pub offset: u32,
    pub len: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PhysRange {
    pub base: u64,
    pub size: u64,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MemoryRegion {
    pub base: u64,
    pub size: u64,
    pub kind: u32,
    pub reserved: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Framebuffer {
    pub base: u64,
    pub size: u64,
    pub width: u32,
    pub height: u32,
    pub stride: u32,
    pub format: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WallClock {
    pub unix_ns: i64,
    pub counter: u64,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Header {
    pub magic: u64,
    pub version: u32,
    pub header_size: u32,
    pub total_size: u64,
    pub flags: u64,
    pub loader: Span,
    pub cmdline: Span,
    pub memory_map: Span,
    pub fdt: Span,
    pub initrd: PhysRange,
    pub acpi_rsdp: u64,
    pub framebuffer: Framebuffer,
    pub seed: [u64; 4],
    pub wall_clock: WallClock,
    pub reserved: [u64; 2],
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Entry64 {
    pub version: u32,
    pub reserved: u32,
    pub entry: u64,
}

pub const HEADER_SIZE: usize = size_of::<Header>();

const _: () = assert!(HEADER_SIZE.is_multiple_of(8));
const _: () = assert!(size_of::<MemoryRegion>() == 24);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Invalid {
    Magic,
    Version,
    HeaderSize,
    TotalSize,
    Span,
    MemoryMap,
    Text,
}

pub struct Block<'a> {
    header: Header,
    bytes: &'a [u8],
}

impl<'a> Block<'a> {
    pub fn header_from(bytes: &[u8]) -> Result<Header, Invalid> {
        if bytes.len() < HEADER_SIZE {
            return Err(Invalid::HeaderSize);
        }
        let header = unsafe { core::ptr::read_unaligned(bytes.as_ptr() as *const Header) };
        if header.magic != MAGIC {
            return Err(Invalid::Magic);
        }
        if header.version != VERSION {
            return Err(Invalid::Version);
        }
        if (header.header_size as usize) < HEADER_SIZE || !header.header_size.is_multiple_of(8) {
            return Err(Invalid::HeaderSize);
        }
        if header.total_size < header.header_size as u64 || header.total_size > MAX_BLOCK_SIZE {
            return Err(Invalid::TotalSize);
        }
        Ok(header)
    }

    pub fn parse(bytes: &'a [u8]) -> Result<Self, Invalid> {
        let header = Self::header_from(bytes)?;
        if header.total_size > bytes.len() as u64 {
            return Err(Invalid::TotalSize);
        }
        let bytes = &bytes[..header.total_size as usize];
        let block = Self { header, bytes };
        for span in [header.loader, header.cmdline, header.memory_map, header.fdt] {
            block.span(span)?;
        }
        let map = header.memory_map;
        if !(map.len as usize).is_multiple_of(size_of::<MemoryRegion>())
            || !(bytes.as_ptr() as usize + map.offset as usize).is_multiple_of(align_of::<MemoryRegion>())
        {
            return Err(Invalid::MemoryMap);
        }
        block.text(header.loader)?;
        block.text(header.cmdline)?;
        Ok(block)
    }

    pub fn header(&self) -> &Header {
        &self.header
    }

    pub fn span(&self, span: Span) -> Result<&'a [u8], Invalid> {
        let start = span.offset as usize;
        let end = start.checked_add(span.len as usize).ok_or(Invalid::Span)?;
        if span.len != 0 && start < self.header.header_size as usize {
            return Err(Invalid::Span);
        }
        self.bytes.get(start..end).ok_or(Invalid::Span)
    }

    fn text(&self, span: Span) -> Result<&'a str, Invalid> {
        let bytes = self.span(span)?;
        let bytes = match bytes.iter().position(|&b| b == 0) {
            Some(n) => &bytes[..n],
            None => bytes,
        };
        core::str::from_utf8(bytes).map_err(|_| Invalid::Text)
    }

    pub fn loader(&self) -> &'a str {
        self.text(self.header.loader).unwrap_or("")
    }

    pub fn cmdline(&self) -> &'a str {
        self.text(self.header.cmdline).unwrap_or("")
    }

    pub fn fdt(&self) -> Option<&'a [u8]> {
        self.span(self.header.fdt).ok().filter(|f| !f.is_empty())
    }

    pub fn memory_map(&self) -> &'a [MemoryRegion] {
        let Ok(bytes) = self.span(self.header.memory_map) else {
            return &[];
        };
        let count = bytes.len() / size_of::<MemoryRegion>();
        unsafe { core::slice::from_raw_parts(bytes.as_ptr() as *const MemoryRegion, count) }
    }

    pub fn initrd(&self) -> Option<PhysRange> {
        let r = self.header.initrd;
        (r.size != 0 && r.base.checked_add(r.size).is_some()).then_some(r)
    }

    pub fn acpi_rsdp(&self) -> Option<u64> {
        (self.header.acpi_rsdp != 0).then_some(self.header.acpi_rsdp)
    }

    pub fn seed(&self) -> Option<[u64; 4]> {
        (self.header.seed != [0; 4]).then_some(self.header.seed)
    }

    pub fn wall_clock(&self) -> Option<WallClock> {
        (self.header.flags & FLAG_WALL_CLOCK != 0).then_some(self.header.wall_clock)
    }

    pub fn framebuffer(&self) -> Option<Framebuffer> {
        let fb = self.header.framebuffer;
        (fb.format != pixel::NONE && fb.base != 0 && fb.size != 0).then_some(fb)
    }
}

pub fn header_bytes(header: &Header) -> &[u8] {
    unsafe { core::slice::from_raw_parts(header as *const Header as *const u8, HEADER_SIZE) }
}

pub fn region_bytes(regions: &[MemoryRegion]) -> &[u8] {
    unsafe { core::slice::from_raw_parts(regions.as_ptr() as *const u8, core::mem::size_of_val(regions)) }
}
