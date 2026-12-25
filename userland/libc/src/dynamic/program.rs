use core::ffi::c_char;

use super::elf::{Definition, Dynamic, HEADER_BYTES, PT_DYNAMIC, PT_LOAD, Region, SEGMENT_BYTES, Segment, Symbols};
use super::threads::PROGRAM_MODULE;

unsafe extern "C" {
    #[linkage = "extern_weak"]
    static _DYNAMIC: *const u8;
    #[linkage = "extern_weak"]
    static __ehdr_start: *const u8;
}

struct Program {
    symbols: Symbols,
    region: Region,
}

fn header() -> Option<&'static [u8]> {
    let at = unsafe { __ehdr_start };
    (!at.is_null()).then(|| unsafe { core::slice::from_raw_parts(at, HEADER_BYTES) })
}

fn segments(header: &'static [u8]) -> impl Iterator<Item = Segment> {
    let start = header.as_ptr() as usize;
    let table = u64::from_le_bytes(header[32..40].try_into().unwrap_or_default()) as usize;
    let count = usize::from(u16::from_le_bytes([header[56], header[57]]));
    (0..count).map(move |i| {
        let at = start + table + i * SEGMENT_BYTES;
        Segment::parse(unsafe { core::slice::from_raw_parts(at as *const u8, SEGMENT_BYTES) })
    })
}

fn locate() -> Option<Program> {
    let dynamic = unsafe { _DYNAMIC } as usize;
    let header = header()?;
    if dynamic == 0 {
        return None;
    }
    let declared = segments(header).find(|s| s.kind == PT_DYNAMIC)?;
    let bias = dynamic.wrapping_sub(declared.vaddr as usize);
    let loads = || segments(header).filter(|s| s.kind == PT_LOAD);
    let start = bias.wrapping_add(loads().map(|s| s.vaddr).min()? as usize);
    let end = bias.wrapping_add(loads().filter_map(|s| s.end()).max()? as usize);
    let region = Region { start, end };
    let parsed = Dynamic::parse(region, dynamic, bias).ok()?;
    Some(Program {
        symbols: Symbols {
            region,
            bias,
            table: parsed.symbols,
            strings: parsed.strings,
            hash: parsed.hash,
        },
        region,
    })
}

pub fn find(name: &[u8]) -> Option<Definition> {
    let symbols = locate()?.symbols;
    symbols.find(name).map(|s| symbols.definition(&s, PROGRAM_MODULE))
}

pub fn describe(address: usize) -> Option<(*const u8, usize, Symbols)> {
    let program = locate()?;
    program.region.contains(address, 1).then(|| {
        let name: *const c_char = crate::program::getprogname();
        (name.cast(), program.region.start, program.symbols)
    })
}
