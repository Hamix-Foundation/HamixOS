use alloc::vec::Vec;

use hxproto::{Bytes, initrd};
use hxrt::ipc::Endpoint;

const INITRD: &str = "/svc/initrd";

pub fn stored(path: &str) -> Option<Vec<u8>> {
    let files = initrd::Client::connect(Endpoint(hxrt::lookup(INITRD)?)).ok()?;
    let path = Bytes::<{ initrd::PATH_BYTES }>::from_slice(path.as_bytes())?;
    let size = usize::try_from(files.size(path).ok()?).ok()?;
    let mut data = Vec::new();
    data.try_reserve_exact(size).ok()?;
    while data.len() < size {
        let chunk = files.read(path, data.len() as u64).ok()?;
        if chunk.as_slice().is_empty() {
            return None;
        }
        data.extend_from_slice(chunk.as_slice());
    }
    data.truncate(size);
    Some(data)
}
