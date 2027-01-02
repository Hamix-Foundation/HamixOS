use std::cell::RefCell;
use std::path::PathBuf;
use std::process::Command;
use std::rc::Rc;

use hxfs_volume::{BLOCK, Disk, DiskError};
use hxslots::fat::Fat;
use hxslots::{Part, Slot, SlotError, Slots};

const FIRST_SECTOR: u64 = 32768;
const PARTITION_BYTES: usize = 40 << 20;
const KERNEL: usize = 1 << 20;
const INITRD: usize = 5 << 20;
const MENU: usize = 16 << 10;

#[derive(Clone)]
struct Memory {
    bytes: Rc<RefCell<Vec<u8>>>,
    writes_left: Rc<RefCell<usize>>,
}

impl Disk for Memory {
    fn blocks(&self) -> u64 {
        (self.bytes.borrow().len() / BLOCK) as u64
    }

    fn read(&mut self, first: u64, out: &mut [u8]) -> Result<(), DiskError> {
        let at = first as usize * BLOCK;
        let bytes = self.bytes.borrow();
        out.copy_from_slice(bytes.get(at..at + out.len()).ok_or(DiskError::OutOfRange)?);
        Ok(())
    }

    fn write(&mut self, first: u64, data: &[u8]) -> Result<(), DiskError> {
        let mut left = self.writes_left.borrow_mut();
        *left = left.checked_sub(1).ok_or(DiskError::Io)?;
        let at = first as usize * BLOCK;
        let mut bytes = self.bytes.borrow_mut();
        let place = bytes.get_mut(at..at + data.len()).ok_or(DiskError::OutOfRange)?;
        place.copy_from_slice(data);
        Ok(())
    }

    fn flush(&mut self) -> Result<(), DiskError> {
        Ok(())
    }
}

struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn tool(name: &str, args: &[&str]) {
    let status = Command::new(name)
        .env("MTOOLS_SKIP_CHECK", "1")
        .args(args)
        .output()
        .unwrap();
    assert!(
        status.status.success(),
        "{name}: {}",
        String::from_utf8_lossy(&status.stderr)
    );
}

fn pattern(seed: u8, length: usize) -> Vec<u8> {
    (0..length).map(|i| (i * 31 + i / 509) as u8 ^ seed).collect()
}

fn menu(text: &str) -> Vec<u8> {
    let mut bytes = text.as_bytes().to_vec();
    bytes.resize(MENU, b'\n');
    bytes
}

fn disk(name: &str) -> Memory {
    let dir = Scratch(std::env::temp_dir().join(format!("hxslots-{}-{name}", std::process::id())));
    let files = dir.0.join("files/boot");
    for (slot, seed) in [("a", 1), ("b", 2)] {
        std::fs::create_dir_all(files.join(slot)).unwrap();
        std::fs::write(files.join(slot).join("microhx"), pattern(seed, KERNEL)).unwrap();
        std::fs::write(files.join(slot).join("initrd"), pattern(seed + 2, INITRD)).unwrap();
        std::fs::write(files.join(slot).join("hxboot.cfg"), menu(&format!("title {slot}\n"))).unwrap();
    }
    std::fs::write(files.join("active"), [b'a'; 1]).unwrap();
    let image = dir.0.join("fat.img");
    std::fs::File::create(&image)
        .unwrap()
        .set_len(PARTITION_BYTES as u64)
        .unwrap();
    let image_name = image.to_str().unwrap();
    tool("mkfs.fat", &["-F", "32", "-s", "1", image_name]);
    tool("mcopy", &["-s", "-i", image_name, files.to_str().unwrap(), "::/"]);
    let start = FIRST_SECTOR as usize * 512;
    let mut bytes = vec![0; start];
    bytes[446 + 4] = 0xef;
    bytes[446 + 8..446 + 12].copy_from_slice(&(FIRST_SECTOR as u32).to_le_bytes());
    bytes[446 + 12..446 + 16].copy_from_slice(&((PARTITION_BYTES / 512) as u32).to_le_bytes());
    bytes[510..512].copy_from_slice(&[0x55, 0xaa]);
    bytes.extend(std::fs::read(&image).unwrap());
    Memory {
        bytes: Rc::new(RefCell::new(bytes)),
        writes_left: Rc::new(RefCell::new(usize::MAX)),
    }
}

fn whole(slots: &mut Slots<Memory>, slot: Slot, part: Part) -> Vec<u8> {
    let mut bytes = vec![0; slots.capacity(slot, part) as usize];
    slots.read(slot, part, 0, &mut bytes).unwrap();
    bytes
}

fn install(slots: &mut Slots<Memory>, kernel: &[u8], text: &str) -> Result<Slot, SlotError> {
    for (part, data) in [(Part::Kernel, kernel), (Part::Menu, text.as_bytes())] {
        for (i, chunk) in data.chunks(65536).enumerate() {
            slots.write_spare(part, i as u64 * 65536, chunk)?;
        }
        slots.finish_spare(part, data.len() as u64)?;
    }
    slots.switch()
}

#[test]
fn reads_what_mtools_wrote() {
    let mut slots = Slots::find(disk("read")).unwrap();
    assert_eq!(slots.active(), Slot::A);
    assert_eq!(whole(&mut slots, Slot::A, Part::Kernel), pattern(1, KERNEL));
    assert_eq!(whole(&mut slots, Slot::B, Part::Initrd), pattern(4, INITRD));
    let mut middle = [0; 1000];
    slots.read(Slot::B, Part::Initrd, 777_777, &mut middle).unwrap();
    assert_eq!(middle[..], pattern(4, INITRD)[777_777..778_777]);
}

#[test]
fn an_update_leaves_the_running_slot_alone() {
    let memory = disk("update");
    let mut slots = Slots::find(memory.clone()).unwrap();
    let kernel = pattern(9, KERNEL / 2 + 77);
    assert_eq!(install(&mut slots, &kernel, "title new\n"), Ok(Slot::B));
    let mut again = Slots::find(memory).unwrap();
    assert_eq!(again.active(), Slot::B);
    assert_eq!(whole(&mut again, Slot::B, Part::Kernel)[..kernel.len()], kernel);
    assert_eq!(whole(&mut again, Slot::B, Part::Menu), menu("title new\n"));
    assert_eq!(whole(&mut again, Slot::A, Part::Kernel), pattern(1, KERNEL));
    assert_eq!(whole(&mut again, Slot::A, Part::Initrd), pattern(3, INITRD));
    assert_eq!(whole(&mut again, Slot::A, Part::Menu), menu("title a\n"));
}

#[test]
fn losing_power_at_any_write_keeps_a_working_slot() {
    let kernel = pattern(9, 200_000);
    for writes in 0..8 {
        let memory = disk(&format!("power-{writes}"));
        *memory.writes_left.borrow_mut() = writes;
        let done = install(&mut Slots::find(memory.clone()).unwrap(), &kernel, "title new\n");
        *memory.writes_left.borrow_mut() = usize::MAX;
        let mut slots = Slots::find(memory).unwrap();
        match done {
            Ok(_) => assert_eq!(slots.active(), Slot::B),
            Err(_) => {
                assert_eq!(slots.active(), Slot::A);
                assert_eq!(whole(&mut slots, Slot::A, Part::Kernel), pattern(1, KERNEL));
            }
        }
    }
}

#[test]
fn refuses_what_does_not_fit_or_was_never_written() {
    let memory = disk("refuse");
    let mut slots = Slots::find(memory.clone()).unwrap();
    let large = pattern(5, 65536);
    let end = KERNEL as u64;
    assert_eq!(
        slots.write_spare(Part::Kernel, end - 1, &large),
        Err(SlotError::TooLarge(Part::Kernel))
    );
    assert_eq!(
        slots.write_spare(Part::Kernel, u64::MAX, &large),
        Err(SlotError::TooLarge(Part::Kernel))
    );
    slots.write_spare(Part::Menu, 0, &[0; 512]).unwrap();
    assert_eq!(slots.switch(), Err(SlotError::NotWritten(Part::Menu)));
}

#[test]
fn garbage_is_an_error_and_not_a_panic() {
    let memory = disk("garbage");
    let start = FIRST_SECTOR as usize * 512;
    let original = memory.bytes.borrow().clone();
    let mut state = 0x1234_5678_9abc_def0u64;
    for _ in 0..300 {
        let mut bytes = original.clone();
        for _ in 0..24 {
            state = state.wrapping_mul(0x5851_f42d_4c95_7f2d).wrapping_add(1);
            let at = start + (state >> 33) as usize % (700 * 1024);
            bytes[if state & 7 < 3 {
                start + (state >> 40) as usize % 64
            } else {
                at
            }] = state as u8;
        }
        *memory.bytes.borrow_mut() = bytes;
        if let Ok(mut fat) = Fat::open(memory.clone(), FIRST_SECTOR) {
            let _ = fat.file("boot/a/microhx");
        }
        let _ = Slots::find(memory.clone());
    }
}
