use alloc::vec::Vec;

use crate::checksum::crc32c;
use crate::codec::{Reader, Writer};
use crate::disk::{BLOCK, Disk};
use crate::space::{Layout, Slot};
use crate::store::{MAX_LEVEL, Pointer};
use crate::volume::ROOT;
use crate::{DiskError, FsError};

pub const LABEL_BYTES: usize = 32;
pub const RING_START: u64 = 1;
pub const RING_SLOTS: u64 = 8;

const MAGIC: [u8; 8] = *b"HXFSVOL1";
const VERSION: u32 = 1;
const COUNTER_LIMIT: u64 = 1 << 62;
const CHECKSUM_AT: usize = 8;
const CHECKSUM_END: usize = CHECKSUM_AT + 4;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Identity {
    pub uuid: [u8; 16],
    pub hash_key: [u8; 16],
    pub label: [u8; LABEL_BYTES],
}

impl Identity {
    pub fn label_text(&self) -> &str {
        let end = self.label.iter().position(|&b| b == 0).unwrap_or(LABEL_BYTES);
        core::str::from_utf8(&self.label[..end]).unwrap_or("")
    }
}

#[derive(Clone, Debug)]
pub struct Superblock {
    pub generation: u64,
    pub blocks: u64,
    pub next_object: u64,
    pub files: u64,
    pub root: Pointer,
    pub root_level: u8,
    pub identity: Identity,
    pub index: Vec<Slot>,
}

fn sealed(block: &[u8]) -> u32 {
    let mut copy = Vec::from(block);
    copy[CHECKSUM_AT..CHECKSUM_END].fill(0);
    crc32c(&copy)
}

impl Superblock {
    pub fn slot(&self) -> u64 {
        RING_START + self.generation % RING_SLOTS
    }

    pub fn encode(&self) -> Vec<u8> {
        let mut w = Writer::default();
        w.bytes(&MAGIC).u32(0).u32(VERSION);
        w.u64(self.generation)
            .u64(self.blocks)
            .u64(self.next_object)
            .u64(self.files);
        self.root.encode(&mut w);
        w.u32(u32::from(self.root_level));
        w.bytes(&self.identity.uuid)
            .bytes(&self.identity.hash_key)
            .bytes(&self.identity.label);
        w.u32(self.index.len() as u32);
        for slot in &self.index {
            slot.encode(&mut w);
        }
        let mut block = w.0;
        block.resize(BLOCK, 0);
        let sum = sealed(&block);
        block[CHECKSUM_AT..CHECKSUM_END].copy_from_slice(&sum.to_le_bytes());
        block
    }

    fn decode(block: &[u8]) -> Result<Self, FsError> {
        let mut r = Reader(block);
        if r.array()? != MAGIC || r.u32()? != sealed(block) || r.u32()? != VERSION {
            return Err(FsError::NotVolume);
        }
        let (generation, blocks, next_object, files) = (r.u64()?, r.u64()?, r.u64()?, r.u64()?);
        let root = Pointer::decode(&mut r)?;
        let root_level = u8::try_from(r.u32()?).map_err(|_| FsError::Corrupt)?;
        let identity = Identity {
            uuid: r.array()?,
            hash_key: r.array()?,
            label: r.array()?,
        };
        let counters = [generation, next_object, files];
        if counters.iter().any(|&n| n >= COUNTER_LIMIT) || next_object <= ROOT || root_level > MAX_LEVEL {
            return Err(FsError::Corrupt);
        }
        let count = r.u32()?;
        if u64::from(count) != Layout::new(blocks)?.index_blocks {
            return Err(FsError::Corrupt);
        }
        let index = (0..count).map(|_| Slot::decode(&mut r)).collect::<Result<_, _>>()?;
        Ok(Self {
            generation,
            blocks,
            next_object,
            files,
            root,
            root_level,
            identity,
            index,
        })
    }
}

pub fn candidates(disk: &mut impl Disk) -> Result<Vec<Superblock>, FsError> {
    let mut block = alloc::vec![0; BLOCK];
    let mut found = Vec::new();
    for slot in RING_START..RING_START + RING_SLOTS {
        match disk.read(slot, &mut block) {
            Ok(()) => {}
            Err(DiskError::OutOfRange) => return Err(FsError::NotVolume),
            Err(DiskError::Io) => continue,
        }
        if let Ok(sb) = Superblock::decode(&block)
            && sb.blocks <= disk.blocks()
            && sb.slot() == slot
        {
            found.push(sb);
        }
    }
    found.sort_by_key(|sb| core::cmp::Reverse(sb.generation));
    match found.is_empty() {
        true => Err(FsError::NotVolume),
        false => Ok(found),
    }
}

pub fn probe(disk: &mut impl Disk) -> Result<Identity, FsError> {
    candidates(disk).map(|found| found[0].identity)
}
