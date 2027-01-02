use alloc::vec::Vec;

use hxproto::Bytes;
use hxproto::window::{CLIP_CHUNK, Error};

pub struct Carried {
    pub source: u32,
    pub data: Vec<u8>,
    pub over: Option<u32>,
}

pub struct Dropped {
    pub source: u32,
    pub receiver: usize,
    pub data: Vec<u8>,
}

pub fn extend(draft: &mut Vec<u8>, offset: u32, data: &[u8], limit: usize) -> Result<(), Error> {
    if offset == 0 {
        draft.clear();
    }
    let end = (offset as usize).checked_add(data.len()).ok_or(Error::ClipTooLarge)?;
    if offset as usize != draft.len() || end > limit {
        draft.clear();
        return Err(Error::ClipTooLarge);
    }
    draft.try_reserve(data.len()).map_err(|_| Error::NoMemory)?;
    draft.extend_from_slice(data);
    Ok(())
}

pub fn chunk_at(data: &[u8], offset: u32) -> Result<Bytes<CLIP_CHUNK>, Error> {
    let start = (offset as usize).min(data.len());
    let end = (start + CLIP_CHUNK).min(data.len());
    Bytes::from_slice(&data[start..end]).ok_or(Error::OutOfRange)
}
