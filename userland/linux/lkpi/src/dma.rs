use alloc::collections::BTreeMap;
use core::ffi::c_void;
use core::ptr::null_mut;
use core::sync::atomic::{AtomicPtr, Ordering};

use hxdriver::dma::Block;
use hxrt::sync::Mutex;
use hxrt::sys::abi::Error;

type Blocks = Mutex<BTreeMap<usize, Block>>;

static BLOCKS: AtomicPtr<Blocks> = AtomicPtr::new(null_mut());

pub fn open() -> Result<(), Error> {
    let blocks = alloc::boxed::Box::new(Mutex::new(BTreeMap::new())?);
    BLOCKS.store(alloc::boxed::Box::into_raw(blocks), Ordering::Release);
    Ok(())
}

fn blocks() -> Option<&'static Blocks> {
    unsafe { BLOCKS.load(Ordering::Acquire).as_ref() }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn dma_alloc_coherent(_: *mut c_void, size: usize, bus: *mut u64, _: u32) -> *mut c_void {
    let (Some(blocks), Ok(mut block)) = (blocks(), Block::new(size)) else {
        return null_mut();
    };
    let memory = block.bytes_mut(0, size).as_mut_ptr();
    unsafe { bus.write(block.phys()) };
    blocks.lock().insert(memory as usize, block);
    memory.cast()
}

#[unsafe(no_mangle)]
pub extern "C" fn dma_free_coherent(_: *mut c_void, _: usize, memory: *mut c_void, _: u64) {
    let block = blocks().and_then(|blocks| blocks.lock().remove(&(memory as usize)));
    drop(block);
}

#[unsafe(no_mangle)]
pub extern "C" fn lkpi_dma_barrier() {
    hxdriver::dma::barrier();
}
