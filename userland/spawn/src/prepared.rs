use alloc::vec::Vec;

use hxrt::space::{self, LARGE_PAGE_SIZE, PAGE_SIZE};
use hxrt::sys::abi::{CPtr, Error, ObjectType, Rights};

use crate::loader::{Image, LoadError, Page, Source, read_headers};
use crate::process::SLOT_RUN;
use crate::process::{Memory, SpawnError};

const WORD: usize = size_of::<usize>();
const LARGEST_BLOCK_BITS: u8 = 23;
const SMALLEST_BLOCK_BITS: u8 = 16;

pub struct Prepared<B> {
    blocks: Vec<B>,
    frames: Vec<CPtr>,
    va: usize,
    reserved: usize,
    pages: Vec<Page>,
    relocations: Vec<usize>,
    link_lo: usize,
    align: usize,
    entry_offset: usize,
}

fn fitting_bits(bytes: usize) -> u8 {
    (bytes.max(1).ilog2() as u8).clamp(SMALLEST_BLOCK_BITS, LARGEST_BLOCK_BITS)
}

impl<B: Copy> Prepared<B> {
    pub fn new<M: Memory<Block = B>, S: Source + ?Sized>(pool: &mut M, source: &S) -> Result<Self, SpawnError> {
        let headers = read_headers(source)?;
        let image = Image::parse(&headers, source.size())?;
        let mut prepared = Self {
            blocks: Vec::new(),
            frames: Vec::new(),
            va: 0,
            reserved: 0,
            pages: Vec::new(),
            relocations: Vec::new(),
            link_lo: image.link_lo(),
            align: image.align(),
            entry_offset: image.entry_offset(),
        };
        match prepared.fill(pool, &image, source) {
            Ok(()) => Ok(prepared),
            Err(e) => {
                prepared.release(pool);
                Err(e)
            }
        }
    }

    fn add_block<M: Memory<Block = B>>(&mut self, pool: &mut M, missing: usize) -> Result<usize, Error> {
        self.blocks.try_reserve(1).map_err(|_| Error::NotEnoughMemory)?;
        let mut bits = fitting_bits(missing);
        loop {
            match pool.alloc(bits) {
                Ok(block) => {
                    self.blocks.push(block);
                    return Ok(1 << bits);
                }
                Err(e) if bits == SMALLEST_BLOCK_BITS => return Err(e),
                Err(_) => bits -= 1,
            }
        }
    }

    fn fill<M: Memory<Block = B>, S: Source + ?Sized>(
        &mut self,
        pool: &mut M,
        image: &Image,
        source: &S,
    ) -> Result<(), SpawnError> {
        let count = image.len() / PAGE_SIZE;
        self.frames
            .try_reserve_exact(count)
            .map_err(|_| Error::NotEnoughMemory)?;
        self.va = space::reserve(image.len())?;
        self.reserved = image.len();
        let (mut untyped, mut room) = (0, 0);
        while self.frames.len() < count {
            let left = count - self.frames.len();
            if room == 0 {
                room = self.add_block(pool, left * PAGE_SIZE)? / PAGE_SIZE;
                untyped = self.blocks.last().map_or(0, |&b| pool.cap(b));
            }
            let wanted = left.min(room).min(SLOT_RUN);
            let first = space::alloc_slots(wanted)?;
            let run = first..first + wanted;
            if let Err(e) = space::retype_run(untyped, ObjectType::SmallFrame, 0, first, wanted) {
                run.for_each(space::free_slot);
                return Err(e.into());
            }
            self.frames.extend(run);
            room -= wanted;
        }
        space::map_frames(&self.frames, self.va, Rights::RW)?;
        self.relocations = image.fill(source, self.bytes_mut())?;
        hxrt::cache::sync_instructions(self.va, self.frames.len() * PAGE_SIZE);
        self.pages = image.pages(&self.relocations)?;
        Ok(())
    }

    fn bytes_mut(&mut self) -> &mut [u8] {
        unsafe { core::slice::from_raw_parts_mut(self.va as *mut u8, self.frames.len() * PAGE_SIZE) }
    }

    pub fn page_bytes(&self, index: usize) -> &[u8] {
        let start = self.va + index * PAGE_SIZE;
        unsafe { core::slice::from_raw_parts(start as *const u8, PAGE_SIZE) }
    }

    pub fn bytes(&self) -> usize {
        self.frames.len() * PAGE_SIZE
    }

    pub fn pages(&self) -> &[Page] {
        &self.pages
    }

    pub fn frame(&self, index: usize) -> CPtr {
        self.frames[index]
    }

    pub fn private_pages(&self) -> usize {
        self.pages.iter().filter(|p| p.private).count()
    }

    pub fn relocations_in(&self, index: usize) -> impl Iterator<Item = usize> + '_ {
        let lo = (index * PAGE_SIZE).saturating_sub(WORD - 1);
        let first = self.relocations.partition_point(|&at| at < lo);
        self.relocations[first..]
            .iter()
            .copied()
            .take_while(move |&at| at < (index + 1) * PAGE_SIZE)
    }

    pub fn entry(&self, base: usize) -> usize {
        base + self.entry_offset
    }

    pub fn slide(&self, base: usize) -> usize {
        base.wrapping_sub(self.link_lo)
    }

    pub fn choose_base(&self, limit: usize) -> Result<usize, LoadError> {
        let room = limit
            .checked_sub(self.bytes())
            .and_then(|top| top.checked_sub(LARGE_PAGE_SIZE))
            .ok_or(LoadError::Layout)?;
        Ok(LARGE_PAGE_SIZE + hxrt::random::below((room / self.align + 1) as u64) as usize * self.align)
    }

    pub fn release<M: Memory<Block = B>>(self, pool: &mut M) {
        space::unmap_frames(&self.frames);
        if self.reserved != 0 {
            space::release(self.va, self.reserved);
        }
        let kept = self.blocks.into_iter().filter(|&b| pool.release(b).is_err()).count();
        if kept == 0 {
            self.frames.into_iter().for_each(space::free_slot);
        }
    }

    pub(crate) fn into_owned(self) -> (Vec<B>, Vec<CPtr>) {
        space::unmap_frames(&self.frames);
        if self.reserved != 0 {
            space::release(self.va, self.reserved);
        }
        (self.blocks, self.frames)
    }
}
