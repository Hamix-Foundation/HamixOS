const PAGE: usize = 0x1000;
const IMAGE_BASE: u64 = 0;
const EM_RISCV: u16 = 243;
const ET_DYN: u16 = 3;
const PT_LOAD: u32 = 1;
const PT_DYNAMIC: u32 = 2;
const DT_NULL: u64 = 0;
const DT_RELA: u64 = 7;
const DT_RELASZ: u64 = 8;
const DT_RELAENT: u64 = 9;
const R_RISCV_RELATIVE: u32 = 3;
const PE_RISCV64: u16 = 0x5064;
const SUBSYSTEM_EFI_APPLICATION: u16 = 10;

struct Segment {
    vaddr: usize,
    memsz: usize,
    filesz: usize,
    offset: usize,
    flags: u32,
}

fn rd<const N: usize>(b: &[u8], off: usize) -> Result<[u8; N], String> {
    off.checked_add(N)
        .and_then(|end| b.get(off..end))
        .map(|s| s.try_into().unwrap())
        .ok_or_else(|| format!("ELF truncated at {off:#x}"))
}

fn u16_at(b: &[u8], off: usize) -> Result<u16, String> {
    rd::<2>(b, off).map(u16::from_le_bytes)
}

fn u32_at(b: &[u8], off: usize) -> Result<u32, String> {
    rd::<4>(b, off).map(u32::from_le_bytes)
}

fn u64_at(b: &[u8], off: usize) -> Result<u64, String> {
    rd::<8>(b, off).map(u64::from_le_bytes)
}

fn usize_at(b: &[u8], off: usize) -> Result<usize, String> {
    usize::try_from(u64_at(b, off)?).map_err(|_| "ELF value too large".to_string())
}

fn segments(elf: &[u8]) -> Result<(Vec<Segment>, Option<Segment>), String> {
    let phoff = usize_at(elf, 32)?;
    let phentsize = u16_at(elf, 54)? as usize;
    let phnum = u16_at(elf, 56)? as usize;
    if phentsize != 56 {
        return Err("unexpected program header size".into());
    }
    let mut loads = Vec::new();
    let mut dynamic = None;
    for i in 0..phnum {
        let ph = phoff + i * phentsize;
        let s = Segment {
            flags: u32_at(elf, ph + 4)?,
            offset: usize_at(elf, ph + 8)?,
            vaddr: usize_at(elf, ph + 16)?,
            filesz: usize_at(elf, ph + 32)?,
            memsz: usize_at(elf, ph + 40)?,
        };
        if s.offset.checked_add(s.filesz).is_none_or(|e| e > elf.len()) || s.filesz > s.memsz {
            return Err("segment outside the file".into());
        }
        match u32_at(elf, ph)? {
            PT_LOAD if s.memsz > 0 => {
                if s.vaddr < PAGE || !s.vaddr.is_multiple_of(PAGE) || s.vaddr.checked_add(s.memsz).is_none() {
                    return Err(format!(
                        "segment at {:#x} is not page aligned above the headers",
                        s.vaddr
                    ));
                }
                loads.push(s);
            }
            PT_DYNAMIC => dynamic = Some(s),
            _ => {}
        }
    }
    loads.sort_by_key(|s| s.vaddr);
    for w in loads.windows(2) {
        if w[0].vaddr + w[0].memsz > w[1].vaddr {
            return Err("overlapping segments".into());
        }
    }
    Ok((loads, dynamic))
}

fn relocations(elf: &[u8], loads: &[Segment], dynamic: Option<Segment>) -> Result<Vec<(usize, u64)>, String> {
    let Some(d) = dynamic else { return Ok(Vec::new()) };
    let (mut rela, mut relasz, mut relaent) = (None, 0usize, 24usize);
    let mut off = d.offset;
    while off + 16 <= d.offset + d.filesz {
        let tag = u64_at(elf, off)?;
        let val = usize_at(elf, off + 8)?;
        match tag {
            DT_NULL => break,
            DT_RELA => rela = Some(val),
            DT_RELASZ => relasz = val,
            DT_RELAENT => relaent = val,
            _ => {}
        }
        off += 16;
    }
    let Some(rela) = rela else { return Ok(Vec::new()) };
    if relaent != 24 {
        return Err("unexpected RELA entry size".into());
    }
    let seg = loads
        .iter()
        .find(|s| rela >= s.vaddr && rela + relasz <= s.vaddr + s.filesz)
        .ok_or("relocations are not in a loaded segment")?;
    let base = seg.offset + (rela - seg.vaddr);
    let mut out = Vec::new();
    for i in 0..relasz / 24 {
        let e = base + i * 24;
        let offset = usize_at(elf, e)?;
        let kind = u64_at(elf, e + 8)? as u32;
        let addend = u64_at(elf, e + 16)?;
        if kind != R_RISCV_RELATIVE {
            return Err(format!("unsupported dynamic relocation type {kind}"));
        }
        out.push((offset, addend));
    }
    Ok(out)
}

fn reloc_section(relocs: &[(usize, u64)]) -> Vec<u8> {
    let mut offsets: Vec<usize> = relocs.iter().map(|r| r.0).collect();
    offsets.sort_unstable();
    let mut out = Vec::new();
    let mut i = 0;
    while i < offsets.len() {
        let page = offsets[i] & !(PAGE - 1);
        let mut entries: Vec<u16> = Vec::new();
        while i < offsets.len() && offsets[i] & !(PAGE - 1) == page {
            entries.push((10 << 12) | (offsets[i] & (PAGE - 1)) as u16);
            i += 1;
        }
        if entries.len() % 2 == 1 {
            entries.push(0);
        }
        out.extend_from_slice(&(page as u32).to_le_bytes());
        out.extend_from_slice(&((8 + entries.len() * 2) as u32).to_le_bytes());
        entries.iter().for_each(|e| out.extend_from_slice(&e.to_le_bytes()));
    }
    out
}

pub fn elf_to_efi(elf: &[u8]) -> Result<Vec<u8>, String> {
    if elf.get(..4) != Some(b"\x7fELF") || elf.get(4) != Some(&2) || elf.get(5) != Some(&1) {
        return Err("not a 64-bit little-endian ELF".into());
    }
    if u16_at(elf, 16)? != ET_DYN || u16_at(elf, 18)? != EM_RISCV {
        return Err("expected a RISC-V position-independent executable".into());
    }
    let entry = usize_at(elf, 24)?;
    let (loads, dynamic) = segments(elf)?;
    if loads.is_empty() {
        return Err("nothing to load".into());
    }
    let image_end = loads
        .iter()
        .map(|s| s.vaddr + s.memsz)
        .max()
        .unwrap()
        .next_multiple_of(PAGE);
    if !loads
        .iter()
        .any(|s| s.flags & 1 != 0 && (s.vaddr..s.vaddr + s.memsz).contains(&entry))
    {
        return Err("entry point is not in an executable segment".into());
    }
    let mut image = vec![0u8; image_end];
    for s in &loads {
        image[s.vaddr..s.vaddr + s.filesz].copy_from_slice(&elf[s.offset..s.offset + s.filesz]);
    }
    let relocs = relocations(elf, &loads, dynamic)?;
    for &(offset, addend) in &relocs {
        let at = image
            .get_mut(offset..offset + 8)
            .ok_or_else(|| format!("relocation at {offset:#x} outside the image"))?;
        at.copy_from_slice(&IMAGE_BASE.wrapping_add(addend).to_le_bytes());
    }
    let reloc = reloc_section(&relocs);
    let reloc_rva = image_end;
    let reloc_raw = reloc.len().max(1).next_multiple_of(PAGE);
    let size_of_image = reloc_rva + reloc_raw;

    let mut sections: Vec<([u8; 8], usize, usize, usize, u32)> = Vec::new();
    let (mut code, mut data) = (0usize, 0usize);
    for s in &loads {
        let raw = s.filesz.next_multiple_of(PAGE);
        let (name, flags) = if s.flags & 1 != 0 {
            code += raw;
            (*b".text\0\0\0", 0x6000_0020)
        } else if s.flags & 2 != 0 {
            data += raw;
            (*b".data\0\0\0", 0xc000_0040)
        } else {
            data += raw;
            (*b".rdata\0\0", 0x4000_0040)
        };
        sections.push((name, s.vaddr, s.memsz, raw, flags));
    }
    sections.push((*b".reloc\0\0", reloc_rva, reloc.len().max(1), reloc_raw, 0x4200_0040));
    let headers_len = 0x40 + 4 + 20 + 240 + sections.len() * 40;
    if headers_len > PAGE {
        return Err("too many sections".into());
    }

    let mut pe = Vec::with_capacity(size_of_image);
    pe.extend_from_slice(b"MZ");
    pe.resize(0x3c, 0);
    pe.extend_from_slice(&0x40u32.to_le_bytes());
    pe.extend_from_slice(b"PE\0\0");
    pe.extend_from_slice(&PE_RISCV64.to_le_bytes());
    pe.extend_from_slice(&(sections.len() as u16).to_le_bytes());
    pe.extend_from_slice(&[0; 12]);
    pe.extend_from_slice(&240u16.to_le_bytes());
    pe.extend_from_slice(&0x0022u16.to_le_bytes());
    pe.extend_from_slice(&0x20bu16.to_le_bytes());
    pe.extend_from_slice(&[0, 0]);
    pe.extend_from_slice(&(code as u32).to_le_bytes());
    pe.extend_from_slice(&(data as u32).to_le_bytes());
    pe.extend_from_slice(&0u32.to_le_bytes());
    pe.extend_from_slice(&(entry as u32).to_le_bytes());
    pe.extend_from_slice(&(loads[0].vaddr as u32).to_le_bytes());
    pe.extend_from_slice(&IMAGE_BASE.to_le_bytes());
    pe.extend_from_slice(&(PAGE as u32).to_le_bytes());
    pe.extend_from_slice(&(PAGE as u32).to_le_bytes());
    pe.extend_from_slice(&[0; 16]);
    pe.extend_from_slice(&(size_of_image as u32).to_le_bytes());
    pe.extend_from_slice(&(PAGE as u32).to_le_bytes());
    pe.extend_from_slice(&0u32.to_le_bytes());
    pe.extend_from_slice(&SUBSYSTEM_EFI_APPLICATION.to_le_bytes());
    pe.extend_from_slice(&0u16.to_le_bytes());
    for v in [0x10000u64, 0x10000, 0, 0] {
        pe.extend_from_slice(&v.to_le_bytes());
    }
    pe.extend_from_slice(&0u32.to_le_bytes());
    pe.extend_from_slice(&16u32.to_le_bytes());
    for i in 0..16 {
        let (rva, len) = if i == 5 { (reloc_rva, reloc.len()) } else { (0, 0) };
        pe.extend_from_slice(&(rva as u32).to_le_bytes());
        pe.extend_from_slice(&(len as u32).to_le_bytes());
    }
    for (name, rva, vsize, raw, flags) in &sections {
        pe.extend_from_slice(name);
        pe.extend_from_slice(&(*vsize as u32).to_le_bytes());
        pe.extend_from_slice(&(*rva as u32).to_le_bytes());
        pe.extend_from_slice(&(*raw as u32).to_le_bytes());
        pe.extend_from_slice(&(*rva as u32).to_le_bytes());
        pe.extend_from_slice(&[0; 12]);
        pe.extend_from_slice(&flags.to_le_bytes());
    }
    debug_assert_eq!(pe.len(), headers_len);
    pe.resize(PAGE, 0);
    for s in &loads {
        pe.resize(s.vaddr, 0);
        let raw = s.filesz.next_multiple_of(PAGE);
        let end = (s.vaddr + raw).min(image.len());
        pe.extend_from_slice(&image[s.vaddr..end]);
        pe.resize(s.vaddr + raw, 0);
    }
    pe.resize(reloc_rva, 0);
    pe.extend_from_slice(&reloc);
    pe.resize(size_of_image, 0);
    Ok(pe)
}
