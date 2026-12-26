use alloc::vec;
use alloc::vec::Vec;

use hxfs_volume::Disk;

use crate::fat::{Fat, FatError, File, SECTOR};

const MARKER: &str = "boot/active";
const PARTITION_TABLE_AT: usize = 446;
const PARTITION_ENTRY: usize = 16;
const PARTITIONS: usize = 4;
const KIND_AT: usize = 4;
const START_AT: usize = 8;
const KIND_EFI: u8 = 0xef;
const MBR_SIGNATURE: [u8; 2] = [0x55, 0xaa];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Slot {
    A,
    B,
}

impl Slot {
    const ALL: [Self; 2] = [Self::A, Self::B];

    pub const fn other(self) -> Self {
        match self {
            Self::A => Self::B,
            Self::B => Self::A,
        }
    }

    pub const fn letter(self) -> u8 {
        match self {
            Self::A => b'a',
            Self::B => b'b',
        }
    }

    fn of(letter: u8) -> Option<Self> {
        Self::ALL.into_iter().find(|slot| slot.letter() == letter)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    Menu,
    Kernel,
    Initrd,
}

impl Part {
    pub const ALL: [Self; 3] = [Self::Menu, Self::Kernel, Self::Initrd];

    pub const fn name(self) -> &'static str {
        match self {
            Self::Menu => "hxboot.cfg",
            Self::Kernel => "microhx",
            Self::Initrd => "initrd",
        }
    }

    const fn padding(self) -> u8 {
        match self {
            Self::Menu => b'\n',
            Self::Kernel | Self::Initrd => 0,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SlotError {
    Fat(FatError),
    NoSlots,
    TooLarge(Part),
    NotWritten(Part),
}

impl From<FatError> for SlotError {
    fn from(e: FatError) -> Self {
        Self::Fat(e)
    }
}

pub struct Slots<D> {
    fat: Fat<D>,
    marker: File,
    files: [[File; Part::ALL.len()]; Slot::ALL.len()],
    active: Slot,
}

fn efi_partitions(sector: &[u8; SECTOR]) -> Vec<u64> {
    if sector[SECTOR - MBR_SIGNATURE.len()..] != MBR_SIGNATURE {
        return Vec::new();
    }
    sector[PARTITION_TABLE_AT..][..PARTITIONS * PARTITION_ENTRY]
        .as_chunks::<PARTITION_ENTRY>()
        .0
        .iter()
        .filter(|entry| entry[KIND_AT] == KIND_EFI)
        .filter_map(|entry| entry[START_AT..].first_chunk().copied())
        .map(|start| u32::from_le_bytes(start).into())
        .collect()
}

impl<D: Disk + Clone> Slots<D> {
    pub fn find(mut disk: D) -> Result<Self, SlotError> {
        let mut sector = [0; SECTOR];
        crate::fat::read_sectors(&mut disk, 0, &mut sector).map_err(FatError::Disk)?;
        efi_partitions(&sector)
            .into_iter()
            .find_map(|start| Self::open(Fat::open(disk.clone(), start).ok()?).ok())
            .ok_or(SlotError::NoSlots)
    }
}

impl<D: Disk> Slots<D> {
    fn open(mut fat: Fat<D>) -> Result<Self, SlotError> {
        let marker = fat.file(MARKER)?;
        let mut files = |slot: Slot| {
            let mut file = |part: Part| {
                let path = alloc::format!("boot/{}/{}", slot.letter() as char, part.name());
                fat.file(&path)
            };
            Ok::<_, FatError>([file(Part::Menu)?, file(Part::Kernel)?, file(Part::Initrd)?])
        };
        let files = [files(Slot::A)?, files(Slot::B)?];
        let mut letter = [0];
        fat.read(&marker, 0, &mut letter)?;
        Ok(Self {
            active: Slot::of(letter[0]).ok_or(SlotError::NoSlots)?,
            fat,
            marker,
            files,
        })
    }

    pub const fn active(&self) -> Slot {
        self.active
    }

    fn file(&self, slot: Slot, part: Part) -> File {
        self.files[slot as usize][part as usize].clone()
    }

    pub fn capacity(&self, slot: Slot, part: Part) -> u64 {
        self.files[slot as usize][part as usize].size
    }

    pub fn read(&mut self, slot: Slot, part: Part, offset: u64, out: &mut [u8]) -> Result<(), SlotError> {
        let file = self.file(slot, part);
        self.fat.read(&file, offset, out).map_err(SlotError::Fat)
    }

    pub fn write_spare(&mut self, part: Part, offset: u64, data: &[u8]) -> Result<(), SlotError> {
        let file = self.file(self.active.other(), part);
        let fits = offset
            .checked_add(data.len() as u64)
            .is_some_and(|end| end <= file.size);
        match fits {
            true => self.fat.write(&file, offset, data).map_err(SlotError::Fat),
            false => Err(SlotError::TooLarge(part)),
        }
    }

    pub fn finish_spare(&mut self, part: Part, length: u64) -> Result<(), SlotError> {
        let left = self
            .capacity(self.active.other(), part)
            .checked_sub(length)
            .ok_or(SlotError::TooLarge(part))?;
        let count = usize::try_from(left).unwrap_or(usize::MAX).min(match part {
            Part::Menu => usize::MAX,
            Part::Kernel | Part::Initrd => SECTOR,
        });
        self.write_spare(part, length, &vec![part.padding(); count])
    }

    fn has_menu(&mut self, slot: Slot) -> Result<bool, SlotError> {
        let mut start = [0; 6];
        self.read(slot, Part::Menu, 0, &mut start)?;
        Ok(&start == b"title ")
    }

    pub fn switch(&mut self) -> Result<Slot, SlotError> {
        let next = self.active.other();
        if !self.has_menu(next)? {
            return Err(SlotError::NotWritten(Part::Menu));
        }
        self.fat.flush()?;
        self.fat.write(&self.marker, 0, &[next.letter()])?;
        self.fat.flush()?;
        self.active = next;
        Ok(next)
    }
}
