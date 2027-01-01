use crate::{Result, check, ffi};

pub fn bytes<const N: usize>() -> Result<[u8; N]> {
    let mut out = [0; N];
    check(unsafe { ffi::getentropy(out.as_mut_ptr().cast(), N) })?;
    Ok(out)
}
