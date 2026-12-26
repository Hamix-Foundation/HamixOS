use crate::error::Error;

pub const MAX_KERNEL: u64 = 256 << 20;

pub struct Kernel {
    pub entry: u64,
    pub base: u64,
    pub loaded_at: u64,
    pub size: usize,
}

#[cfg(target_arch = "x86_64")]
fn u16_at(b: &[u8], off: usize) -> Option<u16> {
    Some(u16::from_le_bytes(b.get(off..off.checked_add(2)?)?.try_into().ok()?))
}

#[cfg(target_arch = "x86_64")]
fn u32_at(b: &[u8], off: usize) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(off..off.checked_add(4)?)?.try_into().ok()?))
}

fn u64_at(b: &[u8], off: usize) -> Option<u64> {
    Some(u64::from_le_bytes(b.get(off..off.checked_add(8)?)?.try_into().ok()?))
}

#[cfg(target_arch = "x86_64")]
mod elf {
    use super::*;
    use crate::platform::{self, PAGE};
    use microhx_boot::{Entry64, LOW_LIMIT, NOTE_ENTRY64, NOTE_NAME, VERSION};

    const PT_LOAD: u32 = 1;
    const PT_NOTE: u32 = 4;
    const PHENT: usize = 56;
    const MAX_PHDRS: usize = 64;

    struct Segment {
        offset: usize,
        filesz: usize,
        memsz: u64,
        paddr: u64,
    }

    fn bad(what: &'static str) -> Error {
        Error::Kernel(what)
    }

    fn segment(file: &[u8], ph: usize) -> Option<(u32, Segment)> {
        let kind = u32_at(file, ph)?;
        let offset = usize::try_from(u64_at(file, ph + 8)?).ok()?;
        let paddr = u64_at(file, ph + 24)?;
        let filesz = usize::try_from(u64_at(file, ph + 32)?).ok()?;
        let memsz = u64_at(file, ph + 40)?;
        Some((
            kind,
            Segment {
                offset,
                filesz,
                memsz,
                paddr,
            },
        ))
    }

    fn note_entry(desc: &[u8]) -> Option<Entry64> {
        let mut off = 0;
        while off + 12 <= desc.len() {
            let namesz = u32_at(desc, off)? as usize;
            let descsz = u32_at(desc, off + 4)? as usize;
            let kind = u32_at(desc, off + 8)?;
            let name_at = off + 12;
            let desc_at = name_at.checked_add(namesz.next_multiple_of(4))?;
            let next = desc_at.checked_add(descsz.next_multiple_of(4))?;
            if next > desc.len() {
                return None;
            }
            if kind == NOTE_ENTRY64 && desc.get(name_at..name_at + namesz) == Some(&NOTE_NAME[..]) && descsz >= 16 {
                return Some(Entry64 {
                    version: u32_at(desc, desc_at)?,
                    reserved: u32_at(desc, desc_at + 4)?,
                    entry: u64_at(desc, desc_at + 8)?,
                });
            }
            off = next;
        }
        None
    }

    pub fn load(file: &[u8]) -> Result<Kernel, Error> {
        if file.get(..4) != Some(b"\x7fELF") || file.get(4) != Some(&2) || file.get(5) != Some(&1) {
            return Err(bad("kernel is not a 64-bit little-endian ELF"));
        }
        if u16_at(file, 18) != Some(62) {
            return Err(bad("kernel is not an x86_64 ELF"));
        }
        let phoff = usize::try_from(u64_at(file, 32).ok_or(bad("truncated ELF header"))?).map_err(|_| bad("phoff"))?;
        let phentsize = u16_at(file, 54).ok_or(bad("truncated ELF header"))? as usize;
        let phnum = u16_at(file, 56).ok_or(bad("truncated ELF header"))? as usize;
        if phentsize != PHENT || phnum == 0 || phnum > MAX_PHDRS {
            return Err(bad("unexpected program headers"));
        }
        let table_end = phoff.checked_add(phnum * PHENT).ok_or(bad("program headers"))?;
        if table_end > file.len() {
            return Err(bad("program headers past the end of the file"));
        }
        let mut lo = u64::MAX;
        let mut hi = 0u64;
        let mut entry = None;
        for i in 0..phnum {
            let (kind, s) = segment(file, phoff + i * PHENT).ok_or(bad("program header"))?;
            let file_end = s.offset.checked_add(s.filesz).ok_or(bad("segment"))?;
            if file_end > file.len() {
                return Err(bad("segment past the end of the file"));
            }
            match kind {
                PT_LOAD => {
                    if s.filesz as u64 > s.memsz {
                        return Err(bad("segment file size exceeds memory size"));
                    }
                    if s.memsz != 0 {
                        let end = s.paddr.checked_add(s.memsz).ok_or(bad("segment"))?;
                        lo = lo.min(s.paddr);
                        hi = hi.max(end);
                    }
                }
                PT_NOTE if entry.is_none() => entry = note_entry(&file[s.offset..file_end]),
                _ => {}
            }
        }
        let entry = entry.ok_or(bad("kernel has no MicroHX entry note"))?;
        if entry.version != VERSION {
            return Err(bad("kernel speaks another MicroHX boot protocol version"));
        }
        if lo == u64::MAX {
            return Err(bad("kernel has nothing to load"));
        }
        let lo = lo & !(PAGE as u64 - 1);
        if hi > LOW_LIMIT || hi - lo > MAX_KERNEL || lo == 0 {
            return Err(bad("kernel load range is not below 4 GiB"));
        }
        if !(lo..hi).contains(&entry.entry) {
            return Err(bad("kernel entry is outside the loaded image"));
        }
        let size = (hi - lo) as usize;
        let loaded_at = platform::allocate_image(lo, size).inspect_err(|_| {
            crate::println!("hxboot: physical range {lo:#x}..{hi:#x} for the kernel is busy");
        })?;
        let image = unsafe { core::slice::from_raw_parts_mut(loaded_at as *mut u8, platform::pages_for(size) * PAGE) };
        image.fill(0);
        for i in 0..phnum {
            let (kind, s) = segment(file, phoff + i * PHENT).ok_or(bad("program header"))?;
            if kind == PT_LOAD && s.filesz != 0 {
                let at = (s.paddr - lo) as usize;
                image[at..at + s.filesz].copy_from_slice(&file[s.offset..s.offset + s.filesz]);
            }
        }
        let kernel = Kernel {
            entry: entry.entry,
            base: lo,
            loaded_at,
            size,
        };
        if kernel.loaded_at != kernel.base {
            crate::println!(
                "hxboot: the firmware uses {:#x}, moving the kernel there on exit",
                kernel.base
            );
        }
        Ok(kernel)
    }
}

#[cfg(not(target_arch = "x86_64"))]
mod image {
    use super::*;
    use crate::platform::{self, PAGE};
    use microhx_boot::IMAGE_MARKER;

    const ALIGN: usize = 2 << 20;

    #[cfg(target_arch = "aarch64")]
    const SIGNATURE: (usize, &[u8]) = (56, b"ARM\x64");
    #[cfg(target_arch = "aarch64")]
    const MARKER_AT: usize = 32;
    #[cfg(target_arch = "riscv64")]
    const SIGNATURE: (usize, &[u8]) = (56, b"RSC\x05");
    #[cfg(target_arch = "riscv64")]
    const MARKER_AT: usize = 40;

    pub fn load(file: &[u8]) -> Result<Kernel, Error> {
        let (at, magic) = SIGNATURE;
        if file.len() < 64 || file.get(at..at + magic.len()) != Some(magic) {
            return Err(Error::Kernel("kernel is not a boot Image for this architecture"));
        }
        if u64_at(file, MARKER_AT) != Some(IMAGE_MARKER) {
            return Err(Error::Kernel("kernel does not speak the MicroHX boot protocol"));
        }
        let text_offset = u64_at(file, 8).ok_or(Error::Kernel("header"))?;
        let image_size = u64_at(file, 16).ok_or(Error::Kernel("header"))?;
        let image_size = if image_size == 0 { file.len() as u64 } else { image_size };
        if image_size > MAX_KERNEL || text_offset >= ALIGN as u64 {
            return Err(Error::Kernel("kernel image size is out of range"));
        }
        let (code, padding) = file.split_at(file.len().min(image_size as usize));
        if padding.iter().any(|&byte| byte != 0) {
            return Err(Error::Kernel("kernel file is longer than its header says"));
        }
        if !text_offset.is_multiple_of(PAGE as u64) {
            return Err(Error::Kernel("kernel text offset is not page aligned"));
        }
        let size = (text_offset + image_size) as usize;
        let base = platform::allocate_code(size, ALIGN)?;
        let image = unsafe { core::slice::from_raw_parts_mut(base as *mut u8, platform::pages_for(size) * PAGE) };
        image.fill(0);
        let start = text_offset as usize;
        image[start..start + code.len()].copy_from_slice(code);
        Ok(Kernel {
            entry: base + text_offset,
            base,
            loaded_at: base,
            size,
        })
    }
}

#[cfg(target_arch = "x86_64")]
pub use elf::load;
#[cfg(not(target_arch = "x86_64"))]
pub use image::load;
