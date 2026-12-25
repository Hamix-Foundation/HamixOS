use std::fs::File;
use std::io::{Seek, SeekFrom, Write};
use std::path::Path;

const BLOCK: usize = 2048;
const SECTOR: usize = 512;
const SECTORS_PER_BLOCK: u32 = (BLOCK / SECTOR) as u32;
const PRIMARY_BLOCK: u32 = 16;
const BOOT_RECORD_BLOCK: u32 = 17;
const TERMINATOR_BLOCK: u32 = 18;
const CATALOG_BLOCK: u32 = 19;
const LITTLE_PATH_BLOCK: u32 = 20;
const BIG_PATH_BLOCK: u32 = 21;
const ROOT_BLOCK: u32 = 22;
const FIRST_FILE_BLOCK: u32 = 23;
const VOLUME_ID: &str = "HAMIXOS";
const DESCRIPTOR_ID: &[u8; 5] = b"CD001";
const BOOT_SYSTEM: &[u8] = b"EL TORITO SPECIFICATION";
const DIRECTORY_FLAG: u8 = 2;
const PLATFORM_BIOS: u8 = 0;
const PLATFORM_UEFI: u8 = 0xef;
const BOOTABLE: u8 = 0x88;
const LAST_SECTION: u8 = 0x91;
const BIOS_LOAD_SECTORS: u16 = SECTORS_PER_BLOCK as u16;
const UEFI_WHOLE_IMAGE: u16 = 0;
const MBR_CODE_BYTES: usize = 440;
const STAGE2_LBA_AT: usize = 432;
const BLOCK_SHIFT_AT: usize = 436;
const DISK_ID: u32 = 0x4858_4f53;
const ESP_KIND: u8 = 0xef;
const ACTIVE: u8 = 0x80;
const FAR_CHS: [u8; 3] = [0xfe, 0xff, 0xff];
const UNSPECIFIED_DATE: &[u8; 17] = b"0000000000000000\0";

fn both16(value: u16) -> [u8; 4] {
    let (l, b) = (value.to_le_bytes(), value.to_be_bytes());
    [l[0], l[1], b[0], b[1]]
}

fn both32(value: u32) -> [u8; 8] {
    let (l, b) = (value.to_le_bytes(), value.to_be_bytes());
    [l[0], l[1], l[2], l[3], b[0], b[1], b[2], b[3]]
}

fn put(block: &mut [u8], at: usize, bytes: &[u8]) {
    block[at..at + bytes.len()].copy_from_slice(bytes);
}

fn put_text(block: &mut [u8], at: usize, width: usize, text: &str) {
    block[at..at + width].fill(b' ');
    put(block, at, text.as_bytes());
}

fn directory_record(name: &[u8], extent: u32, bytes: u32, flags: u8) -> Vec<u8> {
    let mut record = vec![0u8; (33 + name.len()).next_multiple_of(2)];
    record[0] = record.len() as u8;
    put(&mut record, 2, &both32(extent));
    put(&mut record, 10, &both32(bytes));
    record[25] = flags;
    put(&mut record, 28, &both16(1));
    record[32] = name.len() as u8;
    put(&mut record, 33, name);
    record
}

fn own_directory(name: u8) -> Vec<u8> {
    directory_record(&[name], ROOT_BLOCK, BLOCK as u32, DIRECTORY_FLAG)
}

fn path_table(extent: [u8; 4], parent: [u8; 2]) -> Vec<u8> {
    let mut table = vec![1, 0];
    table.extend(extent);
    table.extend(parent);
    table.extend([0, 0]);
    table
}

fn descriptor(kind: u8) -> Vec<u8> {
    let mut block = vec![0u8; BLOCK];
    block[0] = kind;
    put(&mut block, 1, DESCRIPTOR_ID);
    block[6] = 1;
    block
}

fn primary(blocks: u32) -> Vec<u8> {
    let mut d = descriptor(1);
    put_text(&mut d, 8, 32, "");
    put_text(&mut d, 40, 32, VOLUME_ID);
    put(&mut d, 80, &both32(blocks));
    put(&mut d, 120, &both16(1));
    put(&mut d, 124, &both16(1));
    put(&mut d, 128, &both16(BLOCK as u16));
    put(&mut d, 132, &both32(path_table([0; 4], [0; 2]).len() as u32));
    put(&mut d, 140, &LITTLE_PATH_BLOCK.to_le_bytes());
    put(&mut d, 148, &BIG_PATH_BLOCK.to_be_bytes());
    put(&mut d, 156, &own_directory(0));
    put_text(&mut d, 190, 623, "");
    for at in [813, 830, 847, 864] {
        put(&mut d, at, UNSPECIFIED_DATE);
    }
    d[881] = 1;
    d
}

fn boot_record() -> Vec<u8> {
    let mut d = descriptor(0);
    put(&mut d, 7, BOOT_SYSTEM);
    put(&mut d, 71, &CATALOG_BLOCK.to_le_bytes());
    d
}

fn boot_entry(extent: u32, sectors: u16) -> [u8; 32] {
    let mut entry = [0u8; 32];
    entry[0] = BOOTABLE;
    put(&mut entry, 6, &sectors.to_le_bytes());
    put(&mut entry, 8, &extent.to_le_bytes());
    entry
}

fn word_sum(bytes: &[u8]) -> u16 {
    let (words, _) = bytes.as_chunks::<2>();
    words
        .iter()
        .fold(0, |sum, &word| sum.wrapping_add(u16::from_le_bytes(word)))
}

fn catalog(bios: Option<u32>, uefi: u32) -> Vec<u8> {
    let mut validation = [0u8; 32];
    validation[0] = 1;
    validation[1] = if bios.is_some() { PLATFORM_BIOS } else { PLATFORM_UEFI };
    put(&mut validation, 4, VOLUME_ID.as_bytes());
    put(&mut validation, 30, &[0x55, 0xaa]);
    let sum = word_sum(&validation);
    put(&mut validation, 28, &sum.wrapping_neg().to_le_bytes());
    let mut block = validation.to_vec();
    if let Some(extent) = bios {
        block.extend(boot_entry(extent, BIOS_LOAD_SECTORS));
        let mut section = [0u8; 32];
        put(&mut section, 0, &[LAST_SECTION, PLATFORM_UEFI, 1, 0]);
        block.extend(section);
    }
    block.extend(boot_entry(uefi, UEFI_WHOLE_IMAGE));
    block
}

fn stage1(loader: &[u8], stage2: u32, block_shift: u8) -> Vec<u8> {
    let mut code = loader[..SECTOR].to_vec();
    put(&mut code, STAGE2_LBA_AT, &stage2.to_le_bytes());
    code[BLOCK_SHIFT_AT] = block_shift;
    code
}

fn cd_loader(loader: &[u8], extent: u32) -> Vec<u8> {
    let mut image = stage1(loader, extent + 1, SECTORS_PER_BLOCK.trailing_zeros() as u8);
    image.resize(BLOCK, 0);
    image.extend(&loader[SECTOR..]);
    image.resize(image.len().next_multiple_of(BLOCK), 0);
    image
}

fn hybrid_mbr(loader: Option<(&[u8], u32)>, esp: u32, blocks: u32) -> Vec<u8> {
    let mut mbr = match loader {
        Some((code, extent)) => stage1(code, (extent + 1) * SECTORS_PER_BLOCK, 0),
        None => vec![0u8; SECTOR],
    };
    mbr[MBR_CODE_BYTES..].fill(0);
    put(&mut mbr, MBR_CODE_BYTES, &DISK_ID.to_le_bytes());
    let mut entry = [0u8; 16];
    entry[0] = ACTIVE;
    put(&mut entry, 1, &FAR_CHS);
    entry[4] = ESP_KIND;
    put(&mut entry, 5, &FAR_CHS);
    put(&mut entry, 8, &(esp * SECTORS_PER_BLOCK).to_le_bytes());
    put(&mut entry, 12, &((blocks - esp) * SECTORS_PER_BLOCK).to_le_bytes());
    put(&mut mbr, 446, &entry);
    put(&mut mbr, 510, &[0x55, 0xaa]);
    mbr
}

pub fn write(out: &Path, esp: &Path, bios_loader: Option<&[u8]>) -> Result<(), String> {
    let failed = |e: std::io::Error| format!("{}: {e}", out.display());
    if bios_loader.is_some_and(|code| code.len() <= SECTOR || code[MBR_CODE_BYTES..SECTOR].iter().any(|&b| b != 0)) {
        return Err("hxboot-bios has no room for a partition table".into());
    }
    let esp_bytes = std::fs::metadata(esp)
        .map_err(|e| format!("{}: {e}", esp.display()))?
        .len();
    let esp_size = u32::try_from(esp_bytes).map_err(|_| "the boot image is larger than 4 GiB".to_string())?;
    let bios = bios_loader.map(|code| (cd_loader(code, FIRST_FILE_BLOCK), FIRST_FILE_BLOCK));
    let esp_block = FIRST_FILE_BLOCK + bios.as_ref().map_or(0, |(image, _)| (image.len() / BLOCK) as u32);
    let blocks = esp_block + esp_size.div_ceil(BLOCK as u32);

    let mut root = [own_directory(0), own_directory(1)].concat();
    root.extend(directory_record(b"EFI.IMG;1", esp_block, esp_size, 0));
    if let Some((image, extent)) = &bios {
        root.extend(directory_record(b"HXBOOT.BIN;1", *extent, image.len() as u32, 0));
    }
    let mut pieces = vec![
        (
            0,
            hybrid_mbr(bios_loader.zip(Some(FIRST_FILE_BLOCK)), esp_block, blocks),
        ),
        (PRIMARY_BLOCK, primary(blocks)),
        (BOOT_RECORD_BLOCK, boot_record()),
        (TERMINATOR_BLOCK, descriptor(0xff)),
        (
            CATALOG_BLOCK,
            catalog(bios.as_ref().map(|(_, extent)| *extent), esp_block),
        ),
        (
            LITTLE_PATH_BLOCK,
            path_table(ROOT_BLOCK.to_le_bytes(), 1u16.to_le_bytes()),
        ),
        (BIG_PATH_BLOCK, path_table(ROOT_BLOCK.to_be_bytes(), 1u16.to_be_bytes())),
        (ROOT_BLOCK, root),
    ];
    pieces.extend(bios.map(|(image, extent)| (extent, image)));

    let mut iso = File::create(out).map_err(failed)?;
    for (block, bytes) in pieces {
        iso.seek(SeekFrom::Start(u64::from(block) * BLOCK as u64))
            .map_err(failed)?;
        iso.write_all(&bytes).map_err(failed)?;
    }
    iso.seek(SeekFrom::Start(u64::from(esp_block) * BLOCK as u64))
        .map_err(failed)?;
    let mut image = File::open(esp).map_err(|e| format!("{}: {e}", esp.display()))?;
    std::io::copy(&mut image, &mut iso).map_err(failed)?;
    iso.set_len(u64::from(blocks) * BLOCK as u64).map_err(failed)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn word(bytes: &[u8], at: usize) -> u32 {
        u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap())
    }

    fn sample(name: &str, bios: bool) -> Vec<u8> {
        let dir = std::env::temp_dir().join(format!("hamix-iso-{}-{name}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (esp, out) = (dir.join("esp"), dir.join("iso"));
        std::fs::write(&esp, vec![0xe5u8; 5000]).unwrap();
        let mut loader = vec![0x90u8; 3000];
        loader[MBR_CODE_BYTES..SECTOR].fill(0);
        loader[SECTOR..].fill(0x77);
        write(&out, &esp, bios.then_some(&loader[..])).unwrap();
        let iso = std::fs::read(&out).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
        iso
    }

    #[test]
    fn both_firmwares_find_their_image() {
        let iso = sample("both", true);
        let boot = &iso[BOOT_RECORD_BLOCK as usize * BLOCK..];
        assert_eq!(&boot[7..30], BOOT_SYSTEM);
        let catalog = &iso[word(boot, 71) as usize * BLOCK..][..BLOCK];
        let sum = word_sum(&catalog[..32]);
        assert_eq!(sum, 0);
        let bios = word(catalog, 40) as usize * BLOCK;
        assert_eq!(word(&iso, bios + STAGE2_LBA_AT) as usize * BLOCK, bios + BLOCK);
        assert_eq!(iso[bios + BLOCK_SHIFT_AT], 2);
        assert_eq!(iso[bios + BLOCK], 0x77);
        assert_eq!((catalog[64], catalog[65]), (LAST_SECTION, PLATFORM_UEFI));
        assert_eq!(iso[word(catalog, 104) as usize * BLOCK], 0xe5);
    }

    #[test]
    fn the_same_image_boots_from_a_disk() {
        let iso = sample("disk", true);
        assert_eq!(iso[510..512], [0x55, 0xaa]);
        assert_eq!(iso[word(&iso, STAGE2_LBA_AT) as usize * SECTOR], 0x77);
        assert_eq!(iso[BLOCK_SHIFT_AT], 0);
        assert_eq!((iso[446], iso[450]), (ACTIVE, ESP_KIND));
        let (start, sectors) = (word(&iso, 454) as usize, word(&iso, 458) as usize);
        assert_eq!(iso[start * SECTOR], 0xe5);
        assert_eq!((start + sectors) * SECTOR, iso.len());
    }

    #[test]
    fn without_a_bios_loader_only_uefi_is_offered() {
        let iso = sample("uefi", false);
        let catalog = &iso[CATALOG_BLOCK as usize * BLOCK..];
        assert_eq!(catalog[1], PLATFORM_UEFI);
        assert_eq!(iso[word(catalog, 40) as usize * BLOCK], 0xe5);
        assert!(iso[..MBR_CODE_BYTES].iter().all(|&b| b == 0));
    }
}
