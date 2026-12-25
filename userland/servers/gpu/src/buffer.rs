use alloc::sync::Arc;
use alloc::vec::Vec;

use hxdriver::confine::Exposure;
use hxproto::{Cap, root};
use hxrt::ipc::Endpoint;
use hxrt::space::{self, PAGE_SIZE};
use hxrt::sync::Mutex;
use hxrt::sys::abi::{CPtr, Error, ObjectType};

struct Chunk {
    untyped: CPtr,
    bits: u8,
}

pub struct Pool {
    root: root::Client,
    idle: Mutex<Vec<Chunk>>,
}

impl Pool {
    pub fn new() -> Result<Arc<Self>, Error> {
        let parent = hxrt::start_info().ok_or(Error::InvalidCapability)?.parent;
        let root = root::Client::connect(Endpoint(parent)).map_err(|_| Error::InvalidCapability)?;
        Ok(Arc::new(Self {
            root,
            idle: Mutex::new(Vec::new())?,
        }))
    }

    fn take(&self, bits: u8) -> Result<Chunk, Error> {
        let reused = {
            let mut idle = self.idle.lock();
            idle.iter().position(|c| c.bits == bits).map(|i| idle.swap_remove(i))
        };
        if let Some(chunk) = reused {
            return Ok(chunk);
        }
        match self.root.memory(bits.max(root::MIN_GRANT_BITS)) {
            Ok(Cap::Slot(untyped)) => Ok(Chunk { untyped, bits }),
            _ => Err(Error::NotEnoughMemory),
        }
    }

    fn give_back(&self, chunk: Chunk) {
        let mut idle = self.idle.lock();
        if idle.try_reserve(1).is_ok() {
            idle.push(chunk);
        }
    }
}

pub struct Buffer {
    pool: Arc<Pool>,
    chunk: Option<Chunk>,
    va: usize,
    bytes: usize,
    frames: Vec<CPtr>,
    exposures: Vec<Exposure>,
}

fn bits_for(bytes: usize) -> Result<u8, Error> {
    let rounded = bytes.checked_next_power_of_two().ok_or(Error::RangeError)?;
    u8::try_from(rounded.trailing_zeros()).map_err(|_| Error::RangeError)
}

impl Buffer {
    pub fn new(pool: &Arc<Pool>, pixels: usize) -> Result<Self, Error> {
        let bytes = pixels
            .checked_mul(size_of::<u32>())
            .and_then(|b| b.checked_next_multiple_of(PAGE_SIZE))
            .ok_or(Error::RangeError)?;
        let chunk = pool.take(bits_for(bytes)?)?;
        let untyped = chunk.untyped;
        let mut buffer = Self {
            pool: pool.clone(),
            chunk: Some(chunk),
            va: 0,
            bytes: 0,
            frames: Vec::new(),
            exposures: Vec::new(),
        };
        buffer
            .frames
            .try_reserve_exact(bytes / PAGE_SIZE)
            .map_err(|_| Error::NotEnoughMemory)?;
        buffer.va = space::reserve(bytes)?;
        buffer.bytes = bytes;
        for page in (buffer.va..buffer.va + bytes).step_by(PAGE_SIZE) {
            let slot = space::alloc_slot()?;
            if let Err(e) = space::retype(untyped, ObjectType::SmallFrame, 0, slot) {
                space::free_slot(slot);
                return Err(e);
            }
            buffer.frames.push(slot);
            space::map_frame(slot, page, hxrt::sys::abi::Rights::RW)?;
        }
        Ok(buffer)
    }

    pub fn pages(&self) -> usize {
        self.frames.len()
    }

    pub fn frame(&self, index: usize) -> Option<CPtr> {
        self.frames.get(index).copied()
    }

    pub fn physical(&mut self) -> Result<Vec<u64>, Error> {
        if self.exposures.is_empty() {
            self.exposures = self
                .frames
                .iter()
                .map(|&frame| Exposure::of(frame))
                .collect::<Result<_, _>>()?;
        }
        Ok(self.exposures.iter().map(|e| e.address).collect())
    }

    pub fn pixels(&self) -> &[u32] {
        unsafe { core::slice::from_raw_parts(self.va as *const u32, self.bytes / size_of::<u32>()) }
    }

    pub fn pixels_mut(&mut self) -> &mut [u32] {
        unsafe { core::slice::from_raw_parts_mut(self.va as *mut u32, self.bytes / size_of::<u32>()) }
    }
}

impl Drop for Buffer {
    fn drop(&mut self) {
        let Some(chunk) = self.chunk.take() else {
            return;
        };
        self.exposures.clear();
        let revoked = space::revoke(chunk.untyped).is_ok();
        for &frame in &self.frames {
            match revoked {
                true => space::free_slot(frame),
                false => {
                    let _ = space::destroy(frame);
                }
            }
        }
        if self.bytes != 0 {
            space::release(self.va, self.bytes);
        }
        if revoked {
            self.pool.give_back(chunk);
        }
    }
}
