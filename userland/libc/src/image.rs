use core::ffi::{c_char, c_int, c_ulong, c_void};
use core::slice;

use hxrt::space::PAGE_SIZE;

use crate::errno::{self, EINVAL, ENOENT, Errno};

#[repr(C)]
struct ElfHeader {
    ident: [u8; 16],
    kind: u16,
    machine: u16,
    version: u32,
    entry: usize,
    program_headers: usize,
    section_headers: usize,
    flags: u32,
    header_size: u16,
    program_header_size: u16,
    program_header_count: u16,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct ProgramHeader {
    pub(crate) kind: u32,
    pub(crate) flags: u32,
    pub(crate) offset: u64,
    pub(crate) vaddr: u64,
    paddr: u64,
    pub(crate) file_size: u64,
    pub(crate) memory_size: u64,
    pub(crate) align: u64,
}

unsafe extern "C" {
    static __ehdr_start: ElfHeader;
}

const PT_LOAD: u32 = 1;
const PT_PHDR: u32 = 6;
const PT_TLS: u32 = 7;
const PROGRAM_NAME: &core::ffi::CStr = c"";

struct Image {
    header: &'static ElfHeader,
    headers: &'static [ProgramHeader],
    bias: usize,
}

fn image() -> Image {
    let header: &'static ElfHeader = unsafe { &__ehdr_start };
    let base = header as *const ElfHeader as usize;
    let table = base + header.program_headers;
    let headers =
        unsafe { slice::from_raw_parts(table as *const ProgramHeader, usize::from(header.program_header_count)) };
    let bias = headers
        .iter()
        .find_map(|h| match h.kind {
            PT_PHDR => Some(table.wrapping_sub(h.vaddr as usize)),
            PT_LOAD if h.offset == 0 => Some(base.wrapping_sub(h.vaddr as usize)),
            _ => None,
        })
        .unwrap_or(base);
    Image { header, headers, bias }
}

#[repr(C)]
pub struct PhdrInfo {
    pub(crate) address: usize,
    pub(crate) name: *const c_char,
    pub(crate) headers: *const ProgramHeader,
    pub(crate) count: u16,
    pub(crate) adds: u64,
    pub(crate) subs: u64,
    pub(crate) tls_module: usize,
    pub(crate) tls_data: *mut c_void,
}

pub type PhdrCallback = unsafe extern "C" fn(*mut PhdrInfo, usize, *mut c_void) -> c_int;

#[unsafe(no_mangle)]
pub unsafe extern "C" fn dl_iterate_phdr(callback: PhdrCallback, data: *mut c_void) -> c_int {
    let image = image();
    let loaded = crate::dynamic::loaded_images();
    let mut info = PhdrInfo {
        address: image.bias,
        name: PROGRAM_NAME.as_ptr(),
        headers: image.headers.as_ptr(),
        count: image.header.program_header_count,
        adds: 1 + loaded.len() as u64,
        subs: 0,
        tls_module: usize::from(image.headers.iter().any(|h| h.kind == PT_TLS)),
        tls_data: core::ptr::null_mut(),
    };
    let first = unsafe { callback(&mut info, size_of::<PhdrInfo>(), data) };
    loaded.into_iter().fold(first, |status, mut info| match status {
        0 => unsafe { callback(&mut info, size_of::<PhdrInfo>(), data) },
        stopped => stopped,
    })
}

pub const AT_PHDR: c_ulong = 3;
pub const AT_PHENT: c_ulong = 4;
pub const AT_PHNUM: c_ulong = 5;
pub const AT_PAGESZ: c_ulong = 6;
pub const AT_BASE: c_ulong = 7;
pub const AT_ENTRY: c_ulong = 9;
pub const AT_HWCAP: c_ulong = 16;

#[cfg(target_arch = "aarch64")]
fn hardware_capabilities() -> usize {
    use hxrt::cpu;

    const FP: usize = 1 << 0;
    const ASIMD: usize = 1 << 1;
    const OPTIONAL: [(u64, usize); 8] = [
        (cpu::ARM_AES, 1 << 3),
        (cpu::ARM_PMULL, 1 << 4),
        (cpu::ARM_SHA1, 1 << 5),
        (cpu::ARM_SHA2, 1 << 6),
        (cpu::ARM_CRC32, 1 << 7),
        (cpu::ARM_ATOMICS, 1 << 8),
        (cpu::ARM_SHA3, 1 << 17),
        (cpu::ARM_SHA512, 1 << 21),
    ];
    let present = cpu::features();
    OPTIONAL
        .into_iter()
        .filter(|(feature, _)| present & feature != 0)
        .fold(FP | ASIMD, |all, (_, bit)| all | bit)
}

#[cfg(not(target_arch = "aarch64"))]
fn hardware_capabilities() -> usize {
    0
}

fn auxiliary(kind: c_ulong) -> Option<usize> {
    let image = image();
    Some(match kind {
        AT_PHDR => image.headers.as_ptr() as usize,
        AT_PHENT => usize::from(image.header.program_header_size),
        AT_PHNUM => usize::from(image.header.program_header_count),
        AT_PAGESZ => PAGE_SIZE,
        AT_BASE => 0,
        AT_HWCAP => hardware_capabilities(),
        AT_ENTRY => image.header.entry.wrapping_add(image.bias),
        _ => return None,
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn getauxval(kind: c_ulong) -> c_ulong {
    match auxiliary(kind) {
        Some(value) => value as c_ulong,
        None => {
            errno::set(Errno(ENOENT));
            0
        }
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn elf_aux_info(kind: c_int, out: *mut c_void, size: c_int) -> c_int {
    let Some(value) = c_ulong::try_from(kind).ok().and_then(auxiliary) else {
        return ENOENT;
    };
    if out.is_null() {
        return EINVAL;
    }
    if size == size_of::<c_ulong>() as c_int {
        unsafe { out.cast::<c_ulong>().write_unaligned(value as c_ulong) };
        return 0;
    }
    match c_int::try_from(value) {
        Ok(value) if size == size_of::<c_int>() as c_int => {
            unsafe { out.cast::<c_int>().write_unaligned(value) };
            0
        }
        _ => EINVAL,
    }
}
